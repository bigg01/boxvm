#!/usr/bin/env bash
# Tests remote machines. `providers` runs the cloud plugins against fake tools,
# `machine` boots a VM with the plugin in tests/providers and uses it over SSH.
# The VM needs 3 GB of memory and nested virtualization.
cd "$(dirname "$0")/.." || exit 1
export B=$PWD/target/x86_64-unknown-linux-musl/release/boxvm; R=$PWD
IMG=docker.io/library/alpine:3.22; T=$(mktemp -d -p /var/tmp boxvm-remote.XXXXXX)
export TEST_DIR=$T TEST_IMAGE=${TEST_IMAGE:-$HOME/.cache/boxvm-test/ubuntu-24.04.img} XDG_DATA_HOME=$T/data XDG_CONFIG_HOME=$T/config
unset BOXVM_K8S BOXVM_HOST
mkdir -p "$T/data" "$T/config/boxvm/providers"; cp tests/providers/qemu "$T/config/boxvm/providers/"
trap '"$B" host rm -y m >/dev/null 2>&1; rm -rf "$T"' EXIT
check() { if [[ "$3" == *"$2"* ]]; then echo "ok    $1"; else echo "FAIL  $1: expected '$2', got: ${3:0:800}"; fi; }
refute() { if [[ "$3" == *"$2"* ]]; then echo "FAIL  $1: found '$2'"; else echo "ok    $1"; fi; }
box() { /usr/bin/timeout 100 "$B" "$@" </dev/null 2>&1; }

