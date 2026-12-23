#!/usr/bin/env bash
# Tests the images of the aws, azure, gcp and hetzner profiles with made-up accounts and fake
# CLIs, without network. Build them first: make image-cloud. Usage: tests/cloud.sh [cloud...]
cd "$(dirname "$0")/.." || exit 1
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT; TAG=${CLOUD_TAG:-latest}
cat > "$T/in.sh" <<'IN'
ok() { if [[ "$3" == *"$2"* ]]; then echo "ok    $C: $1"; else echo "FAIL  $C: $1: expected '$2', got: ${3:0:700}"; fi; }
no() { if [[ "$3" == *"$2"* ]]; then echo "FAIL  $C: $1: found '$2'"; else echo "ok    $C: $1"; fi; }
C=$BOXVM_CLOUD; cd; mkdir -p f .kube .aws/sso/cache .azure .config/gcloud/configurations; export PATH=$HOME/f:$PATH
echo 'PATH=$HOME/f:$PATH' | cat - .bashrc > b && mv b .bashrc # login shells start with a PATH of their own
plain() { sed -E 's/\x1b\[[0-9;]*m//g; s/\x1b\][^\a]*\a//g; s/\x1b\[\?[0-9]+[hl]//g; s/\r//g'; }
# A real interactive shell on a terminal, with these lines typed into it.
tty_() { (sleep 1.5; while IFS= read -r l; do printf '%s\n' "$l"; sleep .7; done; printf 'exit\n'; sleep .3) | TERM=xterm COLUMNS=150 timeout -k 2 25 script -qec 'stty cols 150; bash -l' /dev/null | plain; }
fake() { printf '#!/bin/bash\necho "%s $*" >> ~/calls\ncase "$*" in\n%s\nesac\n' "$1" "$2" > f/$1; chmod +x f/$1; }
fake fzf '*) tail -n 1;;'; fake kubelogin; fake kubectl '*) echo ran-kubectl "$@";;'

o=$(tty_ <<< 'cloud tip')
ok greeting 'cloud shows what you can do' "$o"; ok 'not logged in' 'not logged in: cloud login' "$o"; no 'shell has no errors' 'command not found' "$o"

echo 'current-context: gke_shop_eu_blue' > .kube/config
case $C in
  aws) printf '[default]\nregion = eu-west-1\n[profile shop-prod]\nregion = eu-central-1\nsso_session = s\n[profile dev]\nregion = us-east-1\n' > .aws/config
    echo "{\"accessToken\":\"x\",\"expiresAt\":\"$(date -ud '+42 min 30 sec' +%FT%TZ)\"}" > .aws/sso/cache/a.json; echo '{"clientSecret":"x","expiresAt":"2099-01-01T00:00:00Z"}' > .aws/sso/cache/b.json
    fake aws '*list-profiles) printf "default\ndev\nshop-prod\n";; *get-caller*) echo "{\"Account\":\"123456789012\",\"Arn\":\"arn:aws:iam::123456789012:user/me\"}";;
      *list-clusters*) printf "one\ttwo\n";; *list-regions*) printf "us-east-1\teu-west-3\n";; "configure get region") echo eu-central-1;;
      *get-resources*) echo "[\"arn:aws:s3:::photos\",\"arn:aws:ec2:eu-central-1:1:instance/i-1\"]";;
      *get-cost*) echo "{\"ResultsByTime\":[{\"Groups\":[{\"Keys\":[\"Amazon EC2\"],\"Metrics\":{\"UnblendedCost\":{\"Amount\":\"60.5\",\"Unit\":\"USD\"}}},{\"Keys\":[\"S3\"],\"Metrics\":{\"UnblendedCost\":{\"Amount\":\"6.05\",\"Unit\":\"USD\"}}}]}]}";;
      *) echo ran-aws "$@";;'
    who=shop-prod place=eu-central-1 cli=aws del='aws s3 rb s3://photos' use=shop-prod region=us-east-1 k8s='eks update-kubeconfig --name two' ls=photos cost=66.55 ;;
  azure) printf '\xef\xbb\xbf{"subscriptions":[{"name":"dev","isDefault":false},{"name":"Shop Production","isDefault":true}]}' > .azure/azureProfile.json; printf '[defaults]\nlocation = westeurope\n' > .azure/config
    fake az '*"account list "*) printf "id-1\tdev\nid-2\tShop Production\n";; *"account show"*tsv) echo id-2;; *"account show"*) echo "{\"subscription\":\"Shop Production\",\"id\":\"id-2\",\"tenant\":\"t\",\"identity\":\"me@example.com\"}";;
      *list-locations*) printf "westeurope\tWest Europe\nnorway\tNorway\n";; "aks list"*) printf "one\tg1\tx\ntwo\tg2\tx\n";; "resource list"*) printf "vm\tphotos\tg\tx\n";;
      rest*) echo "{\"properties\":{\"rows\":[[60.5,\"VMs\",\"EUR\"],[6.05,\"Storage\",\"EUR\"]]}}";; *) echo ran-az "$@";;'
    who='Shop Production' place=westeurope cli=az del='az group delete -n x' use='account set --subscription id-2' region=defaults.location=westeurope k8s='aks get-credentials --overwrite-existing -n two -g g2' ls=photos cost=66.55 ;;
  gcp) echo main > .config/gcloud/active_config; printf '[core]\naccount = me@example.com\nproject = shop-prod\n\n[compute]\nregion = europe-west6\n' > .config/gcloud/configurations/config_main
    fake gcloud '"projects list"*) printf "dev-1\tDev\nshop-prod\tShop\n";; "config list"*) echo "{\"core\":{\"project\":\"shop-prod\",\"account\":\"me@example.com\"}}";; "config get project") echo shop-prod;;
      *"regions list"*) printf "europe-west6\nus-central1\n";; *"clusters list"*) printf "one\teurope-west6\ntwo\tus-central1\n";; asset*) printf "bucket\tphotos\teu\n";; *) echo ran-gcloud "$@";;'
    who=shop-prod place=europe-west6 cli=gcloud del='gcloud compute instances delete x' use='config set project shop-prod' region='compute/region us-central1' k8s='get-credentials two --dns-endpoint --location us-central1' ls=photos cost=billing/linkedaccount ;;
  hetzner) # The real CLI, with an API made of these answers.
    cat > api.py <<'P'
