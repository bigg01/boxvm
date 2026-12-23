#!/usr/bin/env bash
# Claude Code writes a program and runs it only inside a boxvm sandbox.
# Usage: run.sh [project-dir]. Uses your Claude account.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
project=${1:-$here/project}
mkdir -p "$project"
project=$(cd "$project" && pwd)
PATH=$here/../../target/x86_64-unknown-linux-musl/release:$PATH
command -v boxvm >/dev/null || { echo "boxvm not found; run 'make build' first" >&2; exit 1; }

cd "$project" # boxvm lets the agent share only the directory it starts in
prompt=$(<"$here/prompt.md")
# --tools "":           no shell or file tools on this machine
# --strict-mcp-config:  no MCP servers other than boxvm
# --allowedTools:       do not ask before using boxvm's tools
claude -p "${prompt//'{{PROJECT}}'/$project}" \
  --tools "" --strict-mcp-config --mcp-config "$here/mcp.json" --allowedTools "mcp__boxvm" \
  --no-session-persistence --output-format stream-json --verbose </dev/null | python3 "$here/show.py"
