"""A LangGraph loop: write code, test it in a microVM, repair it, at most three times.

    pip install -e 'sdk/python[langchain]' langgraph langchain langchain-anthropic
    ANTHROPIC_API_KEY=... python examples/langgraph/main.py

Set MODEL to use another provider, for example MODEL=openai:MODEL_NAME.
"""

import os
import re
from typing import TypedDict

from langchain.chat_models import init_chat_model
from langgraph.graph import END, START, StateGraph

from boxvm import Boxvm, Sandbox

TASK = "a function `merge(intervals)` that merges overlapping [start, end] pairs and does not change its input"
TESTS = """
from solution import merge

def test_overlap(): assert merge([[1, 3], [2, 6], [8, 10]]) == [[1, 6], [8, 10]]
def test_touching(): assert merge([[1, 4], [4, 5]]) == [[1, 5]]
def test_unsorted(): assert merge([[5, 6], [1, 2]]) == [[1, 2], [5, 6]]
def test_empty(): assert merge([]) == []
def test_input_is_unchanged():
    data = [[1, 3], [2, 6]]
    merge(data)
    assert data == [[1, 3], [2, 6]]
"""


class State(TypedDict, total=False):
    code: str
    feedback: str
    passed: bool
    attempts: int


# ANCHOR: graph
def build(model, sandbox: Sandbox):
    def write(state: State) -> State:
        prompt = f"Write a Python module with {TASK}. Reply with one Python code block and nothing else."
        if state.get("feedback"):
            prompt += f"\n\nYour last version:\n```python\n{state['code']}\n```\n\nfailed:\n{state['feedback']}"
        text = model.invoke(prompt).text
        block = re.search(r"```(?:python)?\n(.*?)```", text, re.S)
        return {"code": block[1] if block else text, "attempts": state.get("attempts", 0) + 1}

    def test(state: State) -> State:
        sandbox.write_file("/work/solution.py", state["code"])
        result = sandbox.run("python -m pytest -q test_solution.py", workdir="/work", timeout=60)
        print(f"attempt {state['attempts']}: {'passed' if result.ok else 'failed'}")
        return {"passed": result.ok, "feedback": (result.stdout + result.stderr)[-4000:]}

    def next_step(state: State) -> str:
        return END if state["passed"] or state["attempts"] >= 3 else "write"

    graph = StateGraph(State)
    graph.add_node("write", write)
    graph.add_node("test", test)
    graph.add_edge(START, "write")
    graph.add_edge("write", "test")
    graph.add_conditional_edges("test", next_step, ["write", END])
    return graph.compile()
# ANCHOR_END: graph


def main(model) -> State:
    with Boxvm() as boxvm, boxvm.create("docker.io/library/python:3.13-slim", allow=["@pypi"], memory="1G") as sandbox:
        sandbox.run("pip install -q pytest", check=True)
        sandbox.remove_rules("@pypi")  # generated code gets no network at all
        sandbox.write_file("/work/test_solution.py", TESTS)
        return build(model, sandbox).invoke({})


if __name__ == "__main__":
    final = main(init_chat_model(os.environ.get("MODEL", "anthropic:claude-opus-5-6")))
    print(final["code"] if final["passed"] else f"gave up:\n{final['feedback']}")
