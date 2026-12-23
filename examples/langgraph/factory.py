"""Runs an AI software factory, described with the Open Factory Spec, on LangGraph and boxvm.

    pip install -e 'sdk/python[langchain]' langgraph langchain langchain-anthropic pyyaml jsonschema
    ANTHROPIC_API_KEY=... python examples/langgraph/factory.py --repo ~/code/app "Add a --json option"

The factory is the directory `factory/` next to this file, or the one given with --factory:
`factory.yaml` with the blueprint, `workers/`, `runners/` and `stages/`. See
https://github.com/warpdotdev/open-factory-spec

- Each stage of the blueprint becomes a node of the graph, each gate a pause for a person.
- Each worker is an agent with a microVM of its own, made from its runner.
- The foreman picks the next stage, except where the exit code of a check decides.
- The project goes in as a copy. What comes out is one patch, which you apply yourself.

MODEL replaces the models of the factory, for example MODEL=openai:MODEL_NAME.
"""

from __future__ import annotations

import argparse
import io
import json
import operator
import os
import shlex
import subprocess
import sys
import tarfile
from dataclasses import dataclass, field
from pathlib import Path
from typing import Annotated, Any, Callable, TypedDict

import yaml
from jsonschema import Draft202012Validator
from langchain.agents import create_agent
from langchain_core.messages import AnyMessage, HumanMessage
from langgraph.checkpoint.memory import InMemorySaver
from langgraph.graph import END, START, StateGraph
from langgraph.types import Command, interrupt
from pydantic import BaseModel, Field
from referencing import Registry, Resource

from boxvm import Boxvm, Result, Sandbox
from boxvm.langchain import tools

HERE = Path(__file__).parent
WORK = "/work"
VISITS = 4  # how often a stage may run, so that every loop ends


# ---- The factory definition ----


class FactoryError(Exception):
    """The definition is wrong, or uses a part of the specification that this runtime lacks."""


def validator(kind: str) -> Draft202012Validator:
    schemas = {p.name: json.loads(p.read_text()) for p in (HERE / "open-factory-spec").glob("*.schema.json")}
    registry = Registry().with_resources((name, Resource.from_contents(s)) for name, s in schemas.items())
    return Draft202012Validator({"$ref": f"{kind}.schema.json"}, registry=registry)


def check(kind: str, data: Any, where: Path) -> dict[str, Any]:
    problems = [f"{where}: {'.'.join(map(str, e.absolute_path)) or 'file'}: {e.message}" for e in validator(kind).iter_errors(data)]
    if problems:
        raise FactoryError("\n".join(problems))
    return data


def refuse(data: dict[str, Any], names: tuple[str, ...], where: str) -> None:
    """Leaving something out silently could drop a protection that its author relies on."""
    if used := [n for n in names if data.get(n)]:
        raise FactoryError(f"{where}: this runtime does not support {', '.join(used)}")


@dataclass
class Worker:
    name: str
    prompt: str
    role: str
    model: str
    runner: str
    network: dict[str, Any]


@dataclass
class Factory:
    name: str
    workers: dict[str, Worker]
    runners: dict[str, dict[str, Any]]
    stages: dict[str, dict[str, Any]]
    start: Any
    foreman: str
    root: Path
    prompts: dict[str, str] = field(default_factory=dict)


