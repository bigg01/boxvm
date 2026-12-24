//! Copies of whole sandboxes, changes to their settings, and jobs.
//!
//! A disk is only ever copied as a file. The guest decides what is in it, so no
//! tool on the host opens one outside of a jail; see `vmm::grow_disk`.

use crate::config::{self, private_dir, runtime_dir, sandbox_dir, Sandbox};
use crate::place::Place;
use crate::proto::{Ctl, Job, JobState};
use crate::{client, daemon, parse_env, setup, Backend, Change, JobsCmd, SnapshotCmd};
use anyhow::{bail, ensure, Context, Result};
use serde_json::json;
use std::fs;
use std::io::{Read, Seek, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// On a remote machine, the same command does it there.
fn elsewhere(be: &Backend, what: &str, args: &[&str]) -> Result<Option<i32>> {
    match &be.0 {
        None => Ok(None),
        Some(Place::K8s(_)) => bail!("{what} is not available on Kubernetes"),
        Some(Place::Host(h)) => h.exec_wait(false, &args.iter().map(|a| a.to_string()).collect::<Vec<_>>()).map(Some),
    }
}

/// Keeps a stopped sandbox from starting: this is the lock its daemon holds.
fn hold(name: &str) -> Result<nix::fcntl::Flock<fs::File>> {
    let path = runtime_dir(name)?.join("lock");
    for _ in 0..20 {
        let f = fs::OpenOptions::new().create(true).write(true).truncate(false).open(&path)?;
        if let Ok(l) = nix::fcntl::Flock::lock(f, nix::fcntl::FlockArg::LockExclusiveNonblock) {
            return Ok(l);
        }
        // `is_running` holds it for an instant.
        std::thread::sleep(Duration::from_millis(10));
    }
    bail!("sandbox {name} is running; stop it first")
}

/// Do something with the disk of a sandbox while it does not run.
fn at_rest(be: &Backend, name: &str, restart: bool, f: impl FnOnce() -> Result<()>) -> Result<()> {
    let running = be.is_running(name)?;
    if running {
        ensure!(restart, "sandbox {name} is running; stop it first, or use --restart, which ends its programs");
        be.stop(name)?;
    }
    let done = hold(name).and_then(|_lock| f());
    if running {
        let up = be.start(name);
        done?;
        return up;
    }
    done
}

/// Shares the blocks where the file system can do that.
fn copy_disk(from: &Path, to: &Path) -> Result<()> {
    let mut tmp = to.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let r = setup::run(Command::new("cp").args(["--reflink=auto", "--"]).arg(from).arg(&tmp)).and_then(|_| config::replace(&tmp, to));
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r
}

fn snapshot_file(name: &str, tag: &str) -> Result<PathBuf> {
    config::valid_name(tag).with_context(|| format!("{tag:?} cannot be the name of a snapshot"))?;
    Ok(sandbox_dir(name)?.join("snapshots").join(format!("{tag}.qcow2")))
}

fn existing_snapshot(name: &str, tag: &str) -> Result<PathBuf> {
    let p = snapshot_file(name, tag)?;
    ensure!(p.exists(), "sandbox {name} has no snapshot {tag:?}");
    Ok(p)
}

pub fn snapshot(be: &Backend, name: &str, cmd: SnapshotCmd) -> Result<i32> {
    let mut args = vec!["snapshot", name];
    match &cmd {
        SnapshotCmd::Ls { json } => {
            args.push("ls");
            args.extend(json.then_some("--json"));
        }
        SnapshotCmd::Create { tag, restart } | SnapshotCmd::Restore { tag, restart } => {
            args.push(if matches!(cmd, SnapshotCmd::Create { .. }) { "create" } else { "restore" });
            args.extend(restart.then_some("--restart"));
            args.extend(["--", tag]);
        }
        SnapshotCmd::Rm { tag } => args.extend(["rm", "--", tag]),
    }
    if let Some(code) = elsewhere(be, "a snapshot", &args)? {
        return Ok(code);
    }
    Sandbox::load(name)?;
    let disk = sandbox_dir(name)?.join("disk.qcow2");
    match cmd {
        SnapshotCmd::Ls { json } => {
            let mut all: Vec<(String, fs::Metadata)> = fs::read_dir(sandbox_dir(name)?.join("snapshots")).into_iter().flatten().flatten()
                .filter_map(|e| Some((e.file_name().to_str()?.strip_suffix(".qcow2")?.to_string(), e.metadata().ok()?))).collect();
            all.sort_by_key(|(n, m)| (m.mtime(), n.clone()));
            if json {
                let v: Vec<_> = all.iter().map(|(n, m)| json!({"name": n, "created": daemon::time_text(m.mtime()), "disk_bytes": m.blocks() * 512})).collect();
                println!("{}", serde_json::to_string(&v)?);
                return Ok(0);
            }
            println!("{:<20} {:<20} {:>7}", "SNAPSHOT", "CREATED", "DISK");
            for (n, m) in all {
                println!("{n:<20} {:<20} {:>7}", daemon::time_text(m.mtime()), crate::bytes(m.blocks() * 512));
            }
        }
        SnapshotCmd::Create { tag, restart } => {
            let to = snapshot_file(name, &tag)?;
            at_rest(be, name, restart, || {
                ensure!(!to.exists(), "sandbox {name} already has a snapshot {tag:?}");
                private_dir(to.parent().context("no parent")?.into())?;
                copy_disk(&disk, &to)
            })?;
        }
        // Only the disk. Its old settings could bring back rules that were removed since.
        SnapshotCmd::Restore { tag, restart } => {
            let from = existing_snapshot(name, &tag)?;
            at_rest(be, name, restart, || copy_disk(&from, &disk))?;
        }
        SnapshotCmd::Rm { tag } => fs::remove_file(existing_snapshot(name, &tag)?)?,
    }
    Ok(0)
}

pub fn fork(be: &Backend, source: &str, name: &str, tag: Option<String>, restart: bool) -> Result<i32> {
    config::valid_name(name)?;
    let from = tag.as_ref().map(|t| format!("--snapshot={t}"));
    let mut args = vec!["fork"];
    args.extend(from.as_deref());
    args.extend(restart.then_some("--restart"));
    args.extend(["--", source, name]);
    if let Some(code) = elsewhere(be, "a copy with its disk", &args)? {
        return Ok(code);
    }
    let mut sb = Sandbox::load(source)?;
    let (old, new) = (sandbox_dir(source)?, sandbox_dir(name)?);
    ensure!(!new.exists(), "sandbox {name} already exists");
    if !sb.ports.is_empty() {
        eprintln!("boxvm: {name} publishes no ports, because {source} uses them; add others with: boxvm set {name} -p PORT");
        sb.ports.clear();
    }
    sb.name = name.into();
    // Not a valid name, so nothing takes it for a sandbox until it is complete.
    let tmp = new.with_file_name(format!(".fork-{name}"));
    let _ = fs::remove_dir_all(&tmp);
    private_dir(tmp.clone())?;
    let fill = || -> Result<()> {
        fs::copy(old.join("base"), tmp.join("base"))?; // first, for `prune`
        copy_disk(&match &tag { Some(t) => existing_snapshot(source, t)?, None => old.join("disk.qcow2") }, &tmp.join("disk.qcow2"))?;
        let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(tmp.join("sandbox.json"))?;
        serde_json::to_writer_pretty(&mut f, &sb)?;
        f.sync_all()?;
        config::sync_dir(&tmp)?;
        ensure!(!new.exists(), "sandbox {name} already exists");
        fs::rename(&tmp, &new)?;
        config::sync_dir(new.parent().context("no parent")?)
    };
    // A snapshot does not change, so its sandbox may go on.
    let r = if tag.is_some() { fill() } else { at_rest(be, source, restart, fill) };
    if r.is_err() {
        let _ = fs::remove_dir_all(&tmp);
    }
    r?;
    println!("{name}");
    Ok(0)
}

pub fn rename(be: &Backend, old: &str, name: &str) -> Result<i32> {
    config::valid_name(name)?;
    if let Some(code) = elsewhere(be, "a new name", &["rename", "--", old, name])? {
        return Ok(code);
    }
    let mut sb = Sandbox::load(old)?;
    let _lock = hold(old)?;
    let (from, to) = (sandbox_dir(old)?, sandbox_dir(name)?);
    ensure!(!to.exists(), "sandbox {name} already exists");
    fs::rename(from, &to)?;
    config::sync_dir(to.parent().context("no parent")?)?;
    sb.name = name.into();
    sb.save()?;
    let _ = fs::remove_dir_all(runtime_dir(old)?);
    let _ = fs::remove_file(config::data_dir()?.join(format!("ssh/0-{old}.boxvm.conf")));
    Ok(0)
}

pub fn set(be: &Backend, name: &str, c: Change) -> Result<()> {
    ensure!(!c.is_empty(), "nothing to change; see: boxvm set --help");
    let cwd = std::env::current_dir()?;
    let ports = c.ports.iter().map(|p| config::parse_port(p)).collect::<Result<Vec<_>>>()?;
    let env = parse_env(&c.env)?;
    if be.0.is_some() && !(c.mounts.is_empty() && c.unmount.is_empty()) {
        bail!("directories of this machine cannot be shared with a sandbox elsewhere; copy files with `boxvm cp`");
    }
    let mut mounts = c.mounts.iter().map(|m| config::parse_mount(m, &cwd)).collect::<Result<Vec<_>>>()?;
    let paths = |l: &[String]| l.iter().map(|p| config::resolve(p, &cwd)).collect::<Result<Vec<_>>>();
    // Only of the directories added here, so that nothing that is hidden now is shown.
    config::attach_paths(&mut mounts, &paths(&c.hide)?, &paths(&c.protect)?)?;
    if !mounts.is_empty() {
        crate::guard_mounts(&mut mounts)?;
    }

    let mut args = vec!["set".to_string()];
    args.extend(c.ports.iter().map(|p| format!("--publish={p}")));
    args.extend(c.unpublish.iter().map(|p| format!("--unpublish={p}")));
    args.extend(env.iter().map(|(k, v)| format!("--env={k}={v}")));
    args.extend(c.unset_env.iter().map(|k| format!("--unset-env={k}")));
    args.extend(["--".into(), name.into()]);
    let later = !(ports.is_empty() && mounts.is_empty() && c.unpublish.is_empty() && c.unmount.is_empty());
    be.edit(name, &args, |sb| {
        for p in &c.unpublish {
            ensure!(sb.ports.iter().any(|x| x.host == *p), "sandbox {name} does not publish port {p}");
            sb.ports.retain(|x| x.host != *p);
        }
        for p in ports {
            sb.ports.retain(|x| (x.bind, x.host) != (p.bind, p.host));
            sb.ports.push(p);
        }
        for t in &c.unmount {
            ensure!(sb.mounts.iter().any(|m| m.target == *t), "sandbox {name} has no shared directory at {t:?}");
            sb.mounts.retain(|m| m.target != *t);
        }
        for m in mounts {
            sb.mounts.retain(|x| x.target != m.target);
            sb.mounts.push(m);
        }
        sb.mounts.sort_by_key(|m| Path::new(&m.target).components().count());
        ensure!(sb.mounts.len() <= 16, "at most 16 mounts are supported");
        change_env(sb, env, &c.unset_env)
    })?;
    if later && be.is_running(name)? {
        if c.restart {
            be.stop(name)?;
            be.start(name)?;
        } else {
            eprintln!("boxvm: {name} is running; ports and shared directories change when it starts again");
        }
    }
    Ok(())
}

/// `env` has the image's variables first, then your own, of which `own_env` has the names.
fn change_env(sb: &mut Sandbox, add: Vec<(String, String)>, remove: &[String]) -> Result<()> {
    let mut own = sb.own_env.clone().unwrap_or_default();
    let mut drop = |sb: &mut Sandbox, k: &String| {
        if own.contains(k) {
            own.retain(|x| x != k);
            if let Some(i) = sb.env.iter().rposition(|(x, _)| x == k) {
                sb.env.remove(i);
            }
            return true;
        }
        false
    };
    for k in remove {
        ensure!(drop(sb, k), "variable {k:?} was not set with -e");
    }
    for (k, _) in &add {
        drop(sb, k);
    }
    own.extend(add.iter().map(|(k, _)| k.clone()));
    sb.env.extend(add);
    // Without it, an older boxvm made this sandbox, and `export` says so.
    if sb.own_env.is_some() {
        sb.own_env = Some(own);
    }
    Ok(())
}

// ---- Jobs ----

fn job_file(name: &str, id: u64, kind: &str) -> Result<PathBuf> {
    Ok(sandbox_dir(name)?.join("jobs").join(format!("{id}.{kind}")))
}

/// Oldest first. Nothing runs in a sandbox that does not run.
pub fn load_jobs(name: &str) -> Result<Vec<Job>> {
    let mut v: Vec<Job> = fs::read_dir(sandbox_dir(name)?.join("jobs")).into_iter().flatten().flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_slice(&fs::read(e.path()).ok()?).ok()).collect();
    v.sort_by_key(|j| j.id);
    if !daemon::is_running(&runtime_dir(name)?) {
        v.iter_mut().filter(|j| j.state == JobState::Running).for_each(|j| j.state = JobState::Stopped);
    }
    Ok(v)
}

