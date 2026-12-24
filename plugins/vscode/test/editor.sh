#!/usr/bin/env bash
# Tests the extension in a real editor without a window. Usage: test/editor.sh [code|codium]
set -eu
cd "$(dirname "$0")/.."
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
mkdir -p "$T/bin" "$T/shop/.vscode" "$T/user/User" "$T/ext"
# Only this may count, not what the project says. The editor also takes PATH from the login shell.
echo "{ \"boxvm.path\": \"$T/bin/boxvm\" }" > "$T/user/User/settings.json"
echo '{ "boxvm.path": "/bin/false" }' > "$T/shop/.vscode/settings.json"
cat > "$T/bin/boxvm" <<F
#!/bin/sh
echo "\$*" >> "$T/calls"
case "\$1" in
  ls) echo '[{"name":"shop","status":"running","image":"x","cpus":2,"memory_mib":2048,"mounts":[{"source":"$T/shop","target":"/workspaces/shop","read_only":false}],"network":{"default":"deny","allow":[],"deny":[]}}]';;
  code) printf 'ssh root@shop.boxvm\nfolder: /workspaces/shop\n';;
  shell) sleep 5;;
esac
F
chmod +x "$T/bin/boxvm"
export BOXVM_TEST_DIR="$T"
unset VSCODE_IPC_HOOK_CLI ELECTRON_RUN_AS_NODE
# The launcher in PATH would detach and lose the output.
bin=$(dirname "$(readlink -f "$(command -v "${1:-code}")")")/../${1:-code}
timeout 40 "$bin" --ozone-platform=headless --disable-gpu --no-sandbox --disable-workspace-trust --skip-welcome --skip-release-notes --disable-updates \
  --user-data-dir="$T/user" --extensions-dir="$T/ext" --extensionDevelopmentPath="$PWD" --extensionTestsPath="$PWD/test/editor.js" "$T/shop" > "$T/log" 2>&1 || true
grep -q '^editor test passed' "$T/log" || { cat "$T/log"; exit 1; }
echo "ok    ${1:-code}"
