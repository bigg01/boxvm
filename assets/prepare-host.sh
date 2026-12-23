#!/bin/sh
# Prepares a Linux machine to run boxvm sandboxes. `boxvm host add` runs this for
# you. To do it yourself, run as root:
#
#   sh prepare-host.sh [USER]
#
# USER will run the sandboxes, without root rights. It is created if it does not
# exist [default: boxvm]. Running this again does no harm.
set -e
user=${1:-boxvm}
fail() { echo "boxvm: $*" >&2; exit 1; }
[ "$(id -u)" = 0 ] || fail "run this as root"
[ "$(uname -m)" = x86_64 ] || fail "this machine is not x86-64"
# Installing QEMU from Debian here would remove Proxmox itself.
if command -v pveversion >/dev/null; then fail "this is a Proxmox host; create a VM on it instead: boxvm host create NAME --provider proxmox"; fi
if command -v cloud-init >/dev/null; then cloud-init status --wait >/dev/null 2>&1 || true; fi
modprobe kvm_intel 2>/dev/null || modprobe kvm_amd 2>/dev/null || true
[ -e /dev/kvm ] || fail "this machine has no /dev/kvm: it offers no hardware virtualization, or it is switched off in the firmware"
if command -v apt-get >/dev/null; then
  export DEBIAN_FRONTEND=noninteractive NEEDRESTART_SUSPEND=1
  apt() { o=$(apt-get -qqy -o DPkg::Lock::Timeout=300 -o Dpkg::Use-Pty=0 "$@" 2>&1) || fail "apt-get $1 failed: $(echo "$o" | tail -n 5)"; }
  apt update
  apt --no-remove --no-install-recommends install qemu-system-x86 qemu-utils virtiofsd bubblewrap podman uidmap e2fsprogs tar passt slirp4netns dbus-user-session ca-certificates
  modprobe vhost_vsock 2>/dev/null || { apt --no-remove install "linux-modules-extra-$(uname -r)"; modprobe vhost_vsock; }
elif command -v dnf >/dev/null; then
  dnf install -qy qemu-system-x86-core qemu-img virtiofsd bubblewrap podman e2fsprogs tar >/dev/null
  modprobe vhost_vsock
else
  fail "only systems with apt or dnf are supported"
fi
{ lsmod | grep -o '^kvm_[a-z]*' | head -1; echo vhost_vsock; } > /etc/modules-load.d/boxvm.conf
if [ -e /proc/sys/kernel/apparmor_restrict_unprivileged_userns ]; then
  # Ubuntu blocks this for ordinary programs, and bubblewrap needs it.
  echo kernel.apparmor_restrict_unprivileged_userns=0 > /etc/sysctl.d/90-boxvm.conf
  sysctl -q -p /etc/sysctl.d/90-boxvm.conf
fi
getent group kvm >/dev/null || groupadd -r kvm
if ! id "$user" >/dev/null 2>&1; then
  useradd -m -s /bin/bash "$user"
  install -d -m 700 -o "$user" -g "$user" "/home/$user/.ssh"
  # Whoever may log in as root may also log in as this user.
  # cloud-init may have put a restriction in front of root's key.
  { [ ! -e /root/.ssh/authorized_keys ] || sed 's/^.*\(ssh-[a-z0-9]* \|ecdsa-\)/\1/' /root/.ssh/authorized_keys; } > "/home/$user/.ssh/authorized_keys"
  chown "$user:$user" "/home/$user/.ssh/authorized_keys"; chmod 600 "/home/$user/.ssh/authorized_keys"
fi
usermod -aG kvm "$user"
loginctl enable-linger "$user"
udevadm control --reload; udevadm trigger /dev/kvm /dev/vhost-vsock 2>/dev/null || true
