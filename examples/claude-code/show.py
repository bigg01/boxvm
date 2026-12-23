"""Print Claude Code's stream-json output as a readable transcript."""
import json
import sys


def short(text, lines=12):
    rows = text.strip().splitlines()
    more = [f"... {len(rows) - lines} more lines"] if len(rows) > lines else []
    return "\n".join("    " + r[:160] for r in rows[:lines] + more)


failed = True
for line in sys.stdin:
    try:
        event = json.loads(line)
    except ValueError:
        continue
    if event.get("type") == "system" and event.get("subtype") == "init":
        print("tools:", ", ".join(event["tools"]) or "none", flush=True)
    content = event.get("message", {}).get("content", [])
    for part in content if isinstance(content, list) else []:
        if part["type"] == "tool_use":
            args = part["input"]
            body = args.get("command") or args.get("content")
            rest = {k: v for k, v in args.items() if k not in ("command", "content")}
            print(f"\n> {part['name'].split('__')[-1]} {json.dumps(rest)}")
            if body:
                print(short(body))
        elif part["type"] == "tool_result":
            out = part.get("content") or ""
            print("  =\n" + short(out if isinstance(out, str) else "\n".join(p.get("text", "") for p in out)))
        sys.stdout.flush()
    if event.get("type") == "result":
        failed = event.get("is_error", True)
        print("\n" + event.get("result", event.get("subtype", "")))
sys.exit(failed)
