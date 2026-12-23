//! Prepares what the VMs boot from: a kernel, an initramfs and root disks.
//! All of it runs without root, using podman to fetch and unpack images.

use crate::config::{data_dir, private_dir, replace};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const KERNEL_IMAGE: &str = "docker.io/library/alpine:3.22";

/// Loaded before the root disk is mounted.
const BOOT_MODULES: &[&str] = &[
    "crc32c_generic", "crc32c_intel", "crc32c_cryptoapi", "libcrc32c", "virtio_blk", "ext4", "virtiofs", "vmw_vsock_virtio_transport", "virtio_rng",
    "virtio_balloon", "dummy", "nf_tables", "nft_chain_nat", "nft_redir", "nft_fib_ipv4",
];

/// Loaded in the background after boot, so that Docker and friends work in the
/// guest. The guest has no module files or modprobe of its own.
const LATE_MODULES: &[&str] = &[
    "overlay", "af_packet", "bridge", "br_netfilter", "veth", "tun", "nft_compat", "nft_masq", "nft_ct", "nft_nat", "nft_reject_inet",
    "nft_fib_inet", "nft_log", "nft_limit", "xt_MASQUERADE", "xt_addrtype", "xt_conntrack", "xt_nat", "xt_tcpudp",
    "xt_mark", "xt_comment", "xt_multiport", "xt_REDIRECT", "xt_set", "ip_set_hash_net", "ip_set_hash_ip", "iptable_nat", "iptable_filter",
    "ip6table_nat", "ip6table_filter", "vxlan", "loop",
];

