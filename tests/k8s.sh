#!/usr/bin/env bash
# Tests the Kubernetes backend. Uses the current kubectl context, so point
# KUBECONFIG at a test cluster whose nodes have KVM and the runner image.
# Installs deploy/k8s.yaml and leaves the namespace in place.
cd "$(dirname "$0")/.." || exit 1
export B=$PWD/target/x86_64-unknown-linux-musl/release/boxvm BOXVM_K8S=true
IMG=docker.io/library/alpine:3.22; ID=k$$; T=$(mktemp -d); K="kubectl -n boxvm"
trap 'for s in $($B ls | awk -v p="$ID" "\$1 ~ p {print \$1}"); do $B rm -f "$s"; done; rm -rf "$T"' EXIT
check() { if [[ "$3" == *"$2"* ]]; then echo "ok    $1"; else echo "FAIL  $1: expected '$2', got: ${3:0:600}"; fi; }
refute() { if [[ "$3" == *"$2"* ]]; then echo "FAIL  $1: found '$2'"; else echo "ok    $1"; fi; }
box() { timeout 80 "$B" "$@" </dev/null 2>&1; }

t_code() {
  export HOME=$T/home XDG_DATA_HOME=$T/data; p=$T/$ID-code; mkdir -p "$HOME" "$p/skip"; cd "$p" || return
  git init -q; echo skip > .gitignore; echo s > skip/secret; echo hi > f; n=$(basename "$p")
  h=$(box code --editor none -i $IMG -a @alpine | sed -n 's/^ssh root@//p')
  check "ssh to a copy of the project, without ignored files" ".git .gitignore f hi" "$(timeout 40 ssh -F "$HOME/.ssh/config" "$h" "cd /workspaces/$n && echo \$(ls -A) \$(cat f)" 2>&1)"
}
t_life() {
  n=$ID-life; box create $n -i $IMG --disk 2G -m 512M -a example.com -e FOO=bar >/dev/null
  o=$(box exec $n -- sh -c 'echo $FOO; uname -r; echo keep > /root/f; sync; wget -T4 -qO- http://example.org; exit 4'; echo "code=$?")
  check "env, kernel, exit code" $'bar\n6.' "$o"; check "exit code" code=4 "$o"
  check "stdin" 3000000 "$(head -c 3000000 /dev/zero | "$B" exec $n -- sh -c 'cat | wc -c')"
  box net $n allow example.org:80; check "live rule" ok "$(box exec $n -- sh -c 'wget -T8 -qO- http://example.org >/dev/null && echo ok')"
  check "log" "deny  example.org:80" "$(box net $n log)"
  check "daemon and QEMU are not root" "1000" "$($K exec boxvm-$n -c vm -- sh -c 'for p in /proc/[0-9]*; do tr "\0" " " < $p/cmdline 2>/dev/null | grep -qE "^(boxvm __daemon|qemu-system)" && awk "/^Uid/{print \$2}" $p/status; done | sort -u | xargs')"
  check "stats" "\"name\":\"$n\"" "$(box stats --json)"
  check "resize" "2 " "$(box resize $n --cpus 2 -m 640M --restart; box exec $n -- sh -c 'echo $(nproc) $(free -m | awk "/Mem/{print \$2}")')"
  mkdir -p "$T/src"; echo c > "$T/src/f"; box cp "$T/src" $n:/tmp >/dev/null; box cp $n:/tmp/src "$T/back"; check "cp both ways" c "$(cat "$T/back/src/f")"
  box stop $n; check "stopped" stopped "$(box ls | grep $n)"
  check "disk and rules survive a new pod" $'keep\nok' "$(box exec $n -- sh -c 'cat /root/f; wget -T8 -qO- http://example.org >/dev/null && echo ok')"
  box idle $n 3s; for i in $(seq 20); do sleep 1; o=$(box ls | grep $n); [[ $o == *stopped* ]] && break; done; check "stops when idle" stopped "$o"
  check "and stays down" Succeeded "$(sleep 3; $K get pod boxvm-$n -o jsonpath='{.status.phase}')"
  box idle $n 1h; check "starts again" keep "$(box exec $n -- cat /root/f)"; check "with the new time" 1h "$($K exec boxvm-$n -c vm -- boxvm idle $n)"
  box rm -f $n; check "nothing left" "[]" "[$($K get pod,pvc,secret -l boxvm.dev/sandbox=$n -o name)]"
}
t_run() {
  check "ephemeral run, Debian image" "Python 3.13" "$(box run -i docker.io/library/python:3.13-slim --disk 3G -m 512M -- python3 --version)"
}
t_errors() {
  check "missing image" "cannot start" "$(box run -i docker.io/library/does-not-exist-$ID -- true)"
  check "host mounts are refused" "cannot be mounted" "$(box create $ID-m -i $IMG -v /tmp)"
  check "bad name" "lowercase" "$(box create ${ID}_X -i $IMG)"
}
t_web() {
  tok=0123456789abcdef01234567; kubectl create ns boxvm >/dev/null 2>&1; $K create secret generic boxvm-web --from-literal=token=$tok --dry-run=client -o yaml | kubectl apply -f - >/dev/null
  kubectl apply -f deploy/k8s.yaml >/dev/null; $K rollout restart deploy/boxvm-web >/dev/null; $K rollout status deploy/boxvm-web --timeout=60s >/dev/null || echo "FAIL  rollout"
  $K port-forward svc/boxvm-web 17790:7777 >/dev/null 2>&1 & pf=$!; for i in $(seq 40); do curl -s http://127.0.0.1:17790/healthz >/dev/null && break; sleep .25; done
  a() { curl -s -m80 -H "Authorization: Bearer $tok" -H 'Content-Type: application/json' "$@"; }; u=http://127.0.0.1:17790/api; n=$ID-web
  check "backend" kubernetes "$(a $u/info)"; check "token required" 401 "$(curl -s -o /dev/null -w '%{http_code}' $u/sandboxes)"
  check "create" $n "$(a $u/sandboxes -d "{\"name\":\"$n\",\"image\":\"$IMG\",\"disk\":\"2G\",\"memory\":\"512M\"}")"
  check "exec" '"stdout":"hi\n"' "$(a $u/sandboxes/$n/exec -d '{"command":["echo","hi"]}')"
  check "running" '"status":"running"' "$(a $u/sandboxes)"; check "edit policy" "{}" "$(a $u/sandboxes/$n/net -d '{"action":"allow","rules":["foo.com:1"]}')"
  check "delete" "{}" "$(a -X DELETE $u/sandboxes/$n)"; kill $pf
}
kubectl create ns boxvm >/dev/null 2>&1 # all scenarios need it
all=(life run errors web code); [ $# -gt 0 ] && all=("$@")
for t in "${all[@]}"; do t_$t > "$T/$t.out" 2>&1 & pids+=($!); done
wait "${pids[@]}"
for t in "${all[@]}"; do echo "== $t"; cat "$T/$t.out"; grep -q "^ok" "$T/$t.out" || { echo "FAIL  $t reported nothing"; silent=1; }; done
refute "no ephemeral sandbox is left" tmp- "$(box ls)" | tee "$T/end.out" # not before all scenarios are done
[ -z "$silent" ] && ! grep -qE '^FAIL|command not found' "$T"/*.out