def load(root: Path) -> Factory:
    """Reads a factory and checks it: each file against its schema, then what lies between files."""
    top = check("factory", yaml.safe_load((root / "factory.yaml").read_text()), root / "factory.yaml")
    refuse(top, ("extends", "secrets", "mcpServers", "hooks", "cloudProviders", "integrations"), "factory.yaml")
    if len(top["repositories"]) != 1:
        raise FactoryError("factory.yaml: this runtime works on one repository")
    defaults = top.get("workerDefaults") or top.get("agentDefaults") or {}
    refuse(defaults, ("harness", "secrets", "mcpServers", "hooks"), "factory.yaml: workerDefaults")

    runners = {}
    for p in sorted((root / "runners").glob("*.yaml")):
        runners[p.stem] = check("runner", yaml.safe_load(p.read_text()), p)
        refuse(runners[p.stem], ("extends",), str(p))
        if runners[p.stem]["platform"].get("os", "linux") != "linux":
            raise FactoryError(f"{p}: only Linux runners are supported")

    workers = {}
    for p in sorted((root / "workers").glob("*/worker.md")):
        text = p.read_text()
        if not text.startswith("---\n") or "\n---" not in text[3:]:
            raise FactoryError(f"{p}: the file must begin with YAML between two lines of ---")
        head, _, body = text[4:].partition("\n---")
        w, name = check("worker", yaml.safe_load(head) or {}, p), p.parent.name
        refuse(w, ("extends", "harness", "secrets", "mcpServers", "hooks", "requiredRepos", "spawnableBy"), str(p))
        network = w.get("networkPolicy") if w.get("networkPolicy") is not None else top.get("networkPolicy")
        if network is None:
            # The specification would allow everything here. In a sandbox that should be a decision.
            raise FactoryError(f"{p}: neither the worker nor the factory has a networkPolicy; use {{}} for no network")
        model, runner = w.get("model") or defaults.get("model"), w.get("runner") or defaults.get("runner")
        if not model or runner not in runners:
            raise FactoryError(f"{p}: needs a model, and a runner that exists")
        workers[name] = Worker(name, body.strip(), w.get("workerRole") or "custom", model, runner, network)

    foremen = [w.name for w in workers.values() if w.role == "foreman"]
    if len(foremen) != 1:
        raise FactoryError("exactly one worker must have workerRole: foreman")
    blueprint = top.get("blueprint") or {}
    if "stages" not in blueprint or blueprint["worker"] != foremen[0]:
        raise FactoryError("factory.yaml: this runtime needs a blueprint with its own stages, run by the foreman")

    factory = Factory(top["name"], workers, runners, blueprint["stages"], blueprint["start"]["to"], foremen[0], root)
    for name, stage in factory.stages.items():
        where = f"stage {name}"
        refuse(stage, ("extends", "stages"), where)
        if stage["worker"] not in workers:
            raise FactoryError(f"{where}: there is no worker {stage['worker']}")
        prompt = stage["prompt"]
        if isinstance(prompt, dict):
            path = (root / prompt["file"]).resolve()
            if not path.is_relative_to(root.resolve()) or not path.is_file():
                raise FactoryError(f"{where}: {prompt['file']} is not a file of this factory")
            prompt = path.read_text()
        factory.prompts[name] = prompt
        for edge in edges(stage["to"]):
            if edge["stage"] != "end" and edge["stage"] not in factory.stages:
                raise FactoryError(f"{where}: there is no stage {edge['stage']}")
            if edge.get("x-boxvm") and not options(stage).get("check"):
                raise FactoryError(f"{where}: a transition depends on a check, but the stage has none")
    if any(e["stage"] not in factory.stages for e in edges(factory.start)):
        raise FactoryError("start: no such stage")
    seen, todo = set(), [e["stage"] for e in edges(factory.start)]
    while todo:
        if (s := todo.pop()) != "end" and s not in seen:
            seen.add(s)
            todo += [e["stage"] for e in edges(factory.stages[s]["to"])]
        elif s == "end":
            seen.add(s)
    if "end" not in seen:
        raise FactoryError("the blueprint never reaches end")
    return factory


def edges(to: Any) -> list[dict[str, Any]]:
    return [{"stage": to, "when": "always"}] if isinstance(to, str) else to


def options(stage: dict[str, Any]) -> dict[str, Any]:
    """What we add to the specification, in the place it has for that: x-boxvm.

    accept: git pathspecs that this stage may change; other changes are dropped
    check:  a command that runs in a fresh microVM after the stage
    """
    return stage.get("x-boxvm") or {}


# ---- Work in microVMs ----


