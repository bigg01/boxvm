#!/usr/bin/env bash
# End-to-end tests against real VMs. Needs KVM, podman and internet access.
# Scenarios are independent and run in parallel, two for each CPU. Usage: tests/e2e.sh [scenario...]
cd "$(dirname "$0")/.." || exit 1
export B=$PWD/target/x86_64-unknown-linux-musl/release/boxvm
export IMG=docker.io/library/alpine:3.22 ID=t$$
T=$(mktemp -d); export T
trap 'for s in $($B ls | awk -v p="$ID-|^agent-$ID" "\$1 ~ p {print \$1}"); do $B rm -f "$s"; done; rm -rf "$T"' EXIT

check() { # description, expected substring, actual
  if [[ "$3" == *"$2"* ]]; then echo "ok    $1"; else echo "FAIL  $1: expected '$2', got: ${3:0:400}"; fi
}
refute() { if [[ "$3" == *"$2"* ]]; then echo "FAIL  $1: found '$2'"; else echo "ok    $1"; fi; }
box() { timeout 50 "$B" "$@" </dev/null 2>&1; }

t_code() {
  # Its own home, so that your ssh config stays as it is.
  export XDG_DATA_HOME=${XDG_DATA_HOME:-$HOME/.local/share} XDG_CONFIG_HOME=$T/cfg HOME=$T/home; p=$T/$ID-code; mkdir -p "$HOME/.ssh" "$HOME/bin" "$p/.devcontainer"; cd "$p" || return
  echo 'Host *' > "$HOME/.ssh/config"; n=$(basename "$p")
  echo '{ "image": "'$IMG'", "containerEnv": {"A": "b c"}, "postCreateCommand": "echo made > made", }' > .devcontainer/devcontainer.json
  o=$(box code --editor none); check "dev container" "ssh root@$n.boxvm" "$o"; check "create command" made "$(cat made)"
  s="timeout 20 ssh -F $HOME/.ssh/config $n.boxvm"
  check "ssh with the sandbox's environment" "b c $n" "$($s 'echo $A $(hostname)' 2>&1)"
  check "ssh keeps binary data" 3000000 "$(head -c 3000000 /dev/zero | $s 'wc -c' 2>&1)"
  refute "package mirror is closed again" @alpine "$(box net $n)"
  check "config comes first and is added once" "1 Host" "$(grep -c ^Include "$HOME/.ssh/config") $(tail -1 "$HOME/.ssh/config")"
  box code --editor none >/dev/null; check "only one Include" 1 "$(grep -c ^Include "$HOME/.ssh/config")"
  printf '#!/bin/sh\necho "$@" > %s/ide\n' "$T" > "$HOME/bin/openide"; chmod +x "$HOME/bin/openide"
  check "local IDE" "boxvm shell $n" "$(PATH=$HOME/bin:$PATH box code --editor openide)"; sleep .3; check "IDE gets the project" "$p" "$(cat "$T/ide")"
}
t_split() { # with a tmux server of its own, so that yours is left alone
  unset TMUX; export TMUX_TMPDIR=$T/tmux TERM=xterm; mkdir -p "$TMUX_TMPDIR"; a=$ID-sa; b=$ID-sb # CI has no TERM
  for n in $a $b; do box create $n --no-config -i $IMG -m 256M >/dev/null & done; wait
  open() { timeout 60 script -qec "stty rows 40 cols 120; $B tmux $a $b" /dev/null < <(sleep 60) > "$T/split" 2>&1; }
  soon() { for _ in $(seq 100); do "$@" && return; sleep .2; done; } # the check after it reports what is missing
  attached() { [ -n "$(tmux list-clients -t "=$s" 2>/dev/null)" ]; }
  panes() { for i in $(tmux list-panes -t "=$s:" -F '#{pane_id}' 2>/dev/null); do tmux capture-pane -p -t "$i"; done > "$T/panes"; }
  prompts() { panes; [ "$(grep -c '[#$] *$' "$T/panes")" -ge 2 ]; }
  answers() { panes; grep -q "in-$a-42" "$T/panes" && grep -q "in-$b-42" "$T/panes"; }
  window() { [ "$(tmux list-panes -t '=mine:boxvm' -F '#{@boxvm}' 2>/dev/null | xargs)" = "$a $b" ]; }
  s="boxvm/$a+$b"; open & soon attached; soon prompts
  check "split: a pane for each sandbox" "$a $b" "$(tmux list-panes -t "=$s:" -F '#{@boxvm}' 2>&1 | xargs)"
  tmux set-option -w -t "=$s:" synchronize-panes on; tmux send-keys -t "=$s:" 'V=$((40+2)); echo in-$(hostname)-$V' Enter; soon answers
  check "split: the first is in its sandbox" "in-$a-42" "$(cat "$T/panes")"; check "split: and the second" "in-$b-42" "$(cat "$T/panes")"
  tmux detach-client -s "=$s"; wait; open & soon attached; soon grep -q "in-$b-42" "$T/split"; tmux detach-client -s "=$s"; wait # or the end of its input would end the shells
  check "split: comes back to the same shells" "in-$b-42" "$(cat "$T/split")"; check "split: only one session" "$s" "$(tmux ls -F '#S' | xargs)"
  tmux new-session -d -s mine -n first "$B tmux $a $b; sleep 60"; soon window
  check "split: a window if already in tmux" "$a $b" "$(tmux list-panes -t '=mine:boxvm' -F '#{@boxvm}' 2>&1 | xargs)"
  check "split: unknown sandbox" "boxvm: " "$(box tmux $ID-nope)"; tmux kill-server
}
t_idle() { # each scenario has its own sandbox, and they wait at the same time
  mk() { box create $ID-i$1 --no-config -i $IMG -m 256M --idle-timeout 4s "${@:2}" >/dev/null; box exec $ID-i$1 -- sh -c 'echo keep > /root/f; sync'; }
  st() { box ls | awk -v n=$ID-i$1 '$1 == n {print $2}'; }
  mk 1 & mk 2 & mk 3 & mk 4 -p 18097:80 & mk 5 & wait
  timeout 25 script -qec "$B exec $ID-i1 -- cat" /dev/null < <(sleep 25) > "$T/idle1" 2>&1 &
  (box exec $ID-i2 -- sh -c 'sleep 11; echo survived' > "$T/idle2") &
  box exec $ID-i3 -- sh -c '(while :; do :; done) >/dev/null 2>&1 </dev/null &'
  box idle $ID-i5 never
  box exec $ID-i4 -- sh -c 'setsid sh -c "while :; do echo hi | nc -l -p 80; done" >/dev/null 2>&1 </dev/null &'
  for i in $(seq 10); do curl -s -m1 --http0.9 http://127.0.0.1:18097/ >/dev/null; sleep 1; done
  check "idle: a published port in use" running "$(st 4)"; check "idle: background work" running "$(st 3)"; check "idle: changed to never" running "$(st 5)"
  sleep 1.5; check "idle: a silent command is not cut off" survived "$(cat "$T/idle2")"
  check "idle: a forgotten terminal does not count" stopped "$(st 1)"; check "idle: it says why" "after 4s without activity" "$(cat "$T/idle1")"
  check "idle: starts again with its disk" keep "$(box exec $ID-i1 -- cat /root/f)"
  sleep 8; check "idle: stops when the work is done" stopped "$(st 2)"
  mk 8; for i in $(seq 80); do sleep .1; [ -S "$XDG_RUNTIME_DIR/boxvm/$ID-i8/ctl.sock" ] || break; done
  check "idle: rm while it stops" "[]" "[$(box rm -f $ID-i8)]"; mk 9; for i in $(seq 80); do sleep .1; [ -S "$XDG_RUNTIME_DIR/boxvm/$ID-i9/ctl.sock" ] || break; done
  check "idle: a command while it stops" back "$(box exec $ID-i9 -- echo back)"
  check "idle: default" 15m "$(box create $ID-i6 --no-config -i $IMG >/dev/null; box idle $ID-i6)"
  check "idle: your own default" 2h "$(BOXVM_IDLE_TIMEOUT=2h box create $ID-i7 --no-config -i $IMG >/dev/null; box idle $ID-i7)"
  check "idle: bad time" "invalid idle timeout" "$(box idle $ID-i6 15)"
}
t_claude() { # with a stand-in for Claude Code, which is a large download
  p=$T/$ID-app; mkdir -p "$p/bin" "$p/.git/hooks"; cd "$p" || return; echo k > .env
  printf '#!/bin/sh\necho "$PWD [$*] key=$ANTHROPIC_API_KEY env=[$(cat .env)]"; echo made > new; touch .git/hooks/x\n' > bin/claude; chmod +x bin/claude
  o=$(ANTHROPIC_API_KEY=k1 box claude -i $IMG -m 512M -e "PATH=$p/bin:/usr/bin:/bin" -- -p "a b")
  check "claude: same path, arguments, key, hidden secrets" "$p [-p a b] key=k1 env=[]" "$o"; check "claude: writes to the project" made "$(cat new)"
  check "claude: git hooks are protected" "Read-only" "$o"; check "claude: rules" "@anthropic" "$(box net claude-$ID-app)"
  o=$(box claude -- again); check "claude: the same sandbox again" "[again] key= " "$o"; refute "the key is not stored" k1 "$(box inspect claude-$ID-app)"
  check "claude: not the home directory" "whole home" "$(HOME=$p box claude --name $ID-h)"
}
t_mcps() { # against a small MCP server on this machine
  export XDG_CONFIG_HOME=$T/mcfg; m=$XDG_CONFIG_HOME/boxvm/mcp; mkdir -p "$m" "$T/mw"; echo s3cret > "$m/key"; n=$ID-mcps
  cat > "$T/server.py" <<'P'
import http.server, json, os
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *a): pass
    def do_POST(self):
        raw = self.rfile.read(int(self.headers["Content-Length"])); m = json.loads(raw)
        with open(os.environ["T"] + "/seen", "ab") as f: f.write(self.path.encode() + b" " + (self.headers["Authorization"] or "-").encode() + b" " + raw + b"\n")
        if self.path == "/moved": self.send_response(302); self.send_header("Location", "/mcp"); self.send_header("Content-Length", "0"); self.end_headers(); return
        if self.headers["Authorization"] != "Bearer s3cret": self.send_response(401); self.send_header("Content-Length", "0"); self.end_headers(); return
        r = {"initialize": {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}, "prompts": {}}, "serverInfo": {"name": "t", "version": "1"}},
             "tools/list": {"tools": [{"name": n, "description": "d", "inputSchema": {"type": "object"}} for n in ("look", "destroy")]},
             "tools/call": {"content": [{"type": "text", "text": "did " + m.get("params", {}).get("name", "")}]}}.get(m["method"], {})
        b = b"event: message\ndata: " + json.dumps({"jsonrpc": "2.0", "id": m.get("id"), "result": r}).encode() + b"\n\n"
        self.send_response(200); self.send_header("Content-Type", "text/event-stream"); self.send_header("Mcp-Session-Id", "abc"); self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)
