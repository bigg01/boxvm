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
all=(python typescript go java rust); $PYTHON -c 'import langgraph, langchain' 2>/dev/null && all+=(langgraph); [ $# -gt 0 ] && all=("$@")
for t in "${all[@]}"; do (x_$t && echo "exit ok") > "$T/$t.out" 2>&1 & pids+=($!); done
wait "${pids[@]}"; bad=0
for t in "${all[@]}"; do
  want='Hello from Linux'; [ "$t" = langgraph ] && want='attempt 2: passed'
  if grep -q "$want" "$T/$t.out" && grep -q '^exit ok' "$T/$t.out"; then echo "ok    $t"; [ -n "$V" ] && cat "$T/$t.out"; else echo "FAIL  $t"; cat "$T/$t.out"; bad=1; fi
done
exit $bad