class Workshop:
    """One microVM for each worker, made when it is first needed and deleted at the end."""

    def __init__(self, boxvm: Boxvm, factory: Factory, project: bytes):
        self.boxvm, self.factory, self.project = boxvm, factory, project
        self.open: dict[str, Sandbox] = {}
        self.reported: dict[str, set[str]] = {}

    def __enter__(self) -> Workshop:
        return self

    def __exit__(self, *_: object) -> None:
        for sandbox in self.open.values():
            sandbox.delete()

    def of(self, worker: Worker) -> Sandbox:
        if worker.name not in self.open:
            self.open[worker.name] = self.build(worker)
        return self.open[worker.name]

    def build(self, worker: Worker) -> Sandbox:
        runner = self.factory.runners[worker.runner]
        shape, setup = runner.get("instanceShape") or {}, (runner.get("x-boxvm") or {}).get("setupHosts", [])
        sandbox = self.boxvm.create(
            runner["platform"]["linux"]["dockerImage"], allow=setup, deny=worker.network.get("deniedHosts", []),
            cpus=shape.get("vcpus"), memory=f"{shape['memoryGb']}G" if shape else None,
        )
        try:
            for command in filter(None, runner.get("setupCommands") or []):
                sandbox.run(command, check=True, timeout=600)
            # From here on, only what the worker may reach. The project arrives after that.
            if setup:
                sandbox.remove_rules(*setup)
            if hosts := worker.network.get("allowedHosts"):
                sandbox.allow(*hosts)
            sandbox.write_file("/tmp/project.tar", self.project)
            sandbox.run(f"mkdir -p {WORK} && cd {WORK} && tar -xf /tmp/project.tar && rm /tmp/project.tar && git init -q "
                        "&& git config user.name factory && git config user.email factory@localhost "
                        "&& git add -A && git commit -q --allow-empty -m base && git tag base", check=True)
        except BaseException:
            sandbox.delete()
            raise
        return sandbox

    def put(self, sandbox: Sandbox, patch: bytes) -> None:
        """The project with everything that was accepted so far."""
        sandbox.write_file("/tmp/change.patch", patch)
        sandbox.run(f"cd {WORK} && git reset -q --hard base && git clean -qfdx && if [ -s /tmp/change.patch ]; then git apply --index --binary /tmp/change.patch; fi", check=True)

    def take(self, sandbox: Sandbox, accept: list[str], before: bytes) -> bytes:
        """The new change against the base. Only accepted paths count; the rest stays as before."""
        if not accept:
            return before
        sandbox.run(f"cd {WORK} && git add -A && git diff --cached --binary base > /tmp/all.patch", check=True)
        everything = sandbox.read_file("/tmp/all.patch")
        # The worker is root in its microVM and could have changed git itself. So the
        # sorting is done in one that no agent ever used.
        if "" not in self.open:
            self.open[""] = self.build(self.factory.workers[self.factory.foreman])
        clerk, paths = self.open[""], shlex.join(accept)
        self.put(clerk, everything)
        clerk.run(f"cd {WORK} && git diff --cached --binary base -- {paths} > /tmp/new.patch", check=True)
        self.put(clerk, before)
        clerk.run(f"cd {WORK} && git diff --cached --binary -R base -- {paths} > /tmp/undo.patch "
                  "&& for p in undo new; do if [ -s /tmp/$p.patch ]; then git apply --index --binary /tmp/$p.patch; fi; done "
                  "&& git diff --cached --binary base > /tmp/change.patch", check=True)
        return clerk.read_file("/tmp/change.patch")

    def refused(self, worker: Worker) -> list[str]:
        """Hosts that the worker tried to reach and that were not reported before."""
        log = {f"{e['host']}:{e['port']}" for e in self.of(worker).network_log() if e["verdict"] == "deny"}
        new = log - self.reported.get(worker.name, set())
        self.reported[worker.name] = log
        return sorted(new)

    def verify(self, worker: Worker, patch: bytes, command: str) -> Result:
        """In a fresh microVM, where nothing that the worker did outside the project can help."""
        with self.build(worker) as sandbox:
            self.put(sandbox, patch)
            return sandbox.run(command, workdir=WORK, timeout=300)


# ---- The graph ----


class State(TypedDict, total=False):
    task: str
    patch: bytes
    reports: Annotated[dict[str, str | None], operator.or_]  # what each stage returned last
    sessions: Annotated[dict[str, list[AnyMessage]], operator.or_]  # stages of one worker share a conversation
    visits: Annotated[dict[str, int], operator.or_]
    check: str  # passed or failed, for the stage that just ran
    gates: list[str]  # that wait for a person
    log: Annotated[list[str], operator.add]
    status: str  # done, or why it stopped


class Choice(BaseModel):
    number: int = Field(description="Number of the first condition that is true, or 0 if none is")
    reason: str


