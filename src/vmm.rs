//! Command lines for the two helpers of a VM: QEMU and virtiofsd. Both run in
//! bubblewrap with no network and only the files they need, so that a VM
//! escape does not land in the user's session.

use crate::config::{Mount, Sandbox};
use crate::setup::Boot;
use anyhow::{bail, Context, Result};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Bwrap(Command);

impl Bwrap {
    fn new() -> Bwrap {
        let mut b = Bwrap(Command::new("bwrap"));
        b.args(["--unshare-all", "--die-with-parent", "--new-session", "--clearenv", "--setenv", "PATH", "/usr/bin:/usr/sbin"]);
        b.args(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]);
        b.args(["--ro-bind", "/usr", "/usr", "--ro-bind-try", "/etc/ld.so.cache", "/etc/ld.so.cache"]);
        b.args(["--ro-bind-try", "/etc/alternatives", "/etc/alternatives", "--ro-bind-try", "/nix/store", "/nix/store"]);
        for d in ["/bin", "/sbin", "/lib", "/lib64"] {
            match std::fs::read_link(d) {
                Ok(t) => b.args([OsStr::new("--symlink"), t.as_os_str(), OsStr::new(d)]),
                Err(_) => b.args(["--ro-bind-try", d, d]),
            };
        }
        b
    }
    fn args<S: AsRef<OsStr>>(&mut self, a: impl IntoIterator<Item = S>) -> &mut Self {
        self.0.args(a);
        self
    }
    fn bind(&mut self, how: &str, src: &Path, dst: &Path) -> &mut Self {
        self.0.arg(how).arg(src).arg(dst);
        self
    }
}

fn virtiofsd_path() -> Result<PathBuf> {
    ["/usr/libexec/virtiofsd", "/usr/lib/virtiofsd", "/usr/lib/qemu/virtiofsd", "/usr/bin/virtiofsd"]
        .iter().map(PathBuf::from).find(|p| p.exists()).context("virtiofsd not found; install the virtiofsd package")
}

/// `sockets` is the only runtime directory the helpers can see; the control
/// socket is deliberately not in it.
pub fn virtiofsd(m: &Mount, sock: &str, sockets: &Path, empty: &Path, uid: u32) -> Result<Command> {
    let mut b = Bwrap::new();
    let share = Path::new("/share");
    b.bind(if m.read_only { "--ro-bind" } else { "--bind" }, &m.source, share);

    // A mount point cannot be renamed, but its parents can: the guest could move
    // `.git` away and create a new one without the protected `hooks`. Pinning
    // every parent directory as a mount of its own prevents that.
    let mut parents = BTreeSet::new();
    for p in m.hide.iter().chain(&m.protect) {
        parents.extend(p.ancestors().skip(1).filter(|a| !a.as_os_str().is_empty()));
    }
    if !m.read_only {
        for p in parents {
            b.bind("--bind", &m.source.join(p), &share.join(p));
        }
    }
    for p in &m.protect {
        b.bind("--ro-bind", &m.source.join(p), &share.join(p));
    }
    // Last, so that hiding wins over protecting a parent.
    for p in &m.hide {
        let (src, dst) = (m.source.join(p), share.join(p));
        let meta = src.symlink_metadata().with_context(|| format!("hidden path {}", src.display()))?;
        if meta.is_dir() {
            b.args(["--perms", "0755", "--tmpfs"]).args([&dst]).args(["--remount-ro"]).args([&dst]);
        } else {
            b.bind("--ro-bind", empty, &dst);
        }
    }
    b.bind("--bind", sockets, Path::new("/run/vm"));
    b.args([virtiofsd_path()?]);
    b.args(["--sandbox", "none", "--shared-dir", "/share", "--cache", "auto", "--log-level", "warn"]);
    b.args(["--socket-path", &format!("/run/vm/{sock}")]);
    // Every guest user acts as the user who started the sandbox.
    let me = nix::unistd::getuid();
    let my_group = nix::unistd::getgid();
    b.args([format!("--translate-uid=squash-guest:0:{me}:{}", u32::MAX), format!("--translate-uid=squash-host:0:{uid}:{}", u32::MAX)]);
    b.args([format!("--translate-gid=squash-guest:0:{my_group}:{}", u32::MAX), format!("--translate-gid=squash-host:0:{uid}:{}", u32::MAX)]);
    let (_, max_files) = nix::sys::resource::getrlimit(nix::sys::resource::Resource::RLIMIT_NOFILE)?;
    b.args([format!("--rlimit-nofile={}", max_files.min(1_000_000))]);
    if m.read_only {
        b.args(["--readonly"]);
    }
    Ok(b.0)
}

