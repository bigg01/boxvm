# Prepare a VM on Proxmox VE

This page creates an Ubuntu VM on Proxmox by hand and lets boxvm run sandboxes in it.
The sandboxes are VMs inside that VM, so it needs *nested virtualization*.

> There is a shorter way: [`boxvm host create -p proxmox`](remote.md#proxmox) does all
> of this with an API token. Use this page if you do not want to give boxvm a token, or
> want to choose every setting yourself.

> The steps on Proxmox follow its documentation, but we have not run them on a real node.
> The setup inside the VM is tested with the same Ubuntu image.

Do not install boxvm on the Proxmox node itself. It would replace Proxmox's own QEMU, and
boxvm refuses to do it.

You need:

- root on the node, through SSH or **Shell** in the web interface
- a free address in your network; the examples use `192.168.1.50`, gateway `192.168.1.1`
- your public SSH key, such as `~/.ssh/id_ed25519.pub`

## 1. Allow nested virtualization on the node

```console
# cat /sys/module/kvm_intel/parameters/nested      # Intel
# cat /sys/module/kvm_amd/parameters/nested        # AMD
```

`Y` or `1` is good. Otherwise turn it on, for Intel:

```console
# echo "options kvm-intel nested=Y" > /etc/modprobe.d/kvm-intel.conf
```

or for AMD:

```console
# echo "options kvm-amd nested=1" > /etc/modprobe.d/kvm-amd.conf
```

Then restart the node, or stop all its VMs and reload the module with
`modprobe -r kvm_intel && modprobe kvm_intel` (`kvm_amd` for AMD).

## 2. Download the Ubuntu image

Still on the node:

```console
# cd /root
# wget https://cloud-images.ubuntu.com/noble/current/noble-server-cloudimg-amd64.img
# wget https://cloud-images.ubuntu.com/noble/current/SHA256SUMS
# sha256sum -c --ignore-missing SHA256SUMS
noble-server-cloudimg-amd64.img: OK
# mv noble-server-cloudimg-amd64.img ubuntu-24.04.qcow2
```

Put your **public** key into a file there:

```console
# echo 'ssh-ed25519 AAAA… you@laptop' > /root/boxvm-key.pub
```

## 3. Create the VM

`9100` is the number of the new VM; choose a free one. Change `local-lvm`, `vmbr0` and the
addresses to match your node:

```console
# qm create 9100 --name boxvm --ostype l26 --cpu host --cores 4 --memory 8192 \
    --net0 virtio,bridge=vmbr0 --scsihw virtio-scsi-pci \
    --serial0 socket --vga serial0 --onboot 1
# qm set 9100 --scsi0 local-lvm:0,import-from=/root/ubuntu-24.04.qcow2,discard=on
# qm set 9100 --ide2 local-lvm:cloudinit --boot order=scsi0
# qm set 9100 --ciuser root --sshkeys /root/boxvm-key.pub \
    --ipconfig0 ip=192.168.1.50/24,gw=192.168.1.1
# qm disk resize 9100 scsi0 60G
# qm start 9100
```

| Setting | Why |
|---|---|
| `--cpu host` | **Required.** Passes the virtualization features of the processor to the VM |
| `--memory 8192` | About 2 GB for each running sandbox, plus 1 or 2 GB for the VM |
| `60G` | Images and the disks of sandboxes |
| `ip=…` | A fixed address. `ip=dhcp` also works, but the address may change |
| `--onboot 1` | Starts the VM together with the node |

You can also use a VM that you installed from an ISO. In the web interface, set
**Hardware → Processors → Type** to `host`, then shut it down and start it again. A restart
from inside the VM is not enough.

## 4. Connect boxvm

On your own computer, connect once and confirm the host key. This also shows whether the VM
can run other VMs:

```console
$ ssh root@192.168.1.50 'grep -cwE "vmx|svm" /proc/cpuinfo'
4
```

A number other than `0` is good. To compare the host key, open **Console** of the VM in the
web interface; cloud-init prints the keys there at the first start.

Now let boxvm install what it needs. This takes a few minutes:

```console
$ boxvm host add lab root@192.168.1.50
$ boxvm --host lab run -i alpine:3.22 -- uname -r
```

To install it yourself instead, follow [the script](prepare-machine.md#2-run-the-script) or
[the manual steps](prepare-machine.md#3-by-hand) inside the VM.

To describe all of this in a file instead, use the [OpenTofu example](opentofu.md).

## Good to know

- **Network.** The VM needs internet access for packages and images. From your computer it needs only SSH. Sandboxes are in the VM's network, and private addresses need a [rule](network.md#private-addresses-need-their-own-rule). To separate them further, use another bridge or a VLAN: `--net0 virtio,bridge=vmbr0,tag=50`.
- **Live migration does not work** while nested virtualization is in use. Shut the VM down before you move it, and move it only to a node with a similar processor.
- **Several machines.** Run `qm template 9100` *before* the first start. Then use `qm clone 9100 9101 --name boxvm-2` and give each copy its own `--ipconfig0`. Do not clone a VM that has already run: the copies would share SSH host keys.
- **More memory or cores.** Shut it down, then for example `qm set 9100 --memory 16384 --cores 8`.
- **Remove it.** `boxvm host rm lab` only makes boxvm forget the machine. To delete the VM with all its sandboxes, run `qm stop 9100 && qm destroy 9100` on the node. Check the number first.

## If it does not work

| Problem | What to do |
|---|---|
| `this machine has no /dev/kvm` | Step 1 on the node, `--cpu host`, then `qm shutdown 9100` and `qm start 9100` |
| `ssh` gets no answer | Look at **Console**. Check the address, gateway and bridge, then `qm cloudinit update 9100` and restart |
| `Permission denied (publickey)` | `qm config 9100` must show `sshkeys`. It has to be the public half of the key you use |
| `storage 'local-lvm' does not exist` | `pvesm status` lists the names on your node |
| Packages cannot be downloaded | The VM has no internet access or no DNS: `qm set 9100 --nameserver 192.168.1.1`, then restart |

More in [Check the result](prepare-machine.md#check-the-result) and
[Troubleshooting](troubleshooting.md). Sources:
[Nested Virtualization](https://pve.proxmox.com/wiki/Nested_Virtualization),
[Cloud-Init Support](https://pve.proxmox.com/wiki/Cloud-Init_Support) and
[qm](https://pve.proxmox.com/pve-docs/qm.1.html) in the Proxmox documentation.
