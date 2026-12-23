# Kubernetes

With `--k8s`, or `BOXVM_K8S=true`, sandboxes run in your cluster. The commands
are the same, and so is the isolation: each sandbox is a microVM in its own pod.

```mermaid
flowchart LR
  you["boxvm CLI or agent"] -- kubectl --> api["Kubernetes API"]
  browser["Browser"] --> web["boxvm-web<br/>Deployment"]
  web --> api
  api --> pod

  subgraph pod["Pod: boxvm-NAME"]
    direction TB
    init["Init container: your image<br/>exports its files"] --> disk[("Volume<br/>root disk")]
    daemon["Sandbox daemon<br/>network policy"] <-- vsock --> vm["QEMU microVM<br/>your code"]
    disk --> vm
  end

  daemon -- "allowed connections" --> net(("Network"))
```

## Requirements

- Nodes with `/dev/kvm`. Cloud VMs need nested virtualization or bare metal.
- The `vhost_vsock` module loaded on the nodes: `modprobe vhost_vsock`.
- A namespace that permits privileged pods.
- A default storage class, or one set with `--storage-class`.

If only some nodes have KVM, use a separate namespace with a default node
selector or a cluster that has only such nodes; boxvm does not choose nodes yet.

## Set up

1. Use the released image, `ghcr.io/bigg01/boxvm:0.1.0`, as `IMAGE` below. Or build
   your own and push it to a registry your cluster can pull from:

   ```console
   $ make push IMAGE=registry.example.com/boxvm:0.1.0
   ```

2. Create the namespace, a token and the web UI in the current kubectl context:

   ```console
   $ make deploy IMAGE=registry.example.com/boxvm:0.1.0
   ```

3. Run a sandbox:

   ```console
   $ export BOXVM_K8S=true BOXVM_RUNNER_IMAGE=registry.example.com/boxvm:0.1.0
   $ boxvm run -i python:3.13 -- python3 --version
   ```

To open the web UI:

```console
$ kubectl -n boxvm get secret boxvm-web -o jsonpath='{.data.token}' | base64 -d
$ kubectl -n boxvm port-forward svc/boxvm-web 7777
```

Then go to `http://127.0.0.1:7777` and paste the token.

## Differences from running locally

| | On Kubernetes |
|---|---|
| Shared directories | Not available. Use `boxvm cp` |
| Stopping | Deletes the pod and keeps the volume |
| Published ports | Listen inside the pod. Use `kubectl port-forward pod/boxvm-NAME 8080` |
| `host.internal` | The pod, not the node |
| Cluster services | Private addresses, so they need a rule such as `10.43.0.0/16:5432` |
| Image user | Commands run as root unless you set `--user` |
| Names | Lowercase letters, digits and `-` |

## Security

The pods are privileged, because Kubernetes has no other built-in way to hand
out `/dev/kvm`. Sandboxed code never runs in the pod itself, only in the VM. The
daemon and QEMU run as an unprivileged user. Still, someone who escapes from the
VM is closer to the node than on a local machine, where nothing is privileged.

Whoever can create pods in the `boxvm` namespace can take over its nodes. The
same goes for the web UI token. Use dedicated nodes for untrusted code.