/// Give the disk the size in the definition if that has grown; the guest expands
/// its file system when it boots. Reads the size itself, and runs `qemu-img` in a
/// jail, because the guest had a hand in this file.
pub fn grow_disk(base: &Path, disk: &Path, mib: u64) -> Result<()> {
    let mut head = [0; 32];
    std::io::Read::read_exact(&mut std::fs::File::open(disk)?, &mut head).context("reading the disk")?;
    if !head.starts_with(b"QFI\xfb") {
        bail!("{} is not a qcow2 disk", disk.display());
    }
    if u64::from_be_bytes(head[24..].try_into().unwrap()) >= mib << 20 {
        return Ok(());
    }
    let mut b = Bwrap::new();
    b.bind("--ro-bind", base, base).bind("--bind", disk, disk);
    b.args(["qemu-img", "resize", "-q", "-f", "qcow2"]).args([disk]).args([format!("{mib}M")]);
    crate::setup::run(&mut b.0).context("growing the disk")?;
    Ok(())
}

pub struct VmFiles<'a> {
    pub boot: &'a Boot,
    pub base: &'a Path,
    pub disk: &'a Path,
    pub sockets: &'a Path,
    pub cid: u32,
    pub port: u32,
}

pub fn qemu(sb: &Sandbox, f: &VmFiles) -> Result<Command> {
    for s in [f.base, f.disk] {
        if s.to_string_lossy().contains(',') {
            bail!("state directory path must not contain commas: {}", s.display());
        }
    }
    let mut b = Bwrap::new();
    b.args(["--dev-bind", "/dev/kvm", "/dev/kvm", "--dev-bind", "/dev/vhost-vsock", "/dev/vhost-vsock"]);
    b.bind("--ro-bind", &f.boot.kernel, Path::new("/boot/vmlinuz")).bind("--ro-bind", &f.boot.initrd, Path::new("/boot/initrd"));
    b.bind("--ro-bind", f.base, f.base).bind("--bind", f.disk, f.disk);
    b.bind("--bind", f.sockets, Path::new("/run/vm"));
    b.args(["qemu-system-x86_64", "-nodefaults", "-no-user-config", "-display", "none", "-no-reboot"]);
    b.args(["-sandbox", "on,obsolete=deny,elevateprivileges=deny,spawn=deny,resourcecontrol=deny"]);
    b.args(["-machine", "microvm,accel=kvm,acpi=on,rtc=on,isa-serial=on,memory-backend=mem"]);
    // Not SeaBIOS: with exactly 2 GiB of memory it puts the ACPI tables where
    // QEMU has loaded the initramfs, and the guest hangs.
    b.args(["-bios", "qboot.rom"]);
    // No nested virtualization: it is a large attack surface.
    b.args(["-cpu", "host,vmx=off,svm=off", "-smp", &sb.cpus.to_string(), "-m", &format!("{}M", sb.memory_mib)]);
    b.args(["-object", &format!("memory-backend-memfd,id=mem,size={}M,share=on", sb.memory_mib)]);
    b.args(["-kernel", "/boot/vmlinuz", "-initrd", "/boot/initrd", "-append"]);
    b.args([format!("console=ttyS0 quiet loglevel=4 panic=-1 reboot=t tsc=reliable boxvm.port={}", f.port)]);
    b.args(["-serial", "stdio"]);
    b.args(["-drive", &format!("if=none,id=root,format=qcow2,discard=unmap,detect-zeroes=unmap,file={}", f.disk.display())]);
    b.args(["-device", "virtio-blk-device,drive=root", "-device", "virtio-rng-device"]);
    // Hands memory the guest has freed back to the host.
    b.args(["-device", "virtio-balloon-device,free-page-reporting=on"]);
    b.args(["-device", &format!("vhost-vsock-device,guest-cid={}", f.cid)]);
    for i in 0..sb.mounts.len() {
        b.args(["-chardev", &format!("socket,id=fs{i},path=/run/vm/fs{i}.sock")]);
        b.args(["-device", &format!("vhost-user-fs-device,chardev=fs{i},tag=fs{i}")]);
    }
    Ok(b.0)
}