fn load_job(name: &str, id: u64) -> Result<Job> {
    load_jobs(name)?.into_iter().find(|j| j.id == id).with_context(|| format!("sandbox {name} has no job {id}"))
}

pub fn jobs(be: &Backend, name: &str, cmd: JobsCmd) -> Result<i32> {
    if let Some(p) = &be.0 {
        be.load(name)?;
        let mut a = vec!["jobs".to_string(), name.into()];
        match cmd {
            JobsCmd::Ls { json } => {
                a.push("ls".into());
                a.extend(json.then(|| "--json".into()));
            }
            JobsCmd::Logs { id, follow } => {
                a.extend(["logs".into(), id.to_string()]);
                a.extend(follow.then(|| "--follow".into()));
            }
            JobsCmd::Stop { id } => a.extend(["stop".into(), id.to_string()]),
        }
        return p.exec_wait(name, false, &a);
    }
    Sandbox::load(name)?;
    match cmd {
        JobsCmd::Ls { json } => {
            let all = load_jobs(name)?;
            if json {
                println!("{}", serde_json::to_string(&all)?);
                return Ok(0);
            }
            println!("{:>4} {:<12} {:<20} COMMAND", "JOB", "STATUS", "STARTED");
            for j in all {
                let st = match (j.state, j.code) {
                    (JobState::Running, _) => "running".into(),
                    (JobState::Exited, Some(c)) => format!("exited {c}"),
                    (JobState::Failed, _) => "failed".into(),
                    _ => "stopped".into(),
                };
                println!("{:>4} {st:<12} {:<20} {}", j.id, j.started, j.command.join(" ").escape_debug());
            }
        }
        JobsCmd::Logs { id, follow } => {
            let j = load_job(name, id)?;
            show_job(name, id, follow)?;
            if let Some(e) = j.error {
                bail!("{e}");
            }
        }
        JobsCmd::Stop { id } => {
            if load_job(name, id)?.state == JobState::Running {
                client::ask::<()>(name, &Ctl::StopJob { id })?;
            }
        }
    }
    Ok(0)
}