import http.server, json
fsn = {"name": "fsn1", "city": "Falkenstein"}; m = lambda n: {"price_monthly": {"net": n, "gross": "99"}, "location": "fsn1"}
def server(i, n, b): return {"id": i, "name": n, "status": "running", "server_type": {"id": 1, "name": "cx1"}, "location": fsn, "backup_window": b, "public_net": {"ipv4": {"ip": f"203.0.113.{i}"}}}
A = {"locations": [fsn, {"name": "hel1", "city": "Helsinki"}], "servers": [server(1, "one", None), server(2, "two", "22-02")],
  "volumes": [{"id": 3, "name": "photos", "size": 100, "location": fsn}], "primary_ips": [{"id": 4, "name": "ip", "type": "ipv4", "ip": "203.0.113.1", "location": fsn}],
  "images": [{"id": 5, "type": "snapshot", "description": "before", "image_size": 10}],
  "pricing": {"currency": "EUR", "server_types": [{"name": "cx1", "prices": [m("20")]}], "primary_ips": [{"type": "ipv4", "prices": [m("0.5")]}], "floating_ips": [], "load_balancer_types": [],
    "server_backup": {"percentage": "20"}, "volume": {"price_per_gb_month": {"net": "0.2"}}, "image": {"price_per_gb_month": {"net": "0.205"}}}}
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(s):
        k = s.path.split("?")[0].strip("/").split("/")[0]; q = s.path.partition("name=")[2].split("&")[0]; v = A.get(k, [])
        if q: v = [x for x in v if x.get("name") == q]
        b = json.dumps({k: v}).encode(); s.send_response(200); s.send_header("Content-Type", "application/json"); s.end_headers(); s.wfile.write(b)
    def log_message(s, *a): pass
http.server.ThreadingHTTPServer(("127.0.0.1", 8099), H).serve_forever()
P
    python3 api.py & export HCLOUD_ENDPOINT=http://127.0.0.1:8099 HETZNER_ENDPOINT=http://127.0.0.1:8099; sleep .5
    for n in shop-prod dev; do HCLOUD_TOKEN=$(printf 'a%.0s' {1..64}) hcloud context create --token-from-env $n >/dev/null 2>&1; done; hcloud context use shop-prod; mkdir -p .config/boxvm-cloud; echo fsn1 > .config/boxvm-cloud/location
    printf '#!/bin/bash\necho "hcloud $*" >> ~/calls\ncase "$*" in "server delete"*|"server create"*|describe*) echo ran-hcloud "$@";; *) exec /usr/local/bin/hcloud "$@";; esac\n' > f/hcloud; chmod +x f/hcloud
    fake ssh '*) printf "apiVersion: v1\nclusters:\n- cluster:\n    server: https://127.0.0.1:6443\n  name: default\ncontexts:\n- context:\n    cluster: default\n    user: default\n  name: default\ncurrent-context: default\n";;'
    who=shop-prod place=fsn1 cli=hcloud del='hcloud server delete two' use='context use dev' region=hel1 k8s='root@203.0.113.2 cat /etc/rancher/k3s/k3s.yaml' ls=photos cost=66.55 ;;
esac
[ $C = aws ] && export AWS_PROFILE=shop-prod
mkdir r; cd r; git init -q -b 'x$(id>pwned)`id>pwned`'; git -c user.name=t -c user.email=t@localhost commit -q --allow-empty -m x
o=$(tty_ <<< $'false\nsleep 3\n'); cd
ok 'who' "$who" "$o"; ok 'where' "◎ $place" "$o"; ok 'cluster' '⎈ blue' "$o"; ok 'production' ' PROD ' "$o"; ok 'exit code' '1 ❯' "$o"; ok 'slow command' 'took 3s' "$o"
ok 'branch is only text' '⎇ x$(id>pwned)' "$o"; no 'branch does not run' yes "$([ -e pwned ] || [ -e r/pwned ] && echo yes)"
[ $C = aws ] && ok 'login time' 'login 42m' "$o"

