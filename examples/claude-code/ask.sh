#!/usr/bin/env bash
# Give Claude Code any prompt, with the boxvm skills and tools from this
# repository but no shell, file tools or other MCP servers. Uses your Claude account.
# Usage: ask.sh PROMPT [project-dir]
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
prompt=${1:?usage: ask.sh PROMPT [project-dir]}
project=${2:-$here/project}
mkdir -p "$project"
PATH=$here/../../target/x86_64-unknown-linux-musl/release:$PATH
command -v boxvm >/dev/null || { echo "boxvm not found; run 'make build' first" >&2; exit 1; }
cd "$project" # boxvm lets the agent share only the directory it starts in
plugin=$here/../../plugins/boxvm
claude -p "$prompt" --plugin-dir "$plugin" --strict-mcp-config --mcp-config "$plugin/.mcp.json" \
  --tools Skill --allowedTools "Skill,mcp__boxvm" \
  --no-session-persistence --output-format stream-json --verbose </dev/null | python3 "$here/show.py"