pub fn run(cmd: &mut Command) -> Result<String> {
    let prog = cmd.get_program().to_string_lossy().into_owned();
    let out = cmd.stdin(Stdio::null()).output().with_context(|| format!("running {prog} (is it installed?)"))?;
    if !out.status.success() {
        bail!("{prog} failed ({}): {}", out.status, String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8(out.stdout)?)
}

fn newer_than_exe(p: &Path) -> bool {
    let t = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
    matches!((t(p), std::env::current_exe().ok().and_then(|e| t(&e))), (Some(a), Some(b)) if a >= b)
}

pub struct Boot {
    pub kernel: PathBuf,
    pub initrd: PathBuf,
}

/// Fetch the guest kernel if needed and build an initramfs around this binary.
pub fn boot_files(refresh: bool) -> Result<Boot> {
    // Container images ship these ready-made; see `prebuild`.
    if let Some(d) = std::env::var_os("BOXVM_KERNEL_DIR").map(PathBuf::from) {
        return Ok(Boot { kernel: d.join("vmlinuz"), initrd: d.join("initrd") });
    }
    let dir = private_dir(data_dir()?.join("kernel"))?;
    let (kernel, modules, initrd) = (dir.join("vmlinuz"), dir.join("modules"), dir.join("initrd"));
    let _lock = lock(&dir.join("lock"))?;
    if refresh || !kernel.exists() {
        eprintln!("boxvm: fetching guest kernel (Alpine linux-virt)...");
        let tmp = dir.join("tmp");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir(&tmp)?;
        run(Command::new("podman").args(["run", "--rm", "--security-opt", "label=disable", "-v"])
            .arg(format!("{}:/out", tmp.display())).arg(KERNEL_IMAGE).args(["sh", "-ec",
            "apk add --no-cache linux-virt >&2; cp /boot/vmlinuz-virt /out/vmlinuz; cp -r /lib/modules/* /out/modules; chmod -R u+rwX /out/*"]))?;
        let _ = fs::remove_dir_all(&modules);
        let _ = fs::remove_file(&initrd);
        fs::rename(tmp.join("modules"), &modules)?;
        nix::unistd::syncfs(fs::File::open(&modules)?)?; // many small files
        replace(&tmp.join("vmlinuz"), &kernel)?;
        fs::remove_dir_all(&tmp)?;
    }
    if !initrd.exists() || !newer_than_exe(&initrd) {
        let tmp = dir.join("initrd.tmp");
        build_initrd(&modules, &tmp)?;
        replace(&tmp, &initrd)?;
    }
    Ok(Boot { kernel, initrd })
}

/// Build the initramfs in a directory that already has `vmlinuz` and `modules`.
pub fn prebuild(dir: &Path) -> Result<()> {
    build_initrd(&dir.join("modules"), &dir.join("initrd"))
}

pub fn lock(p: &Path) -> Result<nix::fcntl::Flock<fs::File>> {
    let f = fs::OpenOptions::new().create(true).write(true).truncate(false).open(p)?;
    nix::fcntl::Flock::lock(f, nix::fcntl::FlockArg::LockExclusive).map_err(|(_, e)| e.into())
}

/// Dependency-ordered module files, skipping ones built into the kernel.
fn load_order(dir: &Path, wanted: &[&str], done: &mut HashSet<String>) -> Result<Vec<String>> {
    let name = |p: &str| p.rsplit('/').next().unwrap().split(".ko").next().unwrap().replace('-', "_");
    let text = fs::read_to_string(dir.join("modules.dep"))?;
    let deps: HashMap<String, (&str, Vec<&str>)> = text
        .lines()
        .filter_map(|l| l.split_once(':'))
        .map(|(f, d)| (name(f), (f, d.split_whitespace().collect())))
        .collect();
    let mut out = vec![];
    for w in wanted {
        let Some((file, d)) = deps.get(&name(w)) else { continue };
        // modules.dep lists dependencies in reverse load order.
        for f in d.iter().rev().chain([file]) {
            if done.insert(f.to_string()) {
                out.push(f.to_string());
            }
        }
    }
    Ok(out)
}

fn build_initrd(modules: &Path, out: &Path) -> Result<()> {
    let mut w = std::io::BufWriter::new(fs::File::create(out)?);
    let mut ino = 1;
    let mut add = |name: &str, mode: u32, data: &[u8]| -> std::io::Result<()> {
        // "newc" cpio
        write!(w, "070701{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}", ino, mode, 0, 0, 1, 0, data.len())?;
        write!(w, "{:08X}{:08X}{:08X}{:08X}{:08X}{:08X}", 0, 0, 0, 0, name.len() + 1, 0)?;
        ino += 1;
        let pad = |n: usize| vec![0u8; (4 - n % 4) % 4];
        w.write_all(name.as_bytes())?;
        w.write_all(&[0])?;
        w.write_all(&pad(110 + name.len() + 1))?;
        w.write_all(data)?;
        w.write_all(&pad(data.len()))
    };
    for d in ["dev", "proc", "sys", "root", "modules"] {
        add(d, 0o040755, &[])?;
    }
    add("init", 0o100755, &fs::read(std::env::current_exe()?)?)?;
    let mut done = HashSet::new();
    for (list, wanted) in [("boot", BOOT_MODULES), ("late", LATE_MODULES)] {
        let order = load_order(modules, wanted, &mut done)?;
        let mut names = String::new();
        for f in order {
            let raw = fs::read(modules.join(&f))?;
            let mut ko = vec![];
            if f.ends_with(".gz") {
                flate2::read::GzDecoder::new(&raw[..]).read_to_end(&mut ko)?;
            } else {
                ko = raw;
            }
            let base = f.rsplit('/').next().unwrap().trim_end_matches(".gz");
            names += &format!("{base}\n");
            add(&format!("modules/{base}"), 0o100644, &ko)?;
        }
        add(&format!("modules/{list}.list"), 0o100644, names.as_bytes())?;
    }
    add("TRAILER!!!", 0, &[])?;
    w.flush()?;
    Ok(())
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct ImageConfig {
    pub env: Vec<String>,
    pub working_dir: String,
    pub user: String,
}

pub struct Image {
    pub disk: PathBuf,
    pub config: ImageConfig,
}

/// Pull an image if necessary and convert it to an ext4 root disk, cached by image ID.
pub fn image(name: &str, pull: bool) -> Result<Image> {
    if name.starts_with('-') {
        bail!("invalid image name {name:?}");
    }
    let exists = Command::new("podman").args(["image", "exists", name]).stdin(Stdio::null()).status()
        .context("running podman (is it installed?)")?.success();
    if pull || !exists {
        eprintln!("boxvm: pulling {name}...");
        let st = Command::new("podman").args(["pull", "-q", name]).stdin(Stdio::null()).stdout(Stdio::null()).status()?;
        if !st.success() {
            bail!("could not pull image {name}");
        }
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Inspect {
        id: String,
        config: ImageConfig,
    }
    let json = run(Command::new("podman").args(["image", "inspect", name]))?;
    let info: Inspect = serde_json::from_str::<Vec<Inspect>>(&json)?.pop().context("podman returned no image")?;
    let dir = private_dir(data_dir()?.join("images"))?;
    let disk = dir.join(format!("{}.ext4", info.id));
    let _lock = lock(&dir.join("lock"))?;
    if !disk.exists() {
        eprintln!("boxvm: building root disk for {name}...");
        let tmp = dir.join(format!("{}.tmp", info.id));
        let _ = fs::remove_file(&tmp);
        // `podman unshare` keeps the image's file ownership without real root.
        run(Command::new("podman").args(["unshare", "sh", "-ec", r#"
            m=$(podman image mount "$1")
            trap 'podman image unmount "$1" >/dev/null' EXIT
            "$3" __mkfs "$m" "$2"
        "#, "sh", &info.id]).arg(&tmp).arg(std::env::current_exe()?))?;
        replace(&tmp, &disk)?;
    }
    Ok(Image { disk, config: info.config })
}

/// Turn a directory tree into an ext4 image with some slack. Needs to see the
/// tree with its real ownership, so run as (namespace) root.
pub fn make_ext4(tree: &Path, out: &Path) -> Result<()> {
    let du = run(Command::new("du").arg("-sm").arg(tree))?;
    let used: u64 = du.split_whitespace().next().and_then(|n| n.parse().ok()).context("unexpected output from du")?;
    fs::File::create(out)?.set_len((used * 13 / 10 + 256) << 20)?;
    run(Command::new("mkfs.ext4").args(["-q", "-F", "-m", "0", "-i", "8192", "-L", "boxvm-root", "-E", "root_owner=0:0", "-d"]).arg(tree).arg(out))?;
    Ok(())
}

/// Look a `user[:group]` up in an image's /etc/passwd.
pub fn uid_in(disk: &Path, user: &str) -> Option<u32> {
    let user = user.split(':').next()?;
    if let Ok(n) = user.parse() {
        return Some(n);
    }
    let passwd = run(Command::new("debugfs").args(["-R", "cat /etc/passwd"]).arg(disk)).ok()?;
    passwd.lines().map(|l| l.split(':').collect::<Vec<_>>()).find(|f| f.len() >= 7 && f[0] == user)?[2].parse().ok()
}

pub fn create_disk(base: &Path, out: &Path, mib: u64) -> Result<()> {
    let base_mib = fs::metadata(base)?.len().div_ceil(1 << 20);
    if mib < base_mib {
        bail!("the image needs a disk of at least {base_mib}M");
    }
    run(Command::new("qemu-img").args(["create", "-q", "-f", "qcow2", "-F", "raw", "-b"]).arg(base).arg(out).arg(format!("{mib}M")))?;
    Ok(fs::File::open(out)?.sync_all()?)
}