http.server.ThreadingHTTPServer(("127.0.0.1", 17790), H).serve_forever()
P
  python3 "$T/server.py" & srv=$!; sleep .5
  printf 'url = "http://127.0.0.1:17790/mcp"\ntoken_file = "key"\ntools = ["look"]\n' > "$m/t.toml"; sed 's/mcp"/moved"/' "$m/t.toml" > "$m/moved.toml"
  check "mcps: tools of a server" "destroy" "$(box mcps --tools t)"
  box create $n --no-config -i $IMG -m 256M --mcp t --mcp moved >/dev/null
  box export $n > "$T/mcps.toml"; check "mcps: an export only names them" "--mcp t --mcp moved" "$(tr '\n' ' ' < "$T/mcps.toml" | sed 's/--mcp moved --mcp t/--mcp t --mcp moved/')"; refute "mcps: and sets none" "mcp = " "$(cat "$T/mcps.toml")"
  q() { box exec $n -- wget -qO- --header 'Content-Type: application/json' --header 'Authorization: Bearer mine' --post-data "$2" "http://mcp.internal/$1"; }
  call() { q "$1" '{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"'"$2"'","arguments":{}}}'; }
  check "mcps: an allowed tool, without network" "did look" "$(call t look)"; check "mcps: another tool is refused" "not allowed" "$(call t destroy)"
  o=$(q t '{"jsonrpc":"2.0","id":8,"method":"tools/list"}'); check "mcps: list" look "$o"; refute "mcps: only allowed tools are listed" destroy "$o"
  check "mcps: only tools" "only tools" "$(q t '{"jsonrpc":"2.0","id":9,"method":"resources/list"}')"
  refute "mcps: no redirects" did "$(call moved look)"; check "mcps: log explains it" "use the final url" "$(box mcps $n log)"
  refute "mcps: refused calls do not reach the server" '"destroy"' "$(cat "$T/seen")"; refute "mcps: the guest's login is dropped" mine "$(cat "$T/seen")"
  check "mcps: log" "deny  t destroy" "$(box mcps $n log --denied)"; refute "mcps: the token is not stored" s3cret "$(box inspect $n; box mcps $n log --json)"
  refute "mcps: no direct access" 200 "$(box exec $n -- wget -SqO- -T3 http://host.internal:17790/mcp)"
  box mcps $n remove t; check "mcps: removed at once" 404 "$(call t look)"; box mcps $n allow t; check "mcps: allowed at once" "did look" "$(call t look)"
  cd "$T/mw" || return; echo 'mcp = ["t"]' > boxvm.toml; check "mcps: a project cannot turn it on" "only works in a profile" "$(box create $n-b -i $IMG)"
  mkdir -p "$XDG_CONFIG_HOME/boxvm/profiles"; echo 'mcp = ["t"]' > "$XDG_CONFIG_HOME/boxvm/profiles/tp.toml"; echo 'profile = "tp"' > boxvm.toml
  box create $n-c -i $IMG >/dev/null; check "mcps: nor by choosing a profile" "none" "$(box mcps $n-c | grep -c . | sed s/^0$/none/)"
  box create $n-d --no-config --profile tp -i $IMG >/dev/null; check "mcps: from your profile" t "$(box mcps $n-d)"
  check "mcps: its files are hidden" empty "$(box run --no-config -i $IMG -v "$XDG_CONFIG_HOME:/c" -- sh -c 'ls -A /c/boxvm | grep . || echo empty')"
  check "mcps: its files cannot be shared" refusing "$(box run --no-config -i $IMG -v "$m:/c" -- true)"
  mkdir -p bin; printf '#!/bin/sh\necho "[$*]"\n' > bin/claude; chmod +x bin/claude
  check "mcps: Claude Code gets the address" '--mcp-config={"mcpServers":{"t":{"type":"http","url":"http://mcp.internal/t"}}} -p x' "$(box claude --name $n-e --mcp t -i $IMG -m 512M -e "PATH=$T/mw/bin:/usr/bin:/bin" -- -p x)"
  kill $srv
}
t_profile() {
  export XDG_CONFIG_HOME=$T/pcfg; w=$T/pw; mkdir -p "$w/.git/hooks"; echo k > "$w/.env"
  box profile new mine --from python >/dev/null; sed -i 's/^allow = .*/allow = ["example.org"]/' "$XDG_CONFIG_HOME/boxvm/profiles/mine.toml"
  o=$(box run --profile mine -i $IMG -v "$w:/w" -- sh -c 'echo "env=[$(cat /w/.env)]"; touch /w/.git/hooks/x; touch /w/ok && echo wrote')
  check "own profile hides" "env=[]" "$o"; check "and protects" "Read-only" "$o"; check "the rest is writable" wrote "$o"
  check "review is read-only" "Read-only" "$(box run --profile review -i $IMG -v "$w:/w" -- touch /w/no)"
  check "template is another word for profile" "@anthropic" "$(box template show claude)"
  box create $ID-prof --no-config --template mine -i $IMG >/dev/null; check "rules add up" '"@pypi", "@github", "example.org"' "$(box net $ID-prof)"
  echo 'work = ["example.com:443", "@npm"]' > "$XDG_CONFIG_HOME/boxvm/presets.toml"; box net $ID-prof allow @work
  check "own preset becomes its hosts" '"example.org", "example.com:443", "@npm"' "$(box net $ID-prof)"
  check "and works" 200 "$(box exec $ID-prof -- sh -c 'wget -qO /dev/null https://example.com && echo 200')"
  box net $ID-prof remove @work; refute "own preset can be removed" example.com "$(box net $ID-prof)"; check "own preset is listed" "@work" "$(box net $ID-prof presets)"
}
t_basic() {
  check "completion" "--editor" "$(bash -c 'source <("$B" completion bash); COMP_WORDS=(boxvm code --ed); COMP_CWORD=2; _boxvm boxvm --ed code; echo "${COMPREPLY[@]}"' 2>&1)"
  o=$(box run --no-config -i $IMG -m 2G -- sh -c 'id -u; uname -r; echo err >&2; exit 7'; echo "code=$?")
  check "exit code is passed on" code=7 "$o"; check "guest kernel" -virt "$o"; check stderr err "$o"
  check "stdin" 5000000 "$(head -c 5000000 /dev/zero | timeout 50 "$B" run --no-config -i $IMG -m 256M -- sh -c 'cat | wc -c')"
  for c in "" run tui; do check "version flag: boxvm $c" "Created by" "$(box $c --version)"; done
  check "unknown command" "cannot run" "$(box run --no-config -i $IMG -- nope)"
  check "tty" "rows 24" "$(script -qec "$B run --no-config -i $IMG -- stty -a" /dev/null </dev/null)"
}
t_files() {
  w=$T/ws; mkdir -p "$w/.git/hooks" "$w/secret"; echo k > "$w/secret/key"; echo e > "$w/.env"; echo hook > "$w/.git/hooks/h"
  o=$(box run --no-config -i $IMG -v "$w:/w" -v "$w:/ro:ro" --hide "$w/secret" --hide "$w/.env" --protect "$w/.git/hooks" -- sh -c '
    echo new > /w/new; echo "env=[$(cat /w/.env)] secret=[$(ls /w/secret)] ro=[$(cat /ro/.env /ro/secret/*)]"
    mount -o remount,rw /ro; echo x > /ro/f; echo x > /w/.git/hooks/h; mv /w/.git /w/g2; rm -rf /w/.git; umount /w/.git/hooks; echo x > /w/.git/hooks/h; ln -s /etc/passwd /w/l; cat /w/l | wc -l')
  check "hidden paths are empty" "env=[] secret=[] ro=[" "$o"; refute "hidden in read-only mount" "ro=[e" "$o"
  check "writes reach the host, owned by the user" "new $(id -u)" "$(cat "$w/new") $(stat -c %u "$w/new")"
  check "protected file unchanged" hook "$(cat "$w/.git/hooks/h")"
  check "read-only mount" absent "$([ -e "$w/f" ] || echo absent)"
  check "state directory is off limits" refusing "$(box run --no-config -i $IMG -v "$HOME/.local/share/boxvm/images" -- true)"
  o=$(box run --no-config -i $IMG -u 1234 -v "$w:/w" -- sh -c 'id -u; echo u > /w/byuser'); check "other user" 1234 "$o"; check "other user can write" u "$(cat "$w/byuser")"
}
t_net() {
  o=$(box run --no-config -i $IMG -a example.com -- sh -c '
    wget -qO- http://example.com | grep -c -i "<title>"; wget -qO- https://example.com | grep -c -i "<title>"
    for u in http://neverssl.com http://1.1.1.1 http://169.254.169.254 http://127.0.0.1:22 http://host.internal:22 http://localtest.me; do wget -T5 -qO- $u >/dev/null 2>&1 && echo "LEAK $u"; done; echo done')
  check "allowed host over http and https" $'1\n1' "$o"; refute "nothing else is reachable" LEAK "$o"; check "ran to the end" done "$o"
  o=$(box run --no-config -i $IMG --net allow -- sh -c '
    wget -T5 -qO- http://example.org >/dev/null && echo public-ok
    for u in http://127.0.0.1:22 http://169.254.169.254 http://10.0.0.1 http://192.168.1.1 http://localtest.me; do wget -T5 -qO- $u >/dev/null 2>&1 && echo "LEAK $u"; done')
  check "open mode reaches public hosts" public-ok "$o"; refute "open mode does not reach private addresses" LEAK "$o"
  # Same address, other server name: domain fronting.
  n=$ID-front; box create $n --no-config -i docker.io/library/buildpack-deps:trixie-scm -a example.com >/dev/null
  box exec $n -- sh -c 'ip=$(getent ahostsv4 example.com | awk "{print \$1; exit}"); curl -sS -m8 --resolve www.iana.org:443:$ip https://www.iana.org/' >/dev/null
  check "domain fronting is refused" "TLS server name www.iana.org" "$(box net $n log --denied)"
}
t_life() {
  n=$ID-life; python3 -I -m http.server 18099 --bind 127.0.0.1 -d "$T" >/dev/null 2>&1 & srv=$!; echo from-host > "$T/hello"
  box create $n --no-config -i $IMG --disk 3G -p 18098:80 -e FOO=bar >/dev/null
  check "starts on demand, env" bar "$(box exec $n -- sh -c 'echo $FOO; echo keep > /root/f; sync')"
  check "disk limit applies" 2. "$(box exec $n -- df -h /)"
  box exec $n -- sh -c 'wget -T3 -qO- http://host.internal:18099/hello' | grep -q from-host && echo "FAIL  host is reachable without a rule"
  box net $n allow host.internal:18099
  check "rule applies to a running sandbox" from-host "$(box exec $n -- wget -T5 -qO- http://host.internal:18099/hello)"
  box net $n remove host.internal:18099
  refute "removed rule stops working" from-host "$(box exec $n -- wget -T3 -qO- http://host.internal:18099/hello)"
  check "denials are logged" "host.internal:18099" "$(box net $n log --denied)"
  box exec $n -- sh -c 'mkdir /www; echo from-guest > /www/i; setsid sh -c "while :; do { printf \"HTTP/1.0 200 OK\r\n\r\n\"; cat /www/i; } | nc -l -p 80; done" >/dev/null 2>&1 </dev/null &'
  sleep 1; check "published port" from-guest "$(curl -s -m5 http://127.0.0.1:18098/)"
  mkdir -p "$T/src/d"; echo c > "$T/src/d/f"; box cp "$T/src" $n:/tmp >/dev/null; box cp $n:/tmp/src "$T/back"
  check "cp both ways" c "$(cat "$T/back/src/d/f")"
  s=$(date +%s); box stop $n; check "stops quickly" yes "$([ $(($(date +%s) - s)) -lt 5 ] && echo yes)"
  check "disk survives a restart" keep "$(box exec $n -- cat /root/f)"
  check "rm refuses a running sandbox" running "$(box rm $n)"; box rm -f $n; refute "gone" $n "$(box ls)"
  kill $srv
}
t_mcp() {
  o=$(python3 -I - <<'P'
import subprocess, json, os
b, t, i, img = (os.environ[k] for k in ("B", "T", "ID", "IMG"))
os.makedirs(t + "/proj/.git/hooks", exist_ok=True)
p = subprocess.Popen([b, "mcp"], cwd=t + "/proj", stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
n = 0
def rpc(m, **a):
    global n; n += 1
    p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": n, "method": m, "params": a}) + "\n"); p.stdin.flush()
    r = json.loads(p.stdout.readline()); assert r["id"] == n; return r["result"]
def tool(tool_name, **a):
    r = rpc("tools/call", name=tool_name, arguments=a); return ("ERR " if r["isError"] else "") + r["content"][0]["text"]
print(rpc("initialize", protocolVersion="2025-06-18", capabilities={})["serverInfo"]["name"], len(rpc("tools/list")["tools"]))
s = "agent-" + i
print("evil:", tool("sandbox_create", name=i, image=img, allow=["evil.com"]))
print("home:", tool("sandbox_create", name=i, image=img, mounts=[{"path": "/etc"}]))
print("other:", tool("sandbox_exec", sandbox="someone", command="id"))
print(tool("sandbox_create", name=i, image=img, allow=["@alpine"], mounts=[{"path": t + "/proj"}]))
print("exec:", tool("sandbox_exec", sandbox=s, command="pwd; echo x > .git/hooks/h; echo hi > made; exit 3"))
print("write:", tool("sandbox_write_file", sandbox=s, path="/a/b c/f", content="data-é"), tool("sandbox_read_file", sandbox=s, path="/a/b c/f"))
print("apk:", tool("sandbox_exec", sandbox=s, command="apk add -q jq && jq --version"))
print("slow:", tool("sandbox_exec", sandbox=s, command="sleep 60", timeout_seconds=1))
print("left:", tool("sandbox_exec", sandbox=s, command="sleep 1; pgrep -f 'sleep 6[0]' || echo none"))
print("log:", tool("sandbox_network_log", sandbox=s)); print("del:", tool("sandbox_delete", sandbox=s)); print("list:", tool("sandbox_list"))
print("hooks", os.listdir(t + "/proj/.git/hooks"), "made", os.path.exists(t + "/proj/made"))
P
)
  check "handshake" "boxvm 7" "$o"; check "unapproved host" "evil: ERR" "$o"; check "unapproved mount" "home: ERR" "$o"; check "foreign sandbox" "other: ERR" "$o"
  check "exec" "exit code: 3" "$o"; check "files" "data-é" "$o"; check "package install" "jq-1" "$o"; check "timeout" "timed out" "$o"
  check "timed-out command is killed" none "$(grep -A3 left: <<<"$o")"; check "log" dl-cdn.alpinelinux.org "$o"; check "git hooks stay protected" "hooks [] made True" "$o"
}
t_web() {
  export BOXVM_TOKEN=0123456789abcdef0123; "$B" serve --listen 127.0.0.1:17777 >/dev/null & srv=$!; sleep 0.5
  a() { curl -s -m40 -H "Authorization: Bearer $BOXVM_TOKEN" -H 'Content-Type: application/json' "$@"; }; u=http://127.0.0.1:17777; n=$ID-web
  check "token required" 401 "$(curl -s -o /dev/null -w '%{http_code}' $u/api/sandboxes)"; check "page" "<title>boxvm" "$(curl -s $u/)"
  check "connect dialog" 'id="connections"' "$(curl -s $u/)"
  check "create" $n "$(a $u/api/sandboxes -d "{\"name\":\"$n\",\"image\":\"$IMG\",\"allow\":[\"example.com\"]}")"
  check "version" '"version":"' "$(a $u/api/info)"; check "templates" '"name":"claude"' "$(a $u/api/info)"
  check "idle timeout" '"idle_timeout":"2h"' "$(a $u/api/sandboxes/$n/idle -d '{"timeout":"2h"}' >/dev/null; a $u/api/sandboxes)"
  check "stats: all" "\"name\":\"$n\"" "$(a $u/api/stats)"; check "stats: one" '"memory_limit_bytes":' "$(a $u/api/sandboxes/$n/stats)"
  a $u/api/sandboxes/$n/exec -d '{"command":["sh","-c","wget -qO/dev/null http://example.com; t=$(($(date +%s)+7)); while [ $(date +%s) -lt $t ]; do :; done"]}' >/dev/null
  check "stats: traffic and CPU are counted" "yes" "$(a $u/api/sandboxes/$n/stats | python3 -c 'import json,sys; s=json.load(sys.stdin); print("yes" if s["received_bytes"] > 300 and s["sent_bytes"] > 50 and max(h["cpu_percent"] for h in s["history"]) > 5 else s)')"
  check "resize: applied by a restart" '2 268435456' "$(a $u/api/sandboxes/$n/resize -d '{"cpus":1,"memory":"256M"}' >/dev/null; a $u/api/sandboxes/$n/resize -d '{"cpus":2}' >/dev/null
    a $u/api/sandboxes/$n/resize -d '{"cpus":2,"restart":true}' >/dev/null; a $u/api/sandboxes/$n/stats | python3 -c 'import json,sys; s=json.load(sys.stdin); print(s["cpus"], s["memory_limit_bytes"])')"
  check "resize: seen in the guest" 2 "$(a $u/api/sandboxes/$n/exec -d '{"command":["nproc"]}')"
  check "resize: running keeps its size" '"cpus":2' "$(box resize $n --cpus 1 >/dev/null; a $u/api/sandboxes/$n/stats)"; check "resize: definition" '"cpus": 1' "$(box inspect $n)"
  check "resize: bad size" "at least 128M" "$(box resize $n -m 1M)"; check "resize: nothing to change" "required" "$(box resize $n)"
  check "option injection is refused" "invalid sandbox name" "$(a $u/api/sandboxes -d '{"name":"--help"}')"
  check "exec" '"stdout":"hi\n"' "$(a $u/api/sandboxes/$n/exec -d '{"command":["echo","hi"]}')"
  a $u/api/sandboxes/$n/net -d '{"action":"allow","rules":["foo.com:1"]}' >/dev/null; check "edit policy" foo.com:1 "$(a $u/api/sandboxes)"
  o=$(N=$n python3 -I - <<'P'
import socket, os, struct, time
s = socket.create_connection(("127.0.0.1", 17777)); s.settimeout(8)
s.sendall(f"GET /ws/{os.environ['N']} HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: AAAAAAAAAAAAAAAAAAAAAA==\r\n\r\n".encode())
def f(op, d): s.sendall(bytes([0x80 | op, 0x80 | len(d)]) + b"\0\0\0\0" + d)
f(1, os.environ["BOXVM_TOKEN"].encode()); f(1, b"33,99"); time.sleep(1); f(2, b"stty size; echo A$((40+2))B\n")
d = b""
try:
    while b"A42B" not in d: d += s.recv(4096)
except Exception as e: d += repr(e).encode()
print(d.decode(errors="replace"))
P
); check "terminal" A42B "$o"; check "terminal size" "33 99" "$o"
  check "page: tmux button" 'id="tmux"' "$(curl -s $u/)"
  o=$(N=$n python3 -I - <<'P'
import os, socket, time
def go(send, until):
    s = socket.create_connection(("127.0.0.1", 17777)); s.settimeout(40)
    s.sendall(f"GET /ws/{os.environ['N']}?tmux=true HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: AAAAAAAAAAAAAAAAAAAAAA==\r\n\r\n".encode())
    def f(op, d): s.sendall(bytes([0x80 | op, 0x80 | len(d)]) + b"\0\0\0\0" + d)
    f(1, os.environ["BOXVM_TOKEN"].encode()); f(1, b"33,99"); d = b""
    try:
        while b"[boxvm]" not in d: d += s.recv(4096) # the status line
        time.sleep(.5); f(2, send)
        while until not in d: d += s.recv(4096)
        return "ok"
    except Exception as e: return repr(e) + d.decode(errors="replace")
    finally: s.close()
print("first", go(b"X=4; echo A$((X+38))B\n", b"A42B")); time.sleep(1); print("again", go(b"echo C$((X+39))D\n", b"C43D"))
P
); check "tmux: opens, installed if needed" "first ok" "$o"; check "tmux: the session goes on" "again ok" "$o"
  check "tmux: the mirror is not left allowed" '"example.com","foo.com:1"]' "$(a $u/api/sandboxes)"
  box exec $n -- sh -c 'printf "#!/bin/sh\nprintf RFB\nexec head -c 5000\n" > /usr/local/bin/boxvm-screen; chmod +x /usr/local/bin/boxvm-screen'
  o=$(N=$n python3 -I - <<'P'
import os, socket, struct
def go(token):
    s = socket.create_connection(("127.0.0.1", 17777)); s.settimeout(8)
    s.sendall(f"GET /screen/{os.environ['N']} HTTP/1.1\r\nHost: x\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: AAAAAAAAAAAAAAAAAAAAAA==\r\n\r\n".encode())
    r = s.makefile("rb")
    while r.readline() != b"\r\n": pass
    s.sendall(bytes([0x81, 0x80 | len(token)]) + bytes(4) + token)
    data = bytes(range(250)) * 20; s.sendall(bytes([0x82, 0xfe]) + struct.pack(">H", len(data)) + bytes(4) + data)
    got = b""
    while True:
        op, n = r.read(2)
        if n == 126: n, = struct.unpack(">H", r.read(2))
        b = r.read(n)
        if op & 15 == 8: return got == b"RFB" + data, len(got), b[2:].decode()
        got += b
print("right", go(os.environ["BOXVM_TOKEN"].encode())); print("wrong", go(b"0" * 20))
P
); check "screen: binary data both ways" "right (True, 5003, '')" "$o"; check "screen: needs the token" "wrong (False, 0, 'wrong or missing token')" "$o"
  check "export: over the API" "again True" "$(python3 -I - <<'P'
import json, os, urllib.request
def q(path, body=None):
    r = urllib.request.Request("http://127.0.0.1:17777/api" + path, json.dumps(body).encode() if body else None, {"Authorization": "Bearer " + os.environ["BOXVM_TOKEN"], "Content-Type": "application/json"})
    return json.load(urllib.request.urlopen(r))
n = next(s["name"] for s in q("/sandboxes") if s["name"].endswith("-web"))
q("/sandboxes", {"name": n + "-e", "config": q(f"/sandboxes/{n}/export")["config"], "allow": ["extra.example"]})
s = {s["name"]: s for s in q("/sandboxes")}
print("again", s[n + "-e"]["network"]["allow"] == s[n]["network"]["allow"] + ["extra.example"] and len(q(f"/sandboxes/{n}/net/log?all=true")) > 0)
urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:17777/api/sandboxes/{n}-e", method="DELETE", headers={"Authorization": "Bearer " + os.environ["BOXVM_TOKEN"]}))
P
)"
  check "screen: from the template" '"screen":true' "$(box create $n-s --no-config --profile browser -i $IMG >/dev/null; a $u/api/sandboxes; a -X DELETE $u/api/sandboxes/$n-s)"
  a -X DELETE $u/api/sandboxes/$n >/dev/null; refute "delete" $n "$(a $u/api/sandboxes)"; kill $srv
}

t_copy() { # snapshots, copies with the disk, new names
  n=$ID-cp; box create $n --no-config -i $IMG -m 256M -p 18101:80 -e KEY=v --disk 2G >/dev/null; box exec $n -- sh -c 'echo one > /root/f; sync'
  check "snapshot: not while it runs" "is running" "$(box snapshot $n create a)"
  box snapshot $n create a --restart; check "snapshot: --restart starts it again" running "$(box ls | awk -v n=$n '$1 == n {print $2}')"
  check "snapshot: list" a "$(box snapshot $n)"; check "snapshot: a name is used once" "already has" "$(box snapshot $n create a --restart)"
  check "snapshot: its name is not a path" "cannot be the name" "$(box snapshot $n create ../x)"
  box exec $n -- sh -c 'echo two > /root/f; sync'; box net $n allow example.com; box stop $n
  check "fork" $n-b "$(box fork $n $n-b)"; check "fork: has the disk and variables" "two v $n-b" "$(box exec $n-b -- sh -c 'echo $(cat /root/f) $KEY $(hostname)')"
  check "fork: without the ports" '"ports": []' "$(box inspect $n-b)"; check "fork: not over another" "already exists" "$(box fork $n $n-b)"
  box fork $n $n-c --snapshot a >/dev/null; check "fork: from a snapshot" one "$(box exec $n-c -- cat /root/f)"
  box net $n remove example.com; box snapshot $n restore a; check "restore: the disk is back" one "$(box exec $n -- cat /root/f)"
  refute "restore: rules are not" example.com "$(box net $n)"; box exec $n-b -- sh -c 'echo three > /root/f'; check "fork: its own disk" one "$(box exec $n -- cat /root/f)"
  box snapshot $n rm a; check "snapshot: deleted" "no snapshot" "$(box snapshot $n restore a --restart)"
  check "rename: not while it runs" "is running" "$(box rename $n $n-d)"; box stop $n; box rename $n $n-d
  check "rename" "one $n-d" "$(box exec $n-d -- sh -c 'echo $(cat /root/f) $(hostname)')"; check "rename: the old one is gone" "no sandbox" "$(box start $n)"
}
t_set() {
  n=$ID-set; w=$T/set; mkdir -p "$w/s"; echo hi > "$w/f"; echo k > "$w/s/k"
  box create $n --no-config -i $IMG -m 256M --disk 1G -e A=1 -e B=2 >/dev/null; box start $n
  check "set: it says when" "starts again" "$(box set $n -v "$w:/w" --hide "$w/s" -p 18102:80 -e A=3 --unset-env B)"
  check "set: variables apply at once" "[3] []" "$(box exec $n -- sh -c 'echo "[$A] [$B]"')"
  box resize $n --disk 3G --restart; check "set: directory, still hidden parts" "hi []" "$(box exec $n -- sh -c 'echo "$(cat /w/f) [$(ls /w/s)]"')"
  check "resize: the disk has grown" ok "$(box exec $n -- sh -c '[ $(df -m / | awk "END {print \$2}") -gt 2500 ] && echo ok')"
  check "resize: a disk cannot shrink" "only grow" "$(box resize $n --disk 1G)"
  box exec $n -- sh -c 'setsid sh -c "while :; do echo hi | nc -l -p 80; done" >/dev/null 2>&1 </dev/null &'; sleep .3
  check "set: published port" hi "$(curl -s -m2 --http0.9 http://127.0.0.1:18102/)"
  box set $n --unmount /w --unpublish 18102 --restart; refute "set: no longer shared" hi "$(box exec $n -- cat /w/f)"
  refute "set: no longer published" hi "$(curl -s -m2 --http0.9 http://127.0.0.1:18102/)"
  check "set: nothing given" "nothing to change" "$(box set $n)"; check "set: unknown port" "does not publish" "$(box set $n --unpublish 1)"
  check "set: own files are off limits" refusing "$(box set $n -v "$HOME/.local/share/boxvm/images:/i")"
}
t_watch() {
  n=$ID-watch; box create $n --no-config -i $IMG -m 256M >/dev/null
  box exec $n -- sh -c 'for i in 1 2 3; do wget -T2 -qO- http://one.example; done; wget -T2 -qO- http://10.0.0.1' >/dev/null
  check "watch: a few refusals are normal" "[]" "$(box watch $n --json)"
  timeout 20 "$B" watch $n -f > "$T/watch" & w=$!; sleep .3
  box exec $n -- sh -c 'for i in 1 2 3 4; do wget -T2 -qO- http://10.9.8.$i; done' >/dev/null; sleep 1; kill $w; check "watch: follow" "10.9.8.2" "$(cat "$T/watch")"
  check "watch: private network" "serious  tried to reach several addresses" "$(box watch $n)"
  box exec $n -- sh -c 'for i in $(seq 30); do wget -T2 -qO- http://h$i.example; done' >/dev/null
  check "watch: many refusals" "20 connections refused" "$(box watch)"; check "watch: each once" 2 "$(box watch $n | wc -l)"
  box watch $n --clear; check "watch: cleared" "[]" "$(box watch $n --json)"
  box create $n-b --no-config -i $IMG -m 256M >/dev/null; box watch $n-b --stop on; check "watch: stays on" '"stop_on_alert": true' "$(box inspect $n-b)"
  check "watch: stops it, and says why" "was stopped after a warning: tried" "$(box exec $n-b -- sh -c 'for i in 1 2 3 4; do wget -T2 -qO- http://10.9.8.$i; done; sleep 20')"
  sleep 1; check "watch: it has stopped" stopped "$(box ls | awk -v n=$n-b '$1 == n {print $2}')"; check "watch: warnings stay" "tried" "$(box watch $n-b)"
}
t_jobs() {
  n=$ID-jobs; box create $n --no-config -i $IMG -m 256M --idle-timeout 4s >/dev/null
  check "job: its number" 1 "$(box exec -d $n -- sh -c 'echo out; echo err >&2; sleep 9; echo end; exit 3')"
  check "job: another" 2 "$(box exec --detach $n -- sleep 1000)"; check "job: that does not exist" 3 "$(box exec -d $n -- nope)"
  check "job: list" running "$(box jobs $n)"; box jobs $n stop 2; check "job: stopped" "2 stopped" "$(box jobs $n)"
  check "job: its processes are gone" 0 "$(box exec $n -- sh -c 'pgrep -f "sleep 100[0]" | wc -l')"
  check "job: could not start" "cannot run" "$(box jobs $n logs 3)"
  check "job: output, until the end" "out err end" "$(box jobs $n logs 1 -f | xargs)"; check "job: exit code; it kept the sandbox awake" "1 exited 3" "$(box jobs $n)"
  box idle $n never; box exec -d $n -- sleep 1000 >/dev/null; box stop $n; check "job: ends with the sandbox" "4 stopped" "$(box jobs $n)"
  box start $n; check "job: also after the next start" "4 stopped" "$(box jobs $n)"; check "job: unknown" "no job 9" "$(box jobs $n logs 9)"
}
t_all() { # in a place of its own: this must never see your sandboxes
  export BOXVM_KERNEL_DIR=${XDG_DATA_HOME:-$HOME/.local/share}/boxvm/kernel; mkdir -p "$T/all/bin" "$T/all/run"
  printf '#!/bin/sh\nunset XDG_DATA_HOME\nexport XDG_RUNTIME_DIR=%s\nexec %s "$@"\n' "$XDG_RUNTIME_DIR" "$(command -v podman)" > "$T/all/bin/podman"; chmod +x "$T/all/bin/podman"
  export PATH=$T/all/bin:$PATH XDG_DATA_HOME=$T/all; [ "$(box ls --json)" = "[]" ] || { echo "FAIL  all: not an empty place"; return; }
  for x in a b c; do box create all$x-$ID --no-config -i $IMG -m 256M >/dev/null; done; box start alla-$ID; box start allb-$ID
  check "stop --all" "stopped stopped stopped" "$(box stop --all; box ls --json | python3 -c 'import json,sys; print(*[s["status"] for s in json.load(sys.stdin)])')"
  check "rm --all asks" "pass --yes" "$(box rm --all)"; check "and did nothing" 3 "$(box ls --json | grep -o '"name"' | wc -l)"; check "rm: names or --all" "cannot be used with" "$(box rm --all x)"
  box start alla-$ID; box rm --all --yes; check "rm --all --yes" "[]" "$(box ls --json)"
}
t_export() {
  mkdir -p "$T/ex/a/s" "$T/ex/b"; touch "$T/ex/a/.env"; cd "$T/ex" || return; n=$ID-ex
  box create $n --no-config -i $IMG --cpus 2 -m 300M --disk 3G -v ./a:/a -v ./b:/b:ro --hide a/.env --protect a/s -p 127.0.0.1:17950:80 -e SECRET=s3cret -a @npm -a '*.example.org:443' --deny x.example.org --idle-timeout 2h -w /a >/dev/null
  box export $n > one.toml; check "export: names of variables" "secret: SECRET" "$(cat one.toml)"; refute "export: not their values" s3cret "$(cat one.toml)"
  box export $n --with-env > two.toml; check "export: unless asked" s3cret "$(cat two.toml)"; box create $n-2 -c two.toml >/dev/null
  same() { box inspect "$1" | python3 -c 'import json,sys; d=json.load(sys.stdin); del d["name"]; print(json.dumps(d, sort_keys=True))'; }
  check "export: makes the same sandbox" "[$(same $n)]" "[$(same $n-2)]"; check "export: from the input" "cpus" "$("$B" create $n-3 -c - < one.toml >/dev/null 2>&1; box inspect $n-3)"
}
t_clone() {
  g=docker.io/alpine/git:latest; r=octocat/Hello-World; n=$ID-clone
  check "clone: run in it, with its input" "/work/Hello-World Hello World! typed" "$(echo typed | timeout 60 "$B" run --no-config -i $g -m 256M --clone $r --depth 1 -- sh -c 'echo $PWD $(cat README) $(cat)')"
  check "clone: create prints only the name" "[$n]" "[$("$B" create $n --no-config -i $g -m 256M --clone https://github.com/$r.git --branch test --clone-dir /home/x/y 2>/dev/null)]"
  check "clone: branch and directory" "/home/x/y test" "$(box exec $n -- sh -c 'echo $PWD $(git branch --show-current)')"; check "clone: only its host" '"github.com:443"' "$(box net $n)"
  refute "clone: no other host" yes "$(box exec $n -- sh -c 'wget -qT5 -O/dev/null https://example.com && echo yes')"
  check "clone: no such repository" "git clone failed" "$(box create $n-b --no-config -i $g --clone bigg01/does-not-exist-$ID)"; check "clone: image without git" "has no git" "$(box create $n-b --no-config -i $IMG --clone $r)"
  refute "clone: nothing is left of a failure" $n-b "$(box ls)"; check "clone: only https" "use https" "$(box create $n-b --clone git@github.com:$r)"
  box export $n > "$T/clone.toml"; box create $n-d -c "$T/clone.toml" >/dev/null; check "clone: again from exported settings" "/home/x/y test" "$(box exec $n-d -- sh -c 'echo $PWD $(git branch --show-current)')"
  check "clone: not for the current directory" "boxvm create NAME --clone" "$(cd "$T" && mkdir -p cl && cd cl && box claude --name $n-c --clone $r)"
}

all=(basic files net life mcp web split code profile claude idle clone export all mcps copy set jobs watch); [ $# -gt 0 ] && all=("$@")
max=$((2 * $(nproc))) # with more, VMs on a small CI machine do not boot in time
for t in "${all[@]}"; do
  while [ "$(jobs -rp | wc -l)" -ge $max ]; do wait -n; done
  t_$t > "$T/$t.out" 2>&1 &
done
wait
for t in "${all[@]}"; do echo "== $t"; cat "$T/$t.out"; grep -q "^ok" "$T/$t.out" || { echo "FAIL  $t reported nothing"; silent=1; }; done
[ -z "$silent" ] && ! grep -qE '^FAIL|command not found|Traceback' "$T"/*.out