# ANCHOR: graph
def build(factory: Factory, shop: Workshop, model_of: Callable[[str], Any]):
    foreman = factory.workers[factory.foreman]

    def decide(state: State, conditions: list[str]) -> int:
        """The foreman reads the reports and picks the first condition that holds."""
        question = "Which is the first of these conditions that is true?\n" + "\n".join(f"{i}. {c}" for i, c in enumerate(conditions, 1))
        choice = model_of(foreman.model).with_structured_output(Choice).invoke([("system", foreman.prompt), ("user", f"{context(state)}\n\n{question}")])
        if not 0 <= choice.number <= len(conditions):
            raise ValueError(f"the foreman chose {choice.number}, which is not on the list")
        return choice.number

    def follow(state: State, to: Any) -> tuple[str, str]:
        """The next stage, and why."""
        for edge in edges(to):
            if want := (edge.get("x-boxvm") or {}).get("check"):
                if state.get("check") == want:
                    return edge["stage"], f"check {want}"
        rest = [e for e in edges(to) if not e.get("x-boxvm")]
        if len(rest) == 1 and rest[0]["when"] == "always":
            return rest[0]["stage"], "always"
        n = decide(state, [e["when"] for e in rest]) if rest else 0
        return (rest[n - 1]["stage"], rest[n - 1]["when"]) if n else ("", "no transition fits")

    def work(name: str):
        """A node that does one stage: an agent with tools in its worker's microVM."""
        stage, worker = factory.stages[name], factory.workers[factory.stages[name]["worker"]]

        def node(state: State) -> State:
            visits = state.get("visits", {}).get(name, 0) + 1
            if visits > VISITS:
                return {"status": f"gave up: stage {name} ran {VISITS} times", "log": [f"{name}: gave up"]}
            sandbox, before = shop.of(worker), state.get("patch", b"")
            shop.put(sandbox, before)
            agent = create_agent(model_of(worker.model), tools(sandbox, timeout=300), system_prompt=f"{worker.prompt}\n\nThe project is in {WORK}, in a sandbox.")
            prompt = (f"{context(state)}\n\n# Your stage: {name}\n{factory.prompts[name]}\n\n"
                      f"Your last message is your report. It must contain: {stage.get('outputs', 'what you did')}")
            session = state.get("sessions", {}).get(worker.name, [])
            messages = agent.invoke({"messages": [*session, HumanMessage(prompt)]}, {"recursion_limit": 100})["messages"]
            update: State = {"patch": shop.take(sandbox, options(stage).get("accept", ["."]), before), "visits": {name: visits},
                             "sessions": {worker.name: messages}, "gates": [],
                             # Answers to the last round of this stage are history now.
                             "reports": {name: messages[-1].text, **{answer_to(name, g): None for g in stage.get("gates") or {}}}, "check": "", "log": [f"{name}: {worker.name} reported"]}
            if hosts := shop.refused(worker):
                update["log"].append(f"{name}: refused connections to {', '.join(hosts)}")
            if command := options(stage).get("check"):
                result = shop.verify(worker, update["patch"], command)
                update["check"] = "passed" if result.ok else "failed"
                update["reports"][f"{name} checks"] = f"`{command}` {update['check']}\n{(result.stdout + result.stderr)[-6000:]}"
                update["log"].append(f"{name}: check {update['check']}")
            # Decided here and only once. Nobody is asked to approve what does not pass.
            if update["check"] != "failed":
                now = {**state, "reports": {**state.get("reports", {}), **update["reports"]}}
                update["gates"] = [n for n, g in (stage.get("gates") or {}).items() if "when" not in g or decide(now, [g["when"]])]
            return update

        return node

    def leave(name: str):
        """Asks people and goes on. LangGraph repeats a node after a pause, so this is not part of the work."""
        stage = factory.stages[name]

        def node(state: State) -> Command:
            if state.get("status"):
                return Command(goto=END)
            reports = {}
            for gate in state["gates"]:
                g = stage["gates"][gate]
                reports[answer_to(name, gate)] = str(interrupt({"stage": name, "gate": gate, "prompt": g["prompt"], "answers": g["outputs"],
                                                               "report": state["reports"][name], "patch": state.get("patch", b"").decode(errors="replace")}))
            state = {**state, "reports": {**state["reports"], **reports}}
            target, why = follow(state, stage["to"])
            log = [f"{name}: a person said {a!r}" for a in reports.values()] + [f"{name} -> {target or 'stop'} ({why})"]
            if not target:
                return Command(goto=END, update={"reports": reports, "log": log, "status": f"stopped: {why} after {name}"})
            done = {"status": "done"} if target == "end" else {}
            return Command(goto=END if target == "end" else target, update={"reports": reports, "log": log, **done})

        return node

    graph = StateGraph(State)
    for name in factory.stages:
        targets = {END if e["stage"] == "end" else e["stage"] for e in edges(factory.stages[name]["to"])} | {END}
        graph.add_node(name, work(name))
        graph.add_node(f"after {name}", leave(name), destinations=tuple(targets))
        graph.add_edge(name, f"after {name}")
    graph.add_conditional_edges(START, lambda s: follow(s, factory.start)[0] or END, [*{e["stage"] for e in edges(factory.start)}, END])
    return graph.compile(checkpointer=InMemorySaver())
