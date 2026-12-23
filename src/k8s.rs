//! Kubernetes backend: one pod per sandbox, running this same program.
//!
//! The sandbox definition lives in a Secret, its disk on a PersistentVolumeClaim
//! (or an emptyDir if it is ephemeral). An init container made from the user's
//! image runs our static binary to export its own root filesystem, so the
//! kubelet does the image pull and no registry access is needed.

use crate::config::{private_dir, Sandbox};
use crate::setup;
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{chown, MetadataExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(clap::Args, Clone, Debug)]
pub struct ClusterArgs {
    /// Run sandboxes on Kubernetes instead of this machine
    #[arg(long, env = "BOXVM_K8S", value_parser = clap::builder::BoolishValueParser::new(), num_args = 0, default_missing_value = "true", default_value = "false")]
    k8s: bool,
    /// Kubernetes context
    #[arg(long, env = "BOXVM_CONTEXT")]
    context: Option<String>,
    /// Kubernetes namespace
    #[arg(short, long, env = "BOXVM_NAMESPACE", default_value = "boxvm")]
    namespace: String,
    /// Image of the pods that run the VMs, built from deploy/Containerfile
    #[arg(long, env = "BOXVM_RUNNER_IMAGE", default_value = concat!("ghcr.io/bigg01/boxvm:", env!("CARGO_PKG_VERSION")))]
    runner_image: String,
    /// Storage class for sandbox disks
    #[arg(long, env = "BOXVM_STORAGE_CLASS")]
    storage_class: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Cluster(ClusterArgs);

impl ClusterArgs {
    /// As a kubectl plugin, everything runs on the cluster.
    pub fn force(&mut self) {
        self.k8s = true;
    }

    pub fn cluster(self) -> Option<Cluster> {
        self.k8s.then_some(Cluster(self))
    }
}

const RUNNER: &str = "vm";
/// Phases of a pod whose sandbox has stopped by itself.
const FINISHED: [&str; 2] = ["Succeeded", "Failed"];
const UID: u32 = 1000;

fn pod_name(name: &str) -> String {
    format!("boxvm-{name}")
}

fn check_name(name: &str) -> Result<()> {
    crate::config::valid_name(name)?;
    ensure!(name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !name.ends_with('-'),
        "on Kubernetes, sandbox names may only contain lowercase letters, digits and '-'");
    Ok(())
}

impl Cluster {
    /// Global options that recreate this backend in a child process.
    pub fn cli_args(&self) -> Vec<String> {
        let a = &self.0;
        let mut v = vec!["--k8s".to_string(), format!("--namespace={}", a.namespace), format!("--runner-image={}", a.runner_image)];
        v.extend(a.context.iter().map(|c| format!("--context={c}")));
        v.extend(a.storage_class.iter().map(|c| format!("--storage-class={c}")));
        v
    }

    /// Options that name this cluster even if the current context changes, and
    /// a label for it that works as part of a host name.
    pub fn pinned(&self) -> Result<(Vec<String>, String)> {
        let mut a = self.0.clone();
        let context = match a.context.take() {
            Some(c) => c,
            None => setup::run(Command::new("kubectl").args(["config", "current-context"]))?.trim().to_string(),
        };
        a.context = Some(context.clone());
        let mut label: String = context.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).take(30).collect();
        label = label.trim_matches('-').to_string();
        if label != context || a.namespace != "boxvm" {
            // Two clusters must never share a label.
            let hash = format!("{context}/{}", a.namespace).bytes().fold(0x811c9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
            label = format!("{label}-{hash:08x}").trim_start_matches('-').to_string();
        }
        Ok((Cluster(a).cli_args(), label))
    }

    fn kubectl(&self) -> Command {
        let mut c = Command::new("kubectl");
        c.arg(format!("--namespace={}", self.0.namespace));
        c.args(self.0.context.iter().map(|x| format!("--context={x}")));
        c
    }

    fn get(&self, args: &[&str]) -> Result<String> {
        setup::run(self.kubectl().args(args))
    }

