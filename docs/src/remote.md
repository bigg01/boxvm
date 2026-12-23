# Remote machines and clouds

Sandboxes can run on another Linux machine instead of yours: a server in your
rack, a VM on Proxmox, or an instance at a cloud provider. boxvm reaches it over
SSH, so the machine needs no open port besides SSH and no Kubernetes.

```console
$ boxvm host add big root@203.0.113.7
$ boxvm --host big run -i python:3.13
```

`--host` works with every command, also `code`, `serve`, `tui` and `mcp`. To make
a machine the default, set `BOXVM_HOST=big`.

## Which machines work

The machine needs an x86-64 CPU and `/dev/kvm`. Many cloud servers do not offer it.

| Where | Use | Works with |
|---|---|---|
| Your own server | `host add` | Any with KVM. Debian, Ubuntu and Fedora can be set up |
| Hetzner dedicated | `host add`, or `host create -p hetzner` | Servers you already ordered |
| Hetzner Cloud | | **Does not work**: [no nested virtualization](https://docs.hetzner.com/cloud/servers/faq/) |
| Proxmox VE | `host create -p proxmox` | Nodes that allow nested virtualization |
| Amazon EC2 | `host create -p aws` | [Intel types of generation 7 and 8, such as m8i and m7i](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/amazon-ec2-nested-virtualization.html) |
| Google Compute Engine | `host create -p gcp` | [Most Intel types, not e2](https://docs.cloud.google.com/compute/docs/instances/nested-virtualization/overview) |
| Microsoft Azure | `host create -p azure` | [Dsv5](https://learn.microsoft.com/en-us/azure/virtual-machines/sizes/general-purpose/dsv5-series) and similar |

> The cloud plugins are tested against imitations of the provider's tools, not
> with paid machines. After the first `host create`, check in the provider's
> console that everything looks right, and again after `host rm`.

## Use a machine you have

`boxvm host add NAME [USER@]ADDRESS[:PORT]` uses your own SSH settings, so names
from `~/.ssh/config` work. Log in as root or as a user with `sudo`. It installs
QEMU, podman and the other packages, copies the `boxvm` you are running, and

- as root, creates a user `boxvm` that runs the sandboxes without root;
- on Ubuntu, allows unprivileged user namespaces, which bubblewrap needs.

To run these steps as a script or by hand, or without giving boxvm root, see
[Prepare a remote machine](prepare-machine.md). To create the VM yourself, there are guides
for [Proxmox](prepare-proxmox.md), [Google Cloud](prepare-gcp.md), [AWS](prepare-aws.md) and
[Azure](prepare-azure.md), and [OpenTofu examples](opentofu.md) for all four.

## Create a machine

```console
$ boxvm host providers
$ boxvm host create build-1 --provider gcp -o type=n2-standard-4 -o zone=europe-west6-a
$ boxvm --host build-1 run
$ boxvm host stop build-1
$ boxvm host rm build-1
```

**A machine costs money until you delete it**, for some providers also while it is
stopped. `host rm` deletes it with all its sandboxes. If a setup fails, the machine
stays; repeat with `host setup`, or delete it.

In the [web UI](web.md), press **Machines**. In the [terminal UI](tui.md), press `m`.

![Creating a machine in the web UI](images/web-ui-machines.png)

boxvm does not ask for cloud passwords. It calls the provider's own tool with the
login you already have:

| Provider | Needs |
|---|---|
| `aws` | `aws`, logged in |
| `gcp` | `gcloud`, logged in |
| `azure` | `az`, logged in |
| `proxmox` | `curl`, `jq`, and `PROXMOX_URL`, `PROXMOX_TOKEN` |
| `hetzner` | `curl`, `jq`, and `ROBOT_USER`, `ROBOT_PASSWORD` |

Variables can also be in `~/.config/boxvm/providers/NAME.env`, for example
`proxmox.env`. A server started from a desktop or service needs that. Make the file
readable only by you.

### Proxmox

```sh
# ~/.config/boxvm/providers/proxmox.env
PROXMOX_URL=https://pve.example.com:8006
PROXMOX_TOKEN=boxvm@pve!cli=00000000-0000-0000-0000-000000000000
# for a certificate that your system does not trust:
PROXMOX_CACERT=/home/me/pve-root-ca.pem
```

```console
$ boxvm host create lab -p proxmox -o ip=192.168.1.50/24 -o gateway=192.168.1.1
```

- The token needs these privileges: `VM.Allocate`, `VM.Audit`, `VM.PowerMgmt`, `VM.Config.*`, `Datastore.Audit`, `Datastore.AllocateSpace`, `Datastore.AllocateTemplate`, `SDN.Use` and `Sys.AccessNetwork`.
- Allow the content type **Import** on the storage `local`: the Ubuntu image is downloaded there once.
- On the node, `cat /sys/module/kvm_intel/parameters/nested` (or `kvm_amd`) must print `Y` or `1`.

Do not add the Proxmox node itself with `host add`; boxvm refuses that.

## What is different from this machine

- Directories cannot be shared. `boxvm --host NAME code` copies the project into the sandbox, as on Kubernetes, and `boxvm cp` copies files.
- Published ports listen on the remote machine's `127.0.0.1`. Forward them with `ssh -L`.
- After you update boxvm, run `boxvm host setup NAME` to update it there too.

## Security

- Network rules are enforced on the remote machine, outside the sandbox. Sandboxes there have its network position: private addresses still need a rule.
- Machines from `aws`, `gcp` and `azure` get a host key from boxvm at first boot, so the first connection is already verified. For Proxmox and `host add`, compare the key as usual.
- On AWS only your current address may connect. On Google Cloud and Azure, SSH is open to the internet, with keys only.
- boxvm's key for created machines is `~/.local/share/boxvm/hosts/key`.
- [MCP](agents.md) clients cannot see, create or choose machines. You choose one with `boxvm --host NAME mcp`.
- Whoever has the token of `boxvm serve` can create machines with your cloud login.

## Write a provider

A provider is an executable in `~/.config/boxvm/providers/`; its file name is the
name of the provider. Comments at the top describe it to all three interfaces:

```sh
#!/bin/sh
# title: My cloud
# needs: mycloud
# env: MYCLOUD_TOKEN
# note: Costs money until you delete it.
# option: size=large | Must support nested virtualization
set -eu
case $1 in
create)
  id=$(mycloud create --name "boxvm-$BOXVM_NAME" --size "$OPT_size" --user-data "$BOXVM_USER_DATA")
  echo "{\"id\": \"$id\", \"address\": \"$(mycloud ip "$id")\", \"host_key\": true}" ;;
start) mycloud start "$2" >&2; echo "{\"address\": \"$(mycloud ip "$2")\"}" ;;
stop) mycloud stop "$2" >&2 ;;
status) mycloud status "$2" ;;
delete) mycloud delete "$2" >&2 ;;
esac
```

| Given | |
|---|---|
| `$1`, `$2` | Action, and the `id` that `create` returned |
| `OPT_…` | Options, or their defaults |
| `BOXVM_NAME` | Name of the machine |
| `BOXVM_USER_DATA` | cloud-init file that lets boxvm log in as root |
| `BOXVM_PUBLIC_KEY` | The same key, for clouds without cloud-init |

`create` prints one line of JSON last. Set `host_key` only if the machine used
`BOXVM_USER_DATA`. A `port` is optional, and `"own_key": true` means that your SSH
settings are used. If `create` fails, delete what it made before you exit. `status`
prints `running` or `stopped`. Messages go to standard error.

The [built-in providers](https://github.com/bigg01/boxvm/tree/main/providers) are
such scripts. One with the same name in your directory replaces them.
