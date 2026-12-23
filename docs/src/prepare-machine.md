# Prepare a remote machine

A [remote machine](remote.md) needs QEMU, podman and a few settings before it can run
sandboxes. There are three ways to get there. All give the same result.

| Way | Use it when |
|---|---|
| [`boxvm host add`](#1-let-boxvm-do-it) | You can log in as root, or with sudo |
| [The script](#2-run-the-script) | You want to read it first, or put it in a machine image, cloud-init or Ansible |
| [By hand](#3-by-hand) | Your distribution has neither `apt` nor `dnf`, or you want to decide on each step |

No machine yet? Create one by hand on [Proxmox](prepare-proxmox.md),
[Google Cloud](prepare-gcp.md), [AWS](prepare-aws.md) or [Azure](prepare-azure.md) first.

## Check the machine

It needs an x86-64 processor with virtualization. Run this on it:

```console
$ uname -m
x86_64
$ ls /dev/kvm
/dev/kvm
```

If `/dev/kvm` is missing, turn on VT-x or AMD-V in the firmware. If it is a VM, turn on
nested virtualization where it runs; [not every cloud offers it](remote.md#which-machines-work).
Plan about 2 GB of memory for each running sandbox and 20 GB of disk for images.

Connect once with `ssh root@203.0.113.7` from your computer and compare the host key.
boxvm uses your SSH settings and refuses a machine that `ssh` does not know.

## 1. Let boxvm do it

```console
$ boxvm host add big root@203.0.113.7
$ boxvm --host big run -i alpine:3.22 -- uname -r
```

As root, this creates a user `boxvm` that runs the sandboxes. With another user it uses
`sudo`, and that user runs them.

## 2. Run the script

`prepare-host.sh` is the script that `host add` uses. Download it, read it, and run it on
the machine as root:

```console
# curl -fsSLO https://raw.githubusercontent.com/bigg01/boxvm/v0.6.0/assets/prepare-host.sh
# less prepare-host.sh
# sh prepare-host.sh boxvm
```

`boxvm` is the user that will run the sandboxes. If it does not exist, the script creates it
without root rights and copies root's `authorized_keys`, if there are any.

Give your own key to that user, if it does not have it yet:

```console
# install -d -m 700 -o boxvm -g boxvm ~boxvm/.ssh
# echo 'ssh-ed25519 AAAA… you@laptop' >> ~boxvm/.ssh/authorized_keys
# chown boxvm:boxvm ~boxvm/.ssh/authorized_keys
```

Then connect from your computer. `--prepared` installs only the `boxvm` program, in the
user's home directory, and never asks for root:

```console
$ boxvm host add --prepared big boxvm@203.0.113.7
```

<details>
<summary>The whole script</summary>

```sh
{{#include ../../assets/prepare-host.sh}}
```

</details>

## 3. By hand

Run these on the machine as root.

1. Install the packages. On Debian or Ubuntu:

   ```console
   # apt update
   # apt install --no-install-recommends qemu-system-x86 qemu-utils virtiofsd bubblewrap \
       podman uidmap e2fsprogs tar passt slirp4netns dbus-user-session ca-certificates
   ```

   On Fedora:

   ```console
   # dnf install qemu-system-x86-core qemu-img virtiofsd bubblewrap podman e2fsprogs tar
   ```

   > Do not do this on a Proxmox host: it would replace Proxmox's own QEMU. Create a VM there instead.

2. Load the kernel module now and at every start. If it is missing on Ubuntu, install
   `linux-modules-extra-$(uname -r)` first:

   ```console
   # modprobe vhost_vsock
   # echo vhost_vsock > /etc/modules-load.d/boxvm.conf
   ```

3. Only on Ubuntu: allow unprivileged user namespaces, which bubblewrap needs. This lifts
   a protection for all programs on the machine:

   ```console
   # echo kernel.apparmor_restrict_unprivileged_userns=0 > /etc/sysctl.d/90-boxvm.conf
   # sysctl -p /etc/sysctl.d/90-boxvm.conf
   ```

4. Create the user, give it access to KVM, and let its sandboxes run while nobody is
   logged in:

   ```console
   # useradd -m -s /bin/bash boxvm
   # usermod -aG kvm boxvm
   # loginctl enable-linger boxvm
   ```

5. Add your SSH key and connect with `--prepared`, as [above](#2-run-the-script).

## Check the result

Log in as the user that runs the sandboxes:

```console
$ ssh boxvm@203.0.113.7
$ id -nG | grep -w kvm                      # member of the group
$ ls -l /dev/kvm /dev/vhost-vsock           # both belong to the group kvm
$ grep boxvm /etc/subuid /etc/subgid        # podman needs one line in each
$ bwrap --ro-bind / / --unshare-user true   # prints nothing if namespaces work
```

If `/dev/vhost-vsock` belongs to another group, add the rule
`KERNEL=="vhost-vsock", GROUP="kvm", MODE="0660"` to `/etc/udev/rules.d/90-boxvm.rules` and
restart the machine.

| Message | What to do |
|---|---|
| `opening /dev/kvm` or `/dev/vhost-vsock` fails | Check the group, then log out and in: it counts only for new logins |
| `XDG_RUNTIME_DIR is not set` | Turn on lingering, and log in with `ssh`, not with `su` |
| `setting up uid map` | Do step 3 |
| A setup failed halfway | `boxvm host setup NAME` tries again |

## Afterwards

- **Update boxvm:** `boxvm host setup NAME` copies your version there.
- **Firewall:** SSH is all it needs from outside.
- **Remove:** delete the user with `userdel -r boxvm`, and the two files `boxvm.conf` and `90-boxvm.conf`.
