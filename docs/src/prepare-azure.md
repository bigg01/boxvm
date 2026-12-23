# Prepare a VM on Azure

This page creates an Ubuntu VM on Microsoft Azure by hand and lets boxvm run sandboxes in it.
The sandboxes are VMs inside that VM, so it needs *nested virtualization*.

> There is a shorter way: [`boxvm host create -p azure`](remote.md#create-a-machine) does all
> of this. Use this page if you want your own network, no public address, or an existing VM.

> The commands follow Microsoft's documentation and exist in the current `az`, but we have not
> run them in a real subscription. The setup inside the VM is tested with Ubuntu 24.04.

**The VM costs money until you deallocate it, and its disk and address until you delete them.**
[Delete it](#stop-or-delete-it) when you no longer need it.

You need [`az`](https://learn.microsoft.com/en-us/cli/azure/install-azure-cli), logged in, and
a public SSH key. The examples use these values; set your own:

```console
$ az login
$ export GROUP=boxvm VM=boxvm-1 LOCATION=westeurope
```

## 1. Choose a size

Nothing has to be switched on, but the size must support nested virtualization. Look for
*Nested Virtualization: Supported* on the page of a size series.

| Series | Works |
|---|---|
| [Dsv5](https://learn.microsoft.com/en-us/azure/virtual-machines/sizes/general-purpose/dsv5-series), [Dsv6](https://learn.microsoft.com/en-us/azure/virtual-machines/sizes/general-purpose/dsv6-series) | Yes |
| B, the cheap "burstable" sizes | Do not count on it |
| Sizes with a `p`, such as Dpsv5 | **No**: they are Arm, and boxvm needs x86-64 |

`Standard_D2s_v5` (2 CPUs, 8 GB) is enough for two or three small sandboxes. Check that your
subscription may use it in your region. The last column should say `None`:

```console
$ az vm list-skus --location $LOCATION --size Standard_D2s_v5 --resource-type virtualMachines --output table
```

## 2. Create the VM

A resource group of its own makes it easy to delete everything later:

```console
$ az group create --name $GROUP --location $LOCATION
$ az vm create --resource-group $GROUP --name $VM \
    --image Ubuntu2404 --size Standard_D2s_v5 --os-disk-size-gb 60 \
    --admin-username azureuser --ssh-key-values ~/.ssh/id_ed25519.pub \
    --public-ip-sku Standard --nsg-rule SSH
```

The answer contains `publicIpAddress`. Without `--assign-identity`, the VM gets no access to
your subscription.

> A sandbox may reach `169.254.169.254`, the metadata service, only with an explicit rule.
> Do not add one.

SSH is now open to the whole internet, with keys only. Allow only your own address:

```console
$ az network nsg rule update --resource-group $GROUP --nsg-name ${VM}NSG \
    --name default-allow-ssh --source-address-prefixes $(curl -s https://checkip.amazonaws.com)/32
```

### Use a VM you already have

If its size does not support nested virtualization, change the size. **This restarts the VM:**

```console
$ az vm resize --resource-group $GROUP --name $VM --size Standard_D2s_v5
```

## 3. Set up SSH

Give the VM a name in `~/.ssh/config`:

```text
Host boxvm-azure
  HostName 203.0.113.7
  User azureuser
  IdentityFile ~/.ssh/id_ed25519
```

Connect once and confirm the host key. A number other than `0` means that nested
virtualization works:

```console
$ ssh boxvm-azure 'grep -cwE "vmx|svm" /proc/cpuinfo'
2
```

### Without a public address

Create the VM with `--public-ip-address "" --nsg-rule NONE`, and reach it in one of these ways:

- **VPN or ExpressRoute:** use the private address as `HostName`.
- **Azure Bastion**, Standard or Premium, with *Native Client Support*. It costs money for every hour it exists. Keep a tunnel open in one terminal:

  ```console
  $ az network bastion tunnel --resource-group $GROUP --name my-bastion \
      --target-resource-id $(az vm show --resource-group $GROUP --name $VM --query id --output tsv) \
      --resource-port 22 --port 50022
  ```

  and use `HostName 127.0.0.1` and `Port 50022` in `~/.ssh/config`.

The VM also needs a way to the internet for packages and images, such as a NAT gateway.

## 4. Connect boxvm

This takes a few minutes:

```console
$ boxvm host add azure azureuser@boxvm-azure
$ boxvm --host azure run -i alpine:3.22 -- uname -r
```

The user `azureuser` has `sudo` and will run the sandboxes. To use one without `sudo`, which
is safer, follow [the script](prepare-machine.md#2-run-the-script) on the VM and use
`--prepared`.

To describe all of this in a file instead, use the [OpenTofu example](opentofu.md).

## Stop or delete it

```console
$ az vm deallocate --resource-group $GROUP --name $VM
$ az vm start --resource-group $GROUP --name $VM
```

> Use `deallocate`. After `az vm stop`, or a shutdown inside the VM, you still pay for the
> CPUs and memory.

The public address stays the same, and costs money until you delete it.

`boxvm host rm azure` only makes boxvm forget the VM. To delete it for good, first look at what
is in the resource group:

```console
$ az resource list --resource-group $GROUP --output table
```

**This deletes everything in that list**, with all sandboxes. Do it only if the group was made
for boxvm:

```console
$ az group delete --name $GROUP
```

## If it does not work

| Problem | What to do |
|---|---|
| `this machine has no /dev/kvm` | Check the size. If it should work, create the VM again with `--security-type Standard`: the default, Trusted Launch, may not allow nested virtualization on every size |
| `SkuNotAvailable` | Try another region or size |
| `QuotaExceeded` | `az vm list-usage --location $LOCATION --output table`, then ask for more in the portal |
| SSH does not answer | Your own address may have changed: repeat the `nsg rule update` |
| `Permission denied (publickey)` | The user is `azureuser`, and the key must be the one from step 2 |
| `Host key verification failed` | Connect once with `ssh` and confirm the key |

More in [Check the result](prepare-machine.md#check-the-result) and
[Troubleshooting](troubleshooting.md). Sources: Microsoft's pages on
[az vm](https://learn.microsoft.com/en-us/cli/azure/vm),
[network rules](https://learn.microsoft.com/en-us/cli/azure/network/nsg/rule) and
[Bastion](https://learn.microsoft.com/en-us/azure/bastion/native-client).