    fn apply(&self, objects: Vec<Value>) -> Result<()> {
        let list = json!({"apiVersion": "v1", "kind": "List", "items": objects});
        let mut c = self.kubectl().args(["apply", "-f", "-"]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn()
            .context("running kubectl (is it installed?)")?;
        c.stdin.take().unwrap().write_all(list.to_string().as_bytes())?;
        let o = c.wait_with_output()?;
        ensure!(o.status.success(), "kubectl apply failed: {}", String::from_utf8_lossy(&o.stderr).trim());
        Ok(())
    }

    fn labels(&self, name: &str) -> Value {
        json!({"app.kubernetes.io/name": "boxvm-sandbox", "app.kubernetes.io/managed-by": "boxvm", "boxvm.dev/sandbox": name})
    }

    fn secret(&self, sb: &Sandbox, ephemeral: bool) -> Result<Value> {
        Ok(json!({
            "apiVersion": "v1", "kind": "Secret",
            "metadata": {"name": pod_name(&sb.name), "labels": self.labels(&sb.name), "annotations": {"boxvm.dev/ephemeral": ephemeral.to_string()}},
            "stringData": {"sandbox.json": serde_json::to_string(sb)?},
        }))
    }

    fn load(&self, name: &str) -> Result<(Sandbox, bool)> {
        check_name(name)?;
        let t = self.get(&["get", "secret", "--ignore-not-found", "-o", "json", &pod_name(name)])?;
        ensure!(!t.trim().is_empty(), "no sandbox named {name:?} in namespace {}", self.0.namespace);
        from_secret(&serde_json::from_str(&t)?)
    }

    pub fn create(&self, sb: &Sandbox, ephemeral: bool) -> Result<()> {
        check_name(&sb.name)?;
        ensure!(sb.mounts.is_empty(), "host directories cannot be mounted on Kubernetes; use `boxvm --k8s cp` to copy files in");
        let found = self.get(&["get", "secret", "--ignore-not-found", "-o", "name", &pod_name(&sb.name)])?;
        ensure!(found.trim().is_empty(), "sandbox {} already exists", sb.name);
        let mut objects = vec![self.secret(sb, ephemeral)?];
        if !ephemeral {
            // Room for the root disk plus the unpacked image it is built from.
            objects.push(json!({
                "apiVersion": "v1", "kind": "PersistentVolumeClaim",
                "metadata": {"name": pod_name(&sb.name), "labels": self.labels(&sb.name)},
                "spec": {"accessModes": ["ReadWriteOnce"], "storageClassName": self.0.storage_class,
                    "resources": {"requests": {"storage": format!("{}Mi", sb.disk_mib + 4096)}}},
            }));
        }
        self.apply(objects)
    }

    fn pod(&self, sb: &Sandbox, ephemeral: bool) -> Value {
        let name = pod_name(&sb.name);
        let data = if ephemeral {
            json!({"name": "data", "emptyDir": {"sizeLimit": format!("{}Mi", sb.disk_mib + 4096)}})
        } else {
            json!({"name": "data", "persistentVolumeClaim": {"claimName": name}})
        };
        let mount = |n: &str, p: &str| json!({"name": n, "mountPath": p});
        // QEMU, the daemon and page tables need memory beyond the guest's own.
        let memory = format!("{}Mi", sb.memory_mib + 384);
        json!({
            "apiVersion": "v1", "kind": "Pod",
            "metadata": {"name": name, "labels": self.labels(&sb.name)},
            "spec": {
                "automountServiceAccountToken": false,
                "enableServiceLinks": false,
                // The daemon ends without an error when the sandbox is idle or shut down.
                "restartPolicy": "OnFailure",
                "terminationGracePeriodSeconds": 20,
                "initContainers": [
                    {"name": "tools", "image": self.0.runner_image, "command": ["cp", "/usr/local/bin/boxvm", "/boxvm-tools/boxvm"],
                     "volumeMounts": [mount("tools", "/boxvm-tools")]},
                    {"name": "rootfs", "image": sb.image, "command": ["/boxvm-tools/boxvm", "__export", "/boxvm-data"],
                     "securityContext": {"runAsUser": 0, "runAsNonRoot": false, "allowPrivilegeEscalation": false},
                     "volumeMounts": [mount("tools", "/boxvm-tools"), mount("data", "/boxvm-data")]},
                ],
                "containers": [{
                    "name": RUNNER, "image": self.0.runner_image, "command": ["boxvm", "__pod", sb.name],
                    // For /dev/kvm and /dev/vhost-vsock. Guest code never runs in this
                    // container, only in the VM; the daemon and QEMU run as uid 1000.
                    "securityContext": {"privileged": true},
                    "resources": {"requests": {"memory": memory, "cpu": "100m"}, "limits": {"memory": memory, "cpu": sb.cpus.to_string()}},
                    "readinessProbe": {"exec": {"command": ["test", "-S", format!("/run/user/boxvm/{}/ctl.sock", sb.name)]}, "periodSeconds": 1, "failureThreshold": 300},
                    "volumeMounts": [mount("data", "/data"), mount("config", "/config")],
                }],
                "volumes": [data, {"name": "tools", "emptyDir": {}}, {"name": "config", "secret": {"secretName": name, "defaultMode": 0o400}}],
            },
        })
    }

    pub fn start(&self, name: &str) -> Result<()> {
        let (sb, ephemeral) = self.load(name)?;
        let pod = format!("pod/{}", pod_name(name));
        let phase = self.get(&["get", &pod, "--ignore-not-found", "-o", "jsonpath={.status.phase}|{.metadata.deletionTimestamp}{.status.conditions[?(@.type=='Ready')].status}"])?;
        let (kind, phase) = phase.split_once('|').unwrap_or_default();
        if FINISHED.contains(&kind) && phase == "False" {
            self.get(&["delete", &pod, "--ignore-not-found", "--timeout=60s"])?;
        }
        if phase == "True" {
            return Ok(());
        }
        if !phase.is_empty() && phase != "False" {
            self.get(&["wait", "--for=delete", &pod, "--timeout=60s"])?;
        }
        self.apply(vec![self.pod(&sb, ephemeral)])?;
        // Poll rather than `kubectl wait`, to notice hopeless states early.
        let t = std::time::Instant::now();
        loop {
            let p: Value = serde_json::from_str(&self.get(&["get", &pod, "-o", "json"])?)?;
            let st = &p["status"];
            let ready = st["conditions"].as_array().into_iter().flatten().any(|c| c["type"] == "Ready" && c["status"] == "True");
            if ready {
                return Ok(());
            }
            for c in st["initContainerStatuses"].as_array().into_iter().flatten().chain(st["containerStatuses"].as_array().into_iter().flatten()) {
                let (who, w) = (c["name"].as_str().unwrap_or(""), &c["state"]["waiting"]);
                let reason = w["reason"].as_str().unwrap_or("");
                if ["ErrImagePull", "ImagePullBackOff", "InvalidImageName", "ErrImageNeverPull", "CreateContainerError", "CreateContainerConfigError"].contains(&reason) {
                    bail!("pod {} cannot start: {who}: {reason}: {}", pod_name(name), w["message"].as_str().unwrap_or(""));
                }
                if c["restartCount"].as_u64().unwrap_or(0) > 0 {
                    // Either run's log may already be gone or not be there yet.
                    let log = [&["--previous"][..], &[]].iter().find_map(|x| {
                        let l = self.get(&[&["logs", &pod, "-c", who, "--tail=20"], *x].concat()).ok()?;
                        (!l.trim().is_empty() && !l.starts_with("unable to retrieve")).then_some(l)
                    }).unwrap_or_else(|| "(no log available)".into());
                    bail!("container {who} of pod {} failed:\n{}", pod_name(name), log.trim());
                }
            }
            if t.elapsed().as_secs() > 300 {
                bail!("pod {} is not ready after 5 minutes; see `kubectl -n {} describe {pod}`", pod_name(name), self.0.namespace);
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }

    pub fn stop(&self, name: &str) -> Result<()> {
        let (_, ephemeral) = self.load(name)?;
        ensure!(!ephemeral, "sandbox {name} is ephemeral and would lose its disk; delete it instead");
        self.get(&["delete", "pod", &pod_name(name), "--ignore-not-found", "--timeout=60s"]).map(drop)
    }

    pub fn remove(&self, name: &str) -> Result<()> {
        check_name(name)?;
        self.get(&["delete", "pod,secret,pvc", "-l", &format!("boxvm.dev/sandbox={name}"), "--timeout=60s"]).map(drop)
    }

    pub fn is_running(&self, name: &str) -> Result<bool> {
        self.load(name)?;
        let phase = self.get(&["get", "pod", &pod_name(name), "--ignore-not-found", "-o", "jsonpath={.status.phase}"])?;
        Ok(!phase.is_empty() && !FINISHED.contains(&phase.as_str()))
    }

    pub fn list(&self) -> Result<Vec<(Sandbox, String)>> {
        let get = |kind: &str| -> Result<Vec<Value>> {
            let v: Value = serde_json::from_str(&self.get(&["get", kind, "-l", "app.kubernetes.io/name=boxvm-sandbox", "-o", "json"])?)?;
            Ok(v["items"].as_array().cloned().unwrap_or_default())
        };
        let mut status = HashMap::new();
        for p in get("pods")? {
            let ready = p["status"]["conditions"].as_array().into_iter().flatten().any(|c| c["type"] == "Ready" && c["status"] == "True");
            let s = if !p["metadata"]["deletionTimestamp"].is_null() { "stopping" } else if ready { "running" } else { "starting" };
            if FINISHED.contains(&p["status"]["phase"].as_str().unwrap_or("")) {
                continue;
            }
            status.insert(p["metadata"]["labels"]["boxvm.dev/sandbox"].as_str().unwrap_or("").to_string(), s);
        }
        Ok(get("secrets")?.iter().filter_map(|s| from_secret(s).ok())
            .map(|(sb, _)| { let st = status.get(&sb.name).unwrap_or(&"stopped").to_string(); (sb, st) }).collect())
    }

    /// Runs this program inside the sandbox's pod.
    fn inside(&self, name: &str, tty: bool, args: &[String]) -> Command {
        let mut c = self.kubectl();
        c.args(["exec", "-i"]).args(tty.then_some("-t")).args([&pod_name(name), "-c", RUNNER, "--"]);
        let id = UID.to_string();
        c.args(["setpriv", "--reuid", &id, "--regid", &id, "--clear-groups", "boxvm"]).args(args);
        c
    }

    /// Does not return on success: kubectl takes over the process.
    pub fn exec(&self, name: &str, tty: bool, args: &[String]) -> Result<i32> {
        Err(self.inside(name, tty, args).exec()).context("running kubectl")
    }

    pub fn exec_wait(&self, name: &str, tty: bool, args: &[String]) -> Result<i32> {
        Ok(self.inside(name, tty, args).status().context("running kubectl")?.code().unwrap_or(255))
    }

    pub fn output(&self, name: &str, args: &[String]) -> Result<String> {
        setup::run(self.inside(name, false, args).stdin(Stdio::null()))
    }

    /// Change the stored definition, and the running copy if there is one.
    pub fn edit(&self, name: &str, args: &[String], change: impl FnOnce(&mut Sandbox) -> Result<()>) -> Result<()> {
        let (mut sb, ephemeral) = self.load(name)?;
        change(&mut sb)?;
        if !args.is_empty() && self.is_running(name)? {
            let o = self.inside(name, false, args).stdin(Stdio::null()).output()?;
            ensure!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr).trim());
        }
        self.apply(vec![self.secret(&sb, ephemeral)?])
    }

    pub fn definition(&self, name: &str) -> Result<Sandbox> {
        Ok(self.load(name)?.0)
    }
}

fn from_secret(s: &Value) -> Result<(Sandbox, bool)> {
    let b64 = s["data"]["sandbox.json"].as_str().context("malformed sandbox secret")?;
    let sb = serde_json::from_slice(&unbase64(b64).context("malformed sandbox secret")?)?;
    Ok((sb, s["metadata"]["annotations"]["boxvm.dev/ephemeral"] == "true"))
}

fn unbase64(s: &str) -> Option<Vec<u8>> {
    let (mut out, mut acc, mut bits) = (vec![], 0u32, 0);
    for c in s.bytes().filter(|c| *c != b'=') {
        let v = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/".iter().position(|x| *x == c)?;
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

// ---- Inside the pod ----

/// Init container running in the user's image: archive our own root filesystem.
pub fn export(out: &Path) -> Result<()> {
    if out.join("disk.done").exists() {
        return Ok(());
    }
    let env: Vec<(String, String)> = std::env::vars().filter(|(k, _)| !k.starts_with("KUBERNETES_") && k != "HOSTNAME" && k != "HOME").collect();
    let cwd = std::env::current_dir().map(|d| d.display().to_string()).unwrap_or("/".into());
    let mut tar = tar::Builder::new(std::io::BufWriter::new(fs::File::create(out.join("rootfs.tar"))?));
    tar.follow_symlinks(false);
    // Kubernetes bind-mounts a few files over the image; stay on its own filesystem.
    let root = fs::metadata("/")?.dev();
    let mut links: HashMap<u64, PathBuf> = HashMap::new();
    let mut todo = vec![PathBuf::from("/")];
    while let Some(dir) = todo.pop() {
        for e in fs::read_dir(&dir)? {
            let p = e?.path();
            let m = p.symlink_metadata()?;
            let name = p.strip_prefix("/")?;
            let special = ["proc", "sys", "dev", "boxvm-tools", "boxvm-data"].iter().any(|s| name == Path::new(s));
            if m.dev() != root || special {
                continue;
            }
            if m.is_file() && m.nlink() > 1 {
                if let Some(first) = links.get(&m.ino()) {
                    let mut h = tar::Header::new_gnu();
                    h.set_metadata(&m);
                    h.set_entry_type(tar::EntryType::Link);
                    h.set_size(0);
                    tar.append_link(&mut h, name, first)?;
                    continue;
                }
                links.insert(m.ino(), name.to_path_buf());
            }
            if std::os::unix::fs::FileTypeExt::is_socket(&m.file_type()) {
                continue;
            }
            tar.append_path_with_name(&p, name).with_context(|| format!("archiving {}", p.display()))?;
            if m.is_dir() {
                todo.push(p);
            }
        }
    }
    tar.into_inner()?.flush()?;
    fs::write(out.join("rootfs.json"), serde_json::to_vec(&json!({"env": env, "cwd": cwd}))?)?;
    Ok(())
}

/// Main container: build the root disk on first start, then become the daemon.
pub fn pod_main(name: &str) -> Result<()> {
    crate::config::valid_name(name)?;
    let data = Path::new("/data");
    let mut sb: Sandbox = serde_json::from_slice(&fs::read("/config/sandbox.json")?)?;
    let dir = crate::config::sandbox_dir(name)?;
    let base = data.join("rootfs.ext4");
    if !data.join("disk.done").exists() {
        let tree = data.join("rootfs");
        let _ = fs::remove_dir_all(&tree);
        fs::create_dir(&tree)?;
        setup::run(Command::new("tar").args(["-x", "--numeric-owner", "-p", "-f", "/data/rootfs.tar", "-C"]).arg(&tree))?;
        fs::remove_file(data.join("rootfs.tar"))?;
        setup::make_ext4(&tree, &base)?;
        fs::remove_dir_all(&tree)?;
        private_dir(dir.clone())?;
        let _ = fs::remove_file(dir.join("disk.qcow2"));
        setup::create_disk(&base, &dir.join("disk.qcow2"), sb.disk_mib)?;
        fs::write(dir.join("base"), base.to_str().unwrap())?;
        fs::write(data.join("disk.done"), "")?;
    }
    // Defaults from the image, overridden by the definition.
    let image: Value = serde_json::from_slice(&fs::read(data.join("rootfs.json"))?)?;
    let mut env: Vec<(String, String)> = serde_json::from_value(image["env"].clone())?;
    env.append(&mut sb.env);
    sb.env = env;
    sb.workdir = sb.workdir.or(image["cwd"].as_str().map(Into::into));
    sb.save()?;

    let run = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR is not set")?);
    let _ = fs::remove_dir_all(run.join("boxvm"));
    fs::create_dir_all(&run)?;
    // These device nodes are private to this container, so the node is unaffected.
    for p in [Path::new("/dev/kvm"), Path::new("/dev/vhost-vsock"), data, &run, &base] {
        chown(p, Some(UID), Some(UID)).with_context(|| format!("preparing {} (does the node support KVM and have vhost_vsock loaded?)", p.display()))?;
    }
    setup::run(Command::new("chown").arg("-R").arg(format!("{UID}:{UID}")).arg(crate::config::data_dir()?.parent().unwrap()))?;
    let id = UID.to_string();
    let e = Command::new("setpriv").args(["--reuid", &id, "--regid", &id, "--clear-groups", "boxvm", "__daemon", name]).exec();
    Err(e).context("starting the daemon")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_decodes() {
        for (e, d) in [("", ""), ("Zg==", "f"), ("Zm8=", "fo"), ("Zm9vYmFy", "foobar"), ("8J+YgA==", "😀")] {
            assert_eq!(unbase64(e).unwrap(), d.as_bytes());
        }
        assert!(unbase64("!").is_none());
    }

    #[test]
    fn names() {
        assert!(check_name("a-1").is_ok());
        assert!(check_name("A").is_err() && check_name("a_b").is_err() && check_name("a-").is_err());
    }
}
