//! Where sandboxes run, if not on this machine.

use crate::config::Sandbox;
use crate::host::Host;
use crate::k8s::Cluster;
use anyhow::Result;

#[derive(Clone, Debug)]
pub enum Place {
    K8s(Cluster),
    Host(Host),
}

impl Place {
    pub fn is_k8s(&self) -> bool {
        matches!(self, Place::K8s(_))
    }
    /// How a person would select this place, for messages.
    pub fn flag(&self) -> String {
        match self {
            Place::K8s(_) => " --k8s".into(),
            Place::Host(h) => format!(" --host={}", h.name),
        }
    }
    /// Global options that recreate this place in a child process.
    pub fn cli_args(&self) -> Vec<String> {
        match self {
            Place::K8s(k) => k.cli_args(),
            Place::Host(h) => vec![format!("--host={}", h.name)],
        }
    }
    /// The same, independent of the current context, and the suffix of its SSH names.
    pub fn pinned(&self) -> Result<(Vec<String>, String)> {
        match self {
            Place::K8s(k) => k.pinned().map(|(a, label)| (a, format!("{label}.k8s.boxvm"))),
            Place::Host(h) => Ok((self.cli_args(), format!("{}.host.boxvm", h.name))),
        }
    }
    pub fn create(&self, sb: &Sandbox, ephemeral: bool, pull: bool) -> Result<()> {
        match self {
            Place::K8s(k) => k.create(sb, ephemeral),
            Place::Host(h) => h.create(sb, pull),
        }
    }
    pub fn definition(&self, name: &str) -> Result<Sandbox> {
        match self {
            Place::K8s(k) => k.definition(name),
            Place::Host(h) => h.definition(name),
        }
    }
    pub fn is_running(&self, name: &str) -> Result<bool> {
        match self {
            Place::K8s(k) => k.is_running(name),
            Place::Host(h) => h.is_running(name),
        }
    }
    pub fn start(&self, name: &str) -> Result<()> {
        match self {
            Place::K8s(k) => k.start(name),
            Place::Host(h) => h.simple(&["start"], name),
        }
    }
    pub fn stop(&self, name: &str) -> Result<()> {
        match self {
            Place::K8s(k) => k.stop(name),
            Place::Host(h) => h.simple(&["stop"], name),
        }
    }
    pub fn remove(&self, name: &str) -> Result<()> {
        match self {
            Place::K8s(k) => k.remove(name),
            Place::Host(h) => h.simple(&["rm", "--force"], name),
        }
    }
    pub fn list(&self) -> Result<Vec<(Sandbox, String)>> {
        match self {
            Place::K8s(k) => k.list(),
            Place::Host(h) => h.list(),
        }
    }
    /// Run boxvm next to the sandbox. Does not return on success.
    pub fn exec(&self, name: &str, tty: bool, args: &[String]) -> Result<i32> {
        match self {
            Place::K8s(k) => k.exec(name, tty, args),
            Place::Host(h) => h.exec(tty, args),
        }
    }
    pub fn exec_wait(&self, name: &str, tty: bool, args: &[String]) -> Result<i32> {
        match self {
            Place::K8s(k) => k.exec_wait(name, tty, args),
            Place::Host(h) => h.exec_wait(tty, args),
        }
    }
    /// What boxvm prints there.
    pub fn output(&self, name: &str, args: &[String]) -> Result<String> {
        match self {
            Place::K8s(k) => k.output(name, args),
            Place::Host(h) => h.output(&args.iter().map(String::as_str).collect::<Vec<_>>(), b""),
        }
    }
    pub fn edit(&self, name: &str, args: &[String], change: impl FnOnce(&mut Sandbox) -> Result<()>) -> Result<()> {
        match self {
            Place::K8s(k) => k.edit(name, args, change),
            Place::Host(h) => h.edit(args),
        }
    }
}