t_machine() {
  if [ ! -e "$TEST_IMAGE" ]; then
    mkdir -p "$(dirname "$TEST_IMAGE")"
    curl -fsSLo "$TEST_IMAGE.part" https://cloud-images.ubuntu.com/noble/current/noble-server-cloudimg-amd64.img && mv "$TEST_IMAGE.part" "$TEST_IMAGE"
  fi
  o=$(timeout 420 "$B" host create m -p qemu -y </dev/null 2>&1); check "create a machine" "Ready." "$o"; [[ $o == *Ready.* ]] || return
  export BOXVM_HOST=m
  check "machine is listed" "running" "$(box host ls)"
  check "its host key was known before the first connection" "1" "$(grep -c . "$T/data/boxvm/hosts/m.known_hosts")"
  o=$(box create life -i $IMG --disk 2G -m 512M -a example.com -e "FOO=it's \$HOME"); check "create" life "$o"
  o=$(box exec life -- sh -c 'echo "$FOO"; uname -r; wget -T4 -qO- http://example.org; exit 4'; echo "code=$?")
  check "quoting, kernel" $'it\'s $HOME\n6.' "$o"; check "exit code" code=4 "$o"
  check "stdin" 3000000 "$(head -c 3000000 /dev/zero | "$B" exec life -- sh -c 'cat | wc -c')"
  check "log" "deny  example.org:80" "$(box net life log)"
  box exec life -- sh -c 'echo one > /root/f; sync'; box snapshot life create a --restart; box exec life -- sh -c 'echo two > /root/f'
  check "snapshot there" a "$(box snapshot life)"; check "copy there" life2 "$(box fork life life2 --snapshot a)"; check "copy has the disk" one "$(box exec life2 -- cat /root/f)"
  box stop life2; box rename life2 life3; box set life3 -e NEW=v; box resize life3 --disk 3G; check "new name and settings there" "v life3" "$(box exec life3 -- sh -c 'echo $NEW $(hostname)')"
  check "job there" 1 "$(box exec -d life3 -- sh -c 'echo from-job; sleep 2; echo end')"; check "its output" "from-job end" "$(box jobs life3 logs 1 -f | xargs)"; box rm -f life3
  box net life allow example.org:80; check "live rule" ok "$(box exec life -- sh -c 'wget -T8 -qO- http://example.org >/dev/null && echo ok')"
  mkdir -p "$T/src"; echo c > "$T/src/f"; box cp "$T/src" life:/tmp >/dev/null; box cp life:/tmp/src "$T/back"; check "cp both ways" c "$(cat "$T/back/src/f")"
  check "shared directories are refused" "cannot be shared" "$(box create x -i $IMG -v /tmp)"
  check "terminal" "/dev/pts" "$(timeout 20 script -qec "$B exec life -- tty" /dev/null </dev/null)"
  timeout 4 "$B" exec life -- sleep 4321 </dev/null; sleep 2
  refute "a command ends with its client" "sleep 4321" "$(box exec life -- ps)"
  check "ephemeral run" "3.22" "$(box run -i $IMG --disk 2G -m 512M -- cat /etc/alpine-release)"
  refute "no ephemeral sandbox is left" tmp- "$(box ls)"
  t_code; t_web
  # The test machine stops like a power failure, so this also tests that files are really on disk.
  box create fresh -i $IMG --disk 2G -m 512M >/dev/null
  unset BOXVM_HOST
  check "stop the machine" "stopped" "$(box host stop m; box host ls)"
  check "a stopped machine is explained" "boxvm host start m" "$(box --host m ls)"
  box host start m; check "sandboxes survive a power failure" "ok-life" "$(box --host m exec life -- echo ok-life)"; check "also one just created" "ok-fresh" "$(box --host m exec fresh -- echo ok-fresh)"
  box --host m rm -f fresh
  box --host m rm -f life; check "rm" "[]" "$(box --host m ls --json)"
  t_add
  box host rm -y m; check "delete the machine" "gone" "$([ -e "$T/machine" ] || echo gone)"
}
t_code() {
  ( export HOME=$T/home; p=$T/proj; mkdir -p "$HOME" "$p"; cd "$p" || exit; echo hi > f
  h=$(box code --editor none -i $IMG -a @alpine | tee "$T/code.log" | sed -n 's/^ssh root@//p')
  check "ssh to a copy of the project" "hi" "$(timeout 40 ssh -F "$HOME/.ssh/config" "$h" "cat /workspaces/proj/f" 2>&1; tail -3 "$T/code.log")" )
}
t_web() {
  tok=0123456789abcdef01234567; env -u BOXVM_HOST BOXVM_TOKEN=$tok "$B" serve --listen 127.0.0.1:17791 >"$T/serve.log" 2>&1 & pf=$!
  for i in $(seq 40); do curl -s http://127.0.0.1:17791/healthz >/dev/null && break; sleep .1; done
  a() { curl -s -m80 -H "Authorization: Bearer $tok" -H 'Content-Type: application/json' "$@"; }; u=http://127.0.0.1:17791/api; h=(-H "X-Boxvm-Host: m")
  check "web: machines" '"status":"running"' "$(a $u/hosts)"; check "web: providers" '"proxmox"' "$(a $u/providers)"
  check "web: token required" 401 "$(curl -s -o /dev/null -w '%{http_code}' $u/hosts)"
  check "web: place" '"host"' "$(a "${h[@]}" $u/info)"; check "web: this machine" '"local"' "$(a $u/info)"
  check "web: exec there" '"stdout":"hi\n"' "$(a "${h[@]}" $u/sandboxes/life/exec -d '{"command":["echo","hi"]}')"
  refute "web: not mixed up" life "$(a $u/sandboxes)"
  check "web: mistakes are reported" "no option" "$(a $u/hosts -d '{"name":"n","provider":"qemu","options":{"x":"1"}}')"
  check "web: names are checked" "invalid" "$(a $u/hosts -d '{"name":"--yes","address":"x"}')"
  kill $pf
}
# A second user on the same machine, reached with the user's own SSH settings.
t_add() {
  mkdir -p "$T/bin"; printf '#!/bin/sh\nexec %s -F %s "$@"\n' "$(command -v ssh)" "$T/ssh_config" > "$T/bin/ssh"; chmod +x "$T/bin/ssh"
  printf 'Host mine\n HostName 127.0.0.1\n Port 22122\n IdentityFile %s\n IdentitiesOnly yes\n StrictHostKeyChecking no\n UserKnownHostsFile /dev/null\n' "$T/data/boxvm/hosts/key" > "$T/ssh_config"
  PATH=$T/bin:$PATH ssh root@mine 'install -d -m 700 -o ubuntu ~ubuntu/.ssh; sed "s/^.*ssh-ed/ssh-ed/" .ssh/authorized_keys > ~ubuntu/.ssh/authorized_keys; chown ubuntu ~ubuntu/.ssh/authorized_keys'
  check "a failure is kept and can be retried" "failed" "$(PATH=$T/bin:$PATH box host add own nobody@mine; box host ls)"
  o=$(PATH=$T/bin:$PATH box host add own ubuntu@mine); check "add a machine, user with sudo" "Ready." "$o"
  check "it runs sandboxes" "works-there" "$(PATH=$T/bin:$PATH box --host own run -i $IMG --disk 2G -m 512M -- echo works-there)"
  # Prepared by hand, for a user without sudo.
  ssh_() { PATH=$T/bin:$PATH ssh "$@"; }
  ssh_ root@mine 'cat > /root/p.sh && sh /root/p.sh worker && ! id -nG worker | grep -w sudo' < assets/prepare-host.sh >/dev/null
  o=$(PATH=$T/bin:$PATH box host add --prepared hand worker@mine); check "a machine prepared by hand" "Ready." "$o"
  check "it runs sandboxes too" "by-hand" "$(PATH=$T/bin:$PATH box --host hand run -i $IMG --disk 2G -m 512M -- echo by-hand)"
  check "resize there" '"cpus": 1' "$(PATH=$T/bin:$PATH; box --host hand create r -i $IMG --disk 2G -m 256M --cpus 2 >/dev/null; box --host hand resize r --cpus 1; box --host hand inspect r; box --host hand rm r)"
  check "clone and export there" "/work/Hello-World test /work/Hello-World test" "$(PATH=$T/bin:$PATH; h() { box --host hand "$@"; }; w='echo $PWD $(git branch --show-current)'
    h create g --no-config -i docker.io/alpine/git:latest --disk 2G -m 256M --clone octocat/Hello-World --branch test >/dev/null; h export g > "$T/g.toml"; h create g2 -c "$T/g.toml" >/dev/null; echo $(h exec g -- sh -c "$w"; h exec g2 -- sh -c "$w"); h rm -f g g2)"
  check "stats there" '"memory_limit_bytes":' "$(PATH=$T/bin:$PATH box --host hand create s -i $IMG --disk 2G -m 256M >/dev/null; PATH=$T/bin:$PATH box --host hand start s; PATH=$T/bin:$PATH box --host hand stats --json)"
  PATH=$T/bin:$PATH box --host hand rm -f s; PATH=$T/bin:$PATH box host rm hand
  PATH=$T/bin:$PATH box host rm own; check "and is only forgotten" "running" "$(box host ls)"; refute "forgotten" own "$(box host ls)"
}

