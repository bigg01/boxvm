# Threat model

This page lists what boxvm defends, against whom, how, and where it falls short.
The [Security model](security.md) is the short version.

It was written with AI in December 2026 by reading the source code. The two
[open gaps](#open-gaps) marked as tested were reproduced with real sandboxes. It is
not an audit.

## What is worth protecting

| Asset | Why |
|---|---|
| Your files and account | SSH keys, source code, browser sessions |
| Your local network and local services | Often have no password of their own |
| Secrets given to a sandbox | API keys and logins |
| Rules and definitions of sandboxes | Whoever changes them decides what a sandbox can reach |
| The web token | Can create a sandbox that shares any of your files |
| CPU, memory and disk | A sandbox should not stop your other work |

## Who might attack

| Attacker | Trusted? | Starts with |
|---|---|---|
| Code in a sandbox | No | Root and the kernel in the VM |
| A model that uses `boxvm mcp` or the SDK tools | No, it may follow instructions in text it reads | The tools, within the limits you set |
| A server that a sandbox connects to | No | Its replies |
| A website open in your browser | No | Requests to `127.0.0.1` |
| Another user on your machine | No | Their own account |
| The author of an image or project you use | No, once it is in the sandbox | The image, or files such as `boxvm.toml` |
| Programs that run as you, and root | Yes | Everything already |
| Cluster administrators, and anyone who can create pods in the namespace | Yes | The nodes |

## Trust boundaries

```mermaid
flowchart LR
  model["Model or agent"]
  browser["Browser"]

  subgraph host["Your account: trusted"]
    mcp["boxvm mcp"]
    web["boxvm serve"]
    daemon["Sandbox daemon<br/>rules, DNS, connections"]
    state[("Definitions, rules,<br/>secrets, token")]
    files[("Shared directories")]
    subgraph jail["Jail: less trusted"]
      qemu["QEMU"]
      vfs["virtiofsd"]
    end
  end
  subgraph vm["VM: not trusted"]
    code["Your command, root, kernel, agent"]
  end
  net(("Network"))

  model -- "1: tool calls" --> mcp
  browser -- "2: HTTP and token" --> web
  code -- "3: vsock messages" --> daemon
  code -- "4: virtual devices" --> qemu
  code -- "5: file requests" --> vfs
  vfs --> files
  daemon -- "6: checked connections" --> net
  mcp --> state
  web --> state
  daemon --> state
```

## Threats and defenses

### Escaping the VM (3, 4, 5)

| Threat | Defense | What remains |
|---|---|---|
| A bug in KVM or in vhost-vsock | Few virtual devices, no nested virtualization | These run in your host kernel, so one bug can be enough. Keep it updated |
| A bug in QEMU or virtiofsd | Both run in a jail, without network and with few files. QEMU has a seccomp filter | The attacker gets the directories shared with that sandbox |
| Malicious messages to the daemon | Memory-safe Rust, size limits, timeouts, at most 2048 connections | The daemon is **not** jailed: a bug there gives access to your account |
| One sandbox posing as another | The daemon accepts only the vsock address of its own VM. The guest never listens | |
| Side channels between VMs | None | Do not run code from different parties next to secrets |

### Getting around the network rules (3, 6)

| Threat | Defense | What remains |
|---|---|---|
| Ignoring the rules in the VM | The VM has no network card. Rules, DNS and connections are on the host | |
| A name that resolves to a private address | Every address is checked after DNS, and exactly that address is dialed | |
| Reaching your network or cloud metadata | Private and host addresses need an explicit rule, even with `--net allow` | |
| Another site behind the same CDN | The TLS server name must be allowed too | Not detected with plain HTTP, without a server name, with Encrypted Client Hello, or through a different name inside TLS |
| Sending data out | No network by default | Every allowed host that accepts data is a way out, such as `@github` |
| Sending data out through DNS | Names that no rule allows are never looked up | With `*.example.com` or `--net allow`, the names looked up can carry data |
| Hiding traces | Every attempt is logged on the host | The log keeps about 16 MiB, so many connections push out old entries |

### Damaging or reading your files (5)

| Threat | Defense | What remains |
|---|---|---|
| Reading files you did not share | Only shared directories are visible in virtiofsd's jail | See [open gaps](#open-gaps) |
| Undoing `:ro`, `--hide` or `--protect` | They are mounts on the host, and their parent directories cannot be moved | Paths that do not exist at the start are not covered |
| Planting files that you run later | `--protect` | Build scripts, new editor settings and symbolic links in a writable share. Review changes first |
| A hostile archive in `boxvm cp` | The host's GNU tar refuses to write outside the target | Copied files are still untrusted |
| Control characters in output | None | Output goes to your terminal unchanged, so its display can be misleading |

### Misusing the interfaces (1, 2)

| Threat | Defense | What remains |
|---|---|---|
| A tricked model shares your home directory or opens the network | Only directories, rules and sandboxes that you approved. No tool changes the rules of an existing sandbox | See [open gaps](#open-gaps). An agent that can also run commands on your machine is not limited by this |
| A website sends requests to the local server | Every API call needs the token. The page cannot be framed and loads no foreign scripts | |
| Someone reads the token | Random, stored in a file only you can read | Traffic is plain HTTP. Keep it on `127.0.0.1` or put HTTPS in front |
| Other users connect to your sandboxes | Control sockets are in a directory only you can open | Any local user can connect to a published port |

### Images and projects

| Threat | Defense | What remains |
|---|---|---|
| A malicious image | Its programs run only in the VM | podman and mkfs process its files on your machine, as you, outside the jail |
| A changed image or kernel download | HTTPS, and Alpine's package signatures for the kernel | Images are not pinned or checked for signatures. Use a digest: `image@sha256:…` |
| A `boxvm.toml` in a project you cloned | `--no-config` | The file can share any directory and allow any host. **Read it first** |
| A manipulated boxvm release | Checksums and build provenance | You have to check them |

### Using up resources

| Threat | Defense | What remains |
|---|---|---|
| CPU, memory, root disk | Limits for each sandbox | No limit for all sandboxes together, and a model can create many |
| Filling the disk through a writable share | None | Use a separate file system or a quota |
| Flooding the network | At most 2048 connections for each sandbox | No bandwidth limit |

### On Kubernetes

| Threat | Defense | What remains |
|---|---|---|
| Escaping the VM | The same jail. The daemon and QEMU do not run as root | The container is privileged, so the way to the node is shorter |
| A malicious image | Only boxvm itself is started in the init container made from it | The kubelet pulls and unpacks the image on the node |
| Using the pod's access to the cluster | No service account token in sandbox pods. Cluster addresses need a rule | boxvm sets up no Kubernetes network policies |
| Taking over the web UI | Token, and a role limited to its namespace | That role can create privileged pods, so the token is worth as much as root on the nodes |
| Reading secrets passed with `-e` | Stored in a Kubernetes Secret | Readable by everyone who may read Secrets in the namespace |

## Open gaps

Defenses that should hold, but do not yet.

1. **A shared directory can be swapped for a symbolic link (tested).** If one
   sandbox can write to a directory and another sandbox shares a directory
   *inside* it, the first can replace the inner directory with a link. After its
   next start, the second sandbox can read and write wherever the link points,
   with your permissions. A model with the MCP tools can set up both sandboxes itself.
   *Until this is fixed:* do not share nested directories with different sandboxes. For
   agents, pass `--allow-mount` with an empty directory.
2. **The MCP server protects git hooks only at the top of a share (tested).** If the model
   shares `.git` itself, or a directory that contains several repositories, it can
   write hooks and settings that git later runs on your machine.
   *Until this is fixed:* the same `--allow-mount` advice applies, or check
   `.git/hooks` and `.git/config` before you use git.
3. **A model can choose any image name (from the code).** podman downloads it with
   your network access, not the sandbox's rules. The name can carry data to a server
   of the attacker's choice.
   *Until this is fixed:* let your agent ask before it uses `sandbox_create`.

## Assumptions

If one of these is wrong, the defenses above do not hold:

- Your host kernel, CPU firmware, QEMU, virtiofsd and bubblewrap are up to date.
- Nobody else controls your account, and no untrusted program runs in it.
- `~/.local/share/boxvm` is on a file system that respects permissions.
- You read the rules and shared directories before you start a sandbox.

## Your part

- Allow single hosts, not `*`. Prefer `:ro`, or `boxvm cp`, to a writable share.
- Give a sandbox only keys that you can revoke and that can do little.
- Delete sandboxes that you no longer need, and look at `boxvm net NAME log`.
- On Kubernetes, use separate nodes and a separate namespace.

Review this page when a change adds an interface, a virtual device, a message
from the guest, or a new way to share files.
