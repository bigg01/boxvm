# Security model

boxvm is new, was created entirely with AI and has not been audited. It is built to contain code you do not
trust, but do not make it your only defence against a determined attacker.

The [Threat model](threat-model.md) has the details, including known open gaps.

## What it protects against

Code in a sandbox, including root and its kernel, should not be able to:

- read or change host files that you did not share
- connect anywhere the rules do not allow
- reach your local network or services on your machine without an explicit rule
- use more CPU, memory or root disk than you gave it
- reach another sandbox

| Layer | What an attacker has to break |
|---|---|
| KVM | The hardware boundary between the VM and the host kernel |
| QEMU and virtiofsd | Both run with your user ID in bubblewrap, without network and with few files. QEMU also has a seccomp filter |
| Daemon | Parses messages from the VM, in memory-safe Rust. It runs as you and has your network access |

## What it does not protect against

- **Data leaving through allowed hosts.** Code that can reach `github.com` can upload there.
- **Changes in shared directories.** See [Share files](files.md).
- **Filling your disk through a writable share.** The disk limit covers only the root disk.
- **HTTP host names on a shared address.** boxvm checks that the TLS server name is allowed. It does not look inside TLS or at plain HTTP `Host` headers, so a site behind the same CDN as an allowed host may be reachable.
- **Side channels** between VMs on the same CPU.
- **Your other processes.** Anything that runs as you can control your sandboxes.

Secrets you pass with `-e` are visible to everything in the sandbox. They are
stored in `~/.local/share/boxvm`, which only you can read.

For machines you reach over SSH, see [Remote machines](remote.md#security).

On Kubernetes the pods are privileged; see [Kubernetes](kubernetes.md#security).
