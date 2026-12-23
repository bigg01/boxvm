#!/usr/bin/env bash
# Runs the language examples in parallel against one server. No model needed.
# Needs KVM, go, java, node and python3. Usage: tests/examples.sh [name...]
cd "$(dirname "$0")/.." || exit 1
export PATH=$PWD/target/x86_64-unknown-linux-musl/release:$PATH PYTHONPATH=$PWD/sdk/python PYTHON=${PYTHON:-python3}
export BOXVM_URL=http://127.0.0.1:17881 BOXVM_TOKEN; BOXVM_TOKEN=$(od -An -N24 -tx1 /dev/urandom | tr -d ' \n')
T=$(mktemp -d); boxvm serve --listen 127.0.0.1:17881 >/dev/null & srv=$!; trap 'kill $srv; rm -rf "$T"' EXIT
for _ in $(seq 50); do curl -s $BOXVM_URL/healthz >/dev/null && break; sleep 0.1; done
x_python() { $PYTHON examples/python/main.py; }
x_typescript() { (cd examples/typescript && npm install --silent --no-audit --no-fund --no-package-lock && node main.ts); }
x_go() { (cd examples/go && go vet . && go run .); }
x_java() { java examples/java/Main.java; }
x_rust() { (cd examples/rust && cargo +1.92 run -q --target x86_64-unknown-linux-musl); }
x_langgraph() { $PYTHON examples/langgraph/test_main.py; }
x_factory() { $PYTHON examples/langgraph/test_factory.py; }
# An agent installs and starts from its example. hermes has an image of 4 GB, so it runs only by name.
agent() { local n=ex-$1-$$; shift; boxvm create "$n" -c "$@" >/dev/null; }
x_pi() { agent pi examples/agents/pi.toml && boxvm exec ex-pi-$$ -- sh -c 'npm install -g --silent --ignore-scripts @earendil-works/pi-coding-agent && cat > /usr/local/bin/boxvm && chmod +x /usr/local/bin/boxvm && pi mcp add boxvm -- boxvm mcp && pi mcp list' < "$(command -v boxvm)"; local r=$?; boxvm rm -f ex-pi-$$; return $r; }
x_openmausbot() { agent maus examples/agents/openmausbot.toml -p 127.0.0.1:18799:8799 && boxvm exec ex-maus-$$ -- sh -c 'npm install -g --silent openmausbot && (setsid nohup openmausbot serve --no-open >/tmp/log 2>&1 </dev/null &)' && for _ in $(seq 40); do curl -sf -m3 http://127.0.0.1:18799/ | grep -io '<title>.*</title>' && break; sleep 1; done; boxvm rm -f ex-maus-$$; }
x_hermes() { agent hermes examples/agents/hermes.toml && boxvm exec ex-hermes-$$ -- hermes --version; local r=$?; boxvm rm -f ex-hermes-$$; return $r; }
all=(python typescript go java rust pi openmausbot); $PYTHON -c 'import langgraph, langchain' 2>/dev/null && all+=(langgraph factory); [ $# -gt 0 ] && all=("$@")
for t in "${all[@]}"; do (x_$t && echo "exit ok") > "$T/$t.out" 2>&1 & pids+=($!); done
wait "${pids[@]}"; bad=0
for t in "${all[@]}"; do
  want='Hello from Linux'; [ "$t" = langgraph ] && want='attempt 2: passed'; [ "$t" = factory ] && want='factory ok'
  case $t in pi) want='connected, 7 tools' ;; openmausbot) want='<title>' ;; hermes) want='Hermes Agent v' ;; esac
  if grep -q "$want" "$T/$t.out" && grep -q '^exit ok' "$T/$t.out"; then echo "ok    $t"; [ -n "$V" ] && cat "$T/$t.out"; else echo "FAIL  $t"; cat "$T/$t.out"; bad=1; fi
done
exit $bad