fn show_job(name: &str, id: u64, follow: bool) -> Result<()> {
    let path = job_file(name, id, "log")?;
    let mut out = std::io::stdout();
    if let Ok(mut old) = fs::File::open(path.with_extension("log.old")) {
        std::io::copy(&mut old, &mut out)?;
    }
    let mut pos = 0;
    loop {
        // Asked first, so that what it wrote at the end is not missed.
        let running = follow && load_job(name, id)?.state == JobState::Running;
        if let Ok(mut f) = fs::File::open(&path) {
            if f.metadata()?.len() < pos {
                pos = 0; // rotated
            }
            f.seek(std::io::SeekFrom::Start(pos))?;
            let mut b = vec![];
            pos += f.read_to_end(&mut b)? as u64;
            out.write_all(&b)?;
            out.flush()?;
        }
        if !running {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variables() {
        let mut sb: Sandbox = serde_json::from_value(json!({
            "name": "a", "image": "i", "cpus": 1, "memory_mib": 128, "disk_mib": 1024, "user": null, "workdir": null,
            "env": [["PATH", "/bin"], ["A", "image"], ["A", "mine"], ["B", "b"]], "own_env": ["A", "B"],
            "mounts": [], "ports": [], "network": {"default": "deny", "allow": [], "deny": []},
        })).unwrap();
        change_env(&mut sb, vec![("B".into(), "2".into()), ("C".into(), "c".into())], &["A".into()]).unwrap();
        let env: Vec<String> = sb.env.iter().map(|(k, v)| format!("{k}={v}")).collect();
        assert_eq!(env, ["PATH=/bin", "A=image", "B=2", "C=c"]);
        assert_eq!(sb.own_env.as_deref().unwrap(), ["B", "C"]);
        assert!(change_env(&mut sb, vec![], &["PATH".into()]).is_err(), "it belongs to the image");
    }

    #[test]
    fn snapshot_names_stay_in_their_directory() {
        for bad in ["../x", "", "a/b", ".tmp"] {
            assert!(snapshot_file("a", bad).is_err(), "{bad}");
        }
    }
}
