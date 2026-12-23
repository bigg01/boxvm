#!/usr/bin/env bash
# The chart with default values must match deploy/k8s.yaml. Needs helm and PyYAML.
cd "$(dirname "$0")/.." || exit 1
set -eo pipefail
helm lint --quiet deploy/helm/boxvm
helm template boxvm deploy/helm/boxvm -n boxvm --set ingress.enabled=true,ingress.tlsSecret=x,token.value=y,storageClass=z >/dev/null
helm template boxvm deploy/helm/boxvm -n boxvm --set image.repository=localhost/boxvm | python3 -c '
import sys, yaml
def load(f): return {d["kind"]: d for d in yaml.safe_load_all(f) if d and d["kind"] != "Namespace"}
a, b = load(sys.stdin), load(open("deploy/k8s.yaml"))
a["Deployment"]["spec"]["template"]["spec"]["containers"][0].pop("imagePullPolicy")
a["Service"]["spec"].pop("type"); a["Service"]["spec"]["ports"][0].pop("targetPort")
bad = [k for k in a.keys() | b.keys() if a.get(k) != b.get(k)]
sys.exit(f"chart and deploy/k8s.yaml differ in: {bad}" if bad else print("ok    chart matches deploy/k8s.yaml"))'
