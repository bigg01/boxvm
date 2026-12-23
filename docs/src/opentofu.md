# Create machines with OpenTofu

[OpenTofu](https://opentofu.org) creates a machine from a description in files. That is
useful if you keep your other infrastructure like this, or want to repeat or review it. The
same files work with Terraform 1.8 or newer.

For a single machine, [`boxvm host create`](remote.md#create-a-machine) is simpler. To do each
step by hand, see the guides for [Proxmox](prepare-proxmox.md), [Google Cloud](prepare-gcp.md),
[AWS](prepare-aws.md) and [Azure](prepare-azure.md); they also explain which machine types work.

| Example | Creates |
|---|---|
| [`aws`](#aws) | Instance, firewall, fixed address |
| [`gcp`](#google-cloud) | VM, network of its own, firewall, fixed address |
| [`azure`](#azure) | Resource group with VM, network, firewall, fixed address |
| [`proxmox`](#proxmox-example) | VM from the Ubuntu image |

> We checked the examples with the real providers' definitions and a simulated run, but did
> not create paid machines or use a real Proxmox node. The file that prepares the VMs at the
> first start is tested in a real Ubuntu 24.04 VM. Read what `tofu plan` prints before you apply it.

## Get the files

The examples use a script from the repository, so take all of it:

```console
$ git clone https://github.com/bigg01/boxvm
$ cd boxvm/examples/opentofu
```

## AWS, Google Cloud and Azure

**These cost money until you run `tofu destroy`.**

Log in with the provider's own tool (`aws`, `gcloud auth application-default login` or
`az login`), then go to the directory and write your settings to `terraform.tfvars`:

```hcl
ssh_public_key = "ssh-ed25519 AAAA… you@laptop"
ssh_from       = "203.0.113.7/32"       # your address; only it may connect
```

Google Cloud also needs `project = "my-project"`. For Azure, set the subscription:
`export ARM_SUBSCRIPTION_ID=$(az account show --query id --output tsv)`.

```console
$ cd aws                                  # or gcp, azure
$ tofu init
$ tofu plan
$ tofu apply
$ IP=$(tofu output -raw address)
```

At its first start, the VM creates a user `boxvm` without `sudo` and prepares itself. Connect
once, confirm the host key and wait until it is ready, which takes a few minutes:

```console
$ ssh boxvm@$IP 'until [ -e /var/lib/boxvm-ready ]; do sleep 5; done; echo ready'
ready
```

Then add it:

```console
$ boxvm host add --prepared cloud boxvm@$IP
$ boxvm --host cloud run -i alpine:3.22 -- uname -r
```

If it does not become ready, log in as the administrator and read the log. The administrator
is `ubuntu`, or `azureuser` on Azure:

```console
$ ssh ubuntu@$IP sudo journalctl -u boxvm-prepare
```

## Proxmox

Allow [nested virtualization](prepare-proxmox.md#1-allow-nested-virtualization-on-the-node) on
the node, and the content type **Import** on the storage for the image. The API token needs the
[same privileges](remote.md#proxmox) as boxvm's own plugin.

```console
$ cd proxmox
$ export PROXMOX_VE_ENDPOINT=https://pve.example.com:8006/
$ export PROXMOX_VE_API_TOKEN='boxvm@pve!cli=00000000-0000-0000-0000-000000000000'
```

`terraform.tfvars`:

```hcl
node           = "pve"
address        = "192.168.1.50/24"
gateway        = "192.168.1.1"
ssh_public_key = "ssh-ed25519 AAAA… you@laptop"
```

Here boxvm prepares the VM, so there is no `--prepared`:

```console
$ tofu init && tofu apply
$ ssh root@192.168.1.50 true              # confirm the host key
$ boxvm host add lab root@192.168.1.50
```

## Change or delete it

- **More CPUs or memory:** change the variable and apply. The VM restarts.
- **A newer Ubuntu image** is ignored on purpose. It would replace the VM and delete all sandboxes. Update the VM with `apt` instead.
- If `tofu plan` says `must be replaced` for the VM or its disk, applying it **deletes all sandboxes**.
- **Your address changed:** change `ssh_from` and apply.
- **Delete everything:**

  ```console
  $ boxvm host rm cloud
  $ tofu destroy
  ```

Keep `terraform.tfstate`: without it, OpenTofu does not know what it created. The examples put
no passwords or tokens in it.

## The files

### First start

All three clouds use this:

```yaml
{{#include ../../examples/opentofu/cloud-init.yaml.tftpl}}
```

### AWS

```hcl
{{#include ../../examples/opentofu/aws/main.tf}}
```

### Google Cloud

```hcl
{{#include ../../examples/opentofu/gcp/main.tf}}
```

### Azure

```hcl
{{#include ../../examples/opentofu/azure/main.tf}}
```

### Proxmox example

```hcl
{{#include ../../examples/opentofu/proxmox/main.tf}}
```