# ANCHOR_END: graph


def answer_to(stage: str, gate: str) -> str:
    return f"{stage}: answer of a person to {gate}"


def context(state: State) -> str:
    """What everybody may know: the task and the reports so far, but not each other's conversations."""
    reports = "\n\n".join(f"# Report: {name}\n{text}" for name, text in state.get("reports", {}).items() if text)
    return f"# Task\n{state['task']}\n\n{reports}".strip()


# ---- Running it ----


def pack(repo: Path) -> bytes:
    """The committed files of a repository. Its history, configuration and ignored files stay here."""
    git = ["git", "-C", str(repo)]
    if subprocess.run([*git, "rev-parse", "-q", "--verify", "HEAD"], capture_output=True).returncode:
        empty = io.BytesIO()
        tarfile.open(fileobj=empty, mode="w").close()
        return empty.getvalue()
    if subprocess.run([*git, "status", "--porcelain"], capture_output=True, text=True, check=True).stdout:
        print("note: changes that are not committed are not included", file=sys.stderr)
    return subprocess.run([*git, "archive", "HEAD"], capture_output=True, check=True).stdout


def produce(root: Path, repo: Path, task: str, answer: Callable[[dict[str, Any]], str], *, model_of: Callable[[str], Any], show=print) -> State:
    factory = load(root)
    config = {"configurable": {"thread_id": "task"}, "recursion_limit": 2 * (VISITS + 1) * len(factory.stages) + 5}
    with Boxvm() as boxvm, Workshop(boxvm, factory, pack(repo)) as shop:
        graph, step = build(factory, shop, model_of), {"task": task}
        while step is not None:
            question = None
            for event in graph.stream(step, config, stream_mode="updates"):
                for node, update in event.items():
                    if node == "__interrupt__":
                        question = update[0].value
                    elif update:
                        for line in update.get("log", []):
                            show(line)
            step = Command(resume=answer(question)) if question else None
        return graph.get_state(config).values


def ask_person(question: dict[str, Any]) -> str:
    print(f"\n{question['patch']}\n\n{question['report']}\n\n{question['prompt']}\nAnswer with {question['answers']}")
    return input("> ").strip()


def main() -> int:
    from langchain.chat_models import init_chat_model

    parser = argparse.ArgumentParser(description="Run a software factory in microVMs.")
    parser.add_argument("task")
    parser.add_argument("--repo", type=Path, default=Path("."), help="git repository to work on; it is not changed")
    parser.add_argument("--factory", type=Path, default=HERE / "factory", help="directory with factory.yaml")
    parser.add_argument("-o", "--out", type=Path, default=Path("factory.patch"))
    args = parser.parse_args()
    try:
        state = produce(args.factory, args.repo, args.task, ask_person, model_of=lambda name: init_chat_model(os.environ.get("MODEL", name)))
    except FactoryError as e:
        parser.exit(2, f"{e}\n")
    if state["status"] != "done":
        print(f"\n{state['status']}", file=sys.stderr)
        return 1
    args.out.write_bytes(state["patch"])
    print(f"\n{[r for r in state['reports'].values() if r][-1]}\n\nRead {args.out}, then: git -C {args.repo} apply --index {args.out.resolve()}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
