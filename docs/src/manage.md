# Manage sandboxes

## Life of a sandbox

```mermaid
stateDiagram-v2
  direction LR
  [*] --> stopped: create
  stopped --> running: start, exec, shell, code
  running --> stopped: stop, or idle
  stopped --> [*]: rm
  running --> [*]: rm -f
```

| | Survives `stop` | Survives `rm` |
|---|---|---|
| Files on the sandbox's disk, installed packages | Yes | No |
| Running programs and memory | No | No |
| Network rules and other settings | Yes | No |
| Connection log | Yes | No |
| Shared directories | Yes | Yes, they are yours |

`boxvm run` without `--name` does all of it at once: create, start, run, delete.
A running sandbox [stops when it is idle](config.md#stop-when-idle).

## What you have

```console
$ boxvm ls
NAME                 STATUS   CPUS  MEMORY NETWORK  IMAGE
dev                  running     4   2048M limited  python:3.13
db                   stopped     4   2048M none     postgres:17
```

`NETWORK` is `none` without any allow rule, `limited` with some, and `open` if
everything public is allowed. `boxvm inspect dev` prints every setting as JSON.

## What they use

```console
$ boxvm stats
NAME                    CPU  CPUS          MEMORY    DISK  RECEIVED    SENT UPTIME
demo                  51.2%     2    316M of 512M    3.5M     21.0M   10.6K 0h03m
quiet                  0.4%     4    169M of 256M    3.4M        0B      0B 0h03m
```

| Column | Meaning |
|---|---|
| CPU | Of all its CPUs together, in the last five seconds |
| MEMORY | What the VM takes from your machine. Memory it once used stays taken until it stops |
| DISK | What it changed since the image |
| RECEIVED, SENT | Traffic with the outside and through published ports, since the start. Not shared directories or terminals |

All of it is measured on the host, so a sandbox cannot fake it. `--json` also has the last
ten minutes, one value every five seconds. The [web UI](web.md) draws them. A sandbox that
an older boxvm started has no numbers until you stop and start it.

## Change a sandbox

| Setting | How |
|---|---|
| Network rules | `boxvm net NAME …`, applies at once |
| Idle timeout | `boxvm idle NAME TIME`, applies at once |
| CPUs and memory | `boxvm resize NAME --cpus 4 --memory 8G`, applies when it starts again. `--restart` does that at once and ends its programs |
| Image, disk, shared directories, ports, variables | Fixed. Create a new sandbox |

To move your work to a new sandbox, [copy it with tar](tasks.md#save-and-restore-files).
If you keep the settings in a [`boxvm.toml`](config.md#boxvmtoml) and the code in a
shared directory, a new sandbox costs only a moment.

## See them from Linux

Each sandbox is a few ordinary processes that run as you:

```console
$ pgrep -af 'boxvm __daemon'                           # one per running sandbox, with its name
$ ps -C qemu-system-x86_64 -o pid,rss,pcpu,etime       # the VMs: real memory and CPU use
$ pstree -a $(pgrep -f 'boxvm __daemon dev$')          # everything that belongs to "dev"
```

```text
boxvm __daemon dev           network rules and sessions
├─ bwrap ─ virtiofsd         one per shared directory
└─ bwrap ─ qemu-system-x86   the VM
```

`rss` is what a VM uses now, in KiB, and is usually far below its limit. `virsh`
and `podman ps` do not list sandboxes. Use `boxvm stop` instead of `kill`, so that
the file system in the VM is closed properly.

Whether sandboxes survive when you log out depends on your system. To make sure,
run `loginctl enable-linger` once.

## Where things are

| Path | Contents |
|---|---|
| `~/.local/share/boxvm/sandboxes/NAME/` | Definition, disk, logs |
| `~/.local/share/boxvm/images/` | One disk per container image, shared by its sandboxes |
| `~/.local/share/boxvm/kernel/` | The guest kernel |
| `~/.local/share/boxvm/web-token` | Token of the web UI |
| `~/.config/boxvm/profiles/` | Your own [profiles](profiles.md) |
| `~/.config/boxvm/mcp/` | Your [MCP plugins](mcp-plugins.md) |
| `~/.config/boxvm/presets.toml` | Your own [network presets](network.md#your-own-presets) |
| `$XDG_RUNTIME_DIR/boxvm/` | Sockets of running sandboxes |

In the directory of a sandbox:

| File | Contents |
|---|---|
| `sandbox.json` | What `inspect` shows, including variables you set with `-e` |
| `disk.qcow2` | Changes since the image; grows as the sandbox writes |
| `net.log` | What `boxvm net NAME log` shows |
| `mcp.log` | What `boxvm mcps NAME log` shows |
| `console.log` | Kernel messages, also `boxvm console NAME` |
| `daemon.log` | Errors of boxvm itself |

## Free disk space

Image disks take the most space:

```console
$ du -sh ~/.local/share/boxvm/*
$ boxvm rm old-one another-one     # their changes
$ boxvm prune                      # image disks that no sandbox uses
$ podman image prune -a            # podman's own copies of images
```

> `podman image prune -a` deletes every image that no podman container uses, also
> those that have nothing to do with boxvm.

## Update

| What | How |
|---|---|
| boxvm | [Install](install.md) the new version. A running sandbox uses it after a restart |
| Guest kernel | `boxvm setup`, then restart the sandboxes |
| Image | `boxvm create NEW --pull -i …`. Existing sandboxes keep the old one |
| Packages in a sandbox | Its own package manager, such as `apt-get upgrade` |

## Remove boxvm

```console
$ boxvm ls
$ boxvm rm -f NAME...
$ rm -r ~/.local/share/boxvm ~/.config/boxvm
$ rm ~/.local/bin/boxvm ~/.local/bin/kubectl-boxvm
```

The first two commands stop everything. The third deletes the disks of all
sandboxes for good. If you used `boxvm code`, also remove the `Include` line with
`boxvm` from `~/.ssh/config`.
