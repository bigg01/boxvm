"""Checks the graph with a scripted model, so it needs no API key: python examples/langgraph/test_main.py"""

from langchain_core.language_models import GenericFakeChatModel
from langchain_core.messages import AIMessage

from main import main

WRONG = "```python\ndef merge(intervals):\n    return intervals\n```"
RIGHT = """```python
def merge(intervals):
    out = []
    for start, end in sorted(intervals):
        if out and start <= out[-1][1]:
            out[-1][1] = max(out[-1][1], end)
        else:
            out.append([start, end])
    return out
```"""

final = main(GenericFakeChatModel(messages=iter([AIMessage(WRONG), AIMessage(RIGHT)])))
assert final["passed"] and final["attempts"] == 2, final