# ---- Cloud plugins with fake tools that record their arguments ----
t_providers() {
  f=$T/fake; mkdir -p "$f"
  cat > "$f/tool" <<'E'
#!/bin/bash
t=$(basename "$0"); echo "$t $*" >> "$FAKE/log"
[ "$t" = curl ] && [[ " $* " == *" -K - "* ]] && { echo "stdin $(cat)" >> "$FAKE/log"; }
[ -n "$FAIL_ON" ] && [[ "$*" == *$FAIL_ON* ]] && { echo "fake failure" >&2; exit 1; }
case "$t $*" in
*checkip*) echo 203.0.113.7 ;;
*create-security-group*) echo sg-1 ;;
*run-instances*) echo i-1 ;;
*PublicIpAddress*) echo 127.0.0.9 ;;
*State.Name*) echo running ;;
gcloud*natIP*) echo 127.0.0.9 ;;
gcloud*status*) echo TERMINATED ;;
az*group\ exists*) echo false ;;
az*publicIps*) echo 127.0.0.9 ;;
az*powerState*) echo "VM deallocated" ;;
az*tags.boxvm*) echo "$TAG" ;;
*robot-ws*) echo '{"server":{"server_number":42,"server_ip":"127.0.0.9","status":"ready"}}' ;;
curl*api2/json/nodes) echo '{"data":[{"node":"pve"}]}' ;;
curl*local/content) echo '{"data":[]}' ;;
curl*nextid) echo '{"data":"105"}' ;;
curl*/tasks/*) echo '{"data":{"status":"stopped","exitstatus":"OK","type":"t"}}' ;;
curl*/config) echo "{\"data\":{\"name\":\"boxvm-$TAG\"}}" ;;
curl*status/current) echo '{"data":{"status":"running"}}' ;;
curl*api2*) echo '{"data":"UPID:x"}' ;;
esac
E
  chmod +x "$f/tool"; for t in aws gcloud az curl; do ln -s tool "$f/$t"; done
  printf '#!/bin/sh\necho "ssh $*" >> "$FAKE/log"; echo "no route" >&2; exit 255\n' > "$f/ssh"; printf '#!/bin/sh\nexit 0\n' > "$f/sleep"; chmod +x "$f/ssh" "$f/sleep"
  export FAKE=$f PATH=$f:$PATH BOXVM_TEST_WAIT=1 ROBOT_USER=u ROBOT_PASSWORD=hunter2 PROXMOX_URL=https://pve:8006 PROXMOX_TOKEN='u@pam!x=hunter2'
  # The fake machine never answers, so creation has to stop after the plugin.
  p() { # NAME PROVIDER [options]
    : > "$f/log"; n=$1 q=$2; shift 2; o=$(TAG=$n box host create "$n" -p "$q" -y "$@"); l=$(cat "$f/log")
  }
  p a1 aws; check "aws: creates with nested virtualization" "NestedVirtualization=enabled" "$l"; check "aws: only for my address" "--port 22 --cidr 203.0.113.7/32" "$l"
  check "a machine that does not answer is kept and explained" "boxvm host rm a1" "$o"; check "and listed" "failed" "$(box host ls)"
  : > "$f/log"; box host rm -y a1; check "aws: deletes instance and group" "terminate-instances --instance-ids i-1" "$(cat "$f/log")"; check "aws: deletes group" "delete-security-group --group-id sg-1" "$(cat "$f/log")"
  export FAIL_ON=run-instances; p a2 aws; check "aws: cleans up after a failure" "delete-security-group" "$l"; refute "nothing is left" a2 "$(box host ls)"; unset FAIL_ON
  p g1 gcp -o type=n4-standard-4; check "gcp: creates" "instances create boxvm-g1 --machine-type n4-standard-4 --enable-nested-virtualization" "$l"; check "gcp: without access to the project" "--no-service-account" "$l"
  : > "$f/log"; box host rm -y g1; check "gcp: deletes" "instances delete boxvm-g1" "$(cat "$f/log")"
  p z1 azure; check "azure: creates" "vm create -g boxvm-z1 -n vm --image Ubuntu2404 --size Standard_D2s_v5" "$l"
  : > "$f/log"; check "azure: spares a group that is not ours" "not tagged" "$(TAG=other box host rm -y z1)"; refute "azure: spares" "group delete" "$(cat "$f/log")"
  TAG=z1 box host rm -y z1; check "azure: deletes" "group delete -n boxvm-z1" "$(cat "$f/log")"
  p p0 proxmox; check "proxmox: address is required" "required" "$o"
  p p1 proxmox -o ip=127.0.0.9/24 -o gateway=127.0.0.1; check "proxmox: downloads the image" "content=import" "$l"; check "proxmox: creates" "scsi0=local-lvm:0,import-from=local:import/boxvm-ubuntu-24.04.qcow2" "$l"; check "proxmox: key encoded twice" "sshkeys=ssh-ed25519%20" "$l"
  check "secrets go through stdin" "stdin header" "$l"; refute "secrets are not arguments" hunter2 "$(grep ^curl "$f/log")"
  : > "$f/log"; check "proxmox: spares a reused number" "is not boxvm-p1" "$(TAG=other box host rm -y p1)"; refute "proxmox: spares" "-X DELETE" "$(cat "$f/log")"
  TAG=p1 box host rm -y p1; check "proxmox: deletes" "-X DELETE" "$(cat "$f/log")"
  p h1 hetzner -o server=42; check "hetzner: uses the server's address" "127.0.0.9" "$l"; refute "hetzner: no secrets" hunter2 "$(grep ^curl "$f/log")"
  : > "$f/log"; check "hetzner: rm keeps the server" "keeps running" "$(box host rm -y h1)"
  check "missing tool is explained" "needs aws in PATH" "$(PATH=$T/none box host create q1 -p aws -y)"
  check "asks before creating" "pass --yes" "$(box host create q1 -p gcp)"
  check "nothing left" "[]" "$(box host ls --json)"
}
all=(providers machine); [ $# -gt 0 ] && all=("$@")
for t in "${all[@]}"; do ( mkdir -p "$T/$t"; [ "$t" = providers ] && { export XDG_DATA_HOME=$T/fakedata; mkdir -p "$XDG_DATA_HOME"; }; t_$t ) > "$T/$t.out" 2>&1 & pids+=($!); done
wait "${pids[@]}"
for t in "${all[@]}"; do echo "== $t"; cat "$T/$t.out"; grep -q "^ok" "$T/$t.out" || { echo "FAIL  $t reported nothing"; silent=1; }; done
[ -z "$silent" ] && ! grep -qE '^FAIL|command not found' "$T"/*.out