o=$(tty_ <<< "$del"$'\nwrong name\n'); ok 'delete in production asks' 'Type that name' "$o"; ok 'wrong name' 'Nothing was done' "$o"; no 'and it did not run' "ran-$cli" "$o"
o=$(tty_ <<< "$del"$'\n'"$who"$'\n'); ok 'right name' "ran-$cli" "$o"
o=$(tty_ <<< "$cli describe things"); no 'reading does not ask' 'Type that name' "$o"; ok 'and it runs' "ran-$cli describe" "$o"
o=$(tty_ <<< 'kubectl delete pod x'); ok 'the cluster decides for kubectl' 'ran-kubectl delete pod x' "$o"

: > calls; ok use "$([ $C = aws ] && echo 123456789012 || { [ $C = hetzner ] && echo "servers  2" || echo identity; })" "$(cloud use 2>&1)"; ok 'use, really' "$use" "$(cat calls .config/boxvm-cloud/profile 2>/dev/null)"
: > calls; cloud region >/dev/null 2>&1; ok region "$region" "$(cat calls .config/boxvm-cloud/location 2>/dev/null)"; : > calls; cloud k8s >/dev/null 2>&1; ok k8s "$k8s" "$(cat calls)"
ok ls "$ls" "$(cloud ls 2>&1 | plain)"; ok cost "$cost" "$(cloud cost 2>&1 | plain)"; ok 'unknown command' 'unknown command' "$(cloud nope 2>&1)"
[ $C = aws ] && { : > calls; cloud login >/dev/null 2>&1; ok 'login again' 'sso login --use-device-code' "$(cat calls)"; }
[ $C = azure ] && ok 'bicep starts' 'Bicep CLI' "$(bicep --version 2>&1)"
if [ $C = hetzner ]; then
  o=$(tty_ <<< $'hcloud server create --name x\nhcloud server create --name y --location nbg1\nhcloud server poweroff two\nno\n')
  ok 'creates where you chose' 'ran-hcloud server create --name x --location=hel1' "$o"; ok 'or where you say' $'--name y --location nbg1\n' "$o"
  rm f/kubectl .kube/config; cloud use shop-prod >/dev/null; o=$(cloud k8s two 2>&1; kubectl config view); ok 'k3s: address' 'server: https://203.0.113.2:6443' "$o"; ok 'k3s: name' 'current-context: two' "$o"
  ok 'k3s: keeps the others' 'one two' "$(cloud k8s one >/dev/null 2>&1; kubectl config get-contexts -o name | xargs)"; ok 'k3s: private' 600 "$(stat -c %a .kube/config)"; fake ssh '*) exit 255;;'
  ok 'k3s: says what to allow' 'allow 203.0.113.2:22 203.0.113.2:6443' "$(cloud k8s two 2>&1)"; ok 'k3s: a failure changes nothing' 'one two config' "$(kubectl config get-contexts -o name | xargs) $(ls .kube | grep -v cache | xargs)"
fi
tty_ <<< $'e note.txt\nhello\x13\x11' >/dev/null; ok 'fresh edits and saves' hello "$(cat note.txt 2>&1)"; ok 'fresh is the editor' fresh "$EDITOR"
ok 'fresh sends nothing home' '"check_for_updates": false' "$(fresh --cmd config show 2>&1)"
tab() { local w=$1; shift; ok "tab: $1" "$w" "$(tty_ <<< "$1"$'\t')"; }
tab 'cloud whoami' 'cloud who'; tab 'tf validate' 'tf val'; tab 'helm repo' 'helm rep'; tab "cloud region $(cloud names region | tail -n 1)" "cloud region $(cloud names region | tail -n 1 | cut -c1-5)"
tab 'cloud k8s two' 'cloud k8s tw'
case $C in
  aws) tab 'cloud use shop-prod' 'cloud use shop'; tab 'describe-instance-attribute' 'aws ec2 describe-instance-att'; tab 'eksctl create' 'eksctl crea' ;;
  azure) tab 'set --subscription Shop Production' 'cloud use sho'; tab 'bicep lint' 'bicep li' ;;
  gcp) tab 'cloud use shop-prod' 'cloud use shop'; tab 'gcloud projects' 'gcloud proj'; tab 'bq query' 'bq que' ;;
  hetzner) tab 'cloud use shop-prod' 'cloud use shop'; tab 'hcloud load-balancer' 'hcloud load-balancer cre' ;;
esac
echo done
IN
all=(aws azure gcp hetzner); [ $# -gt 0 ] && all=("$@"); bad=0
for c in "${all[@]}"; do podman run --rm --network none -v "$T/in.sh:/in.sh:ro,z" "ghcr.io/bigg01/boxvm-$c:$TAG" bash /in.sh > "$T/$c.out" 2>&1 & done; wait
for c in "${all[@]}"; do cat "$T/$c.out"; if ! grep -q '^done' "$T/$c.out" || grep -q '^FAIL' "$T/$c.out"; then bad=1; fi; done
exit $bad
