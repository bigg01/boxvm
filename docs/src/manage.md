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

## Several at once

```console
$ boxvm tmux web db worker
```

This splits your terminal with [tmux](https://github.com/tmux/tmux), which has to be installed on
your machine: one pane for each sandbox, with its name above. It starts those that are stopped.
Without names, it takes all that are running. `ctrl-b d` leaves, and the same command comes back
to the same shells. If you are in tmux already, you get a new window there.

| Keys | |
|---|---|
| `ctrl-b` and an arrow, or a click | Go to another pane |
| `ctrl-b z` | Make one pane large, and small again |
| `ctrl-b :setw synchronize-panes` | Type into all sandboxes at once; the same again stops it |

In the [web UI](web.md), **Split view** shows several sandboxes too.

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

## Watch for unusual behavior

```console
$ boxvm watch                 # warnings of all sandboxes; -f goes on
2026-01-05T10:20:30Z dev                  serious  tried to reach several addresses of your private network: 10.0.0.1, 10.0.0.2, 10.0.0.3
$ boxvm watch dev --stop on   # from now on, a serious warning stops it
$ boxvm watch dev --clear     # forget the warnings
```

| Warning | When | |
|---|---|---|
| `refused-connections` | 20 refused within a minute | serious |
| `private-network` | 3 different private addresses refused within a minute | serious |
| `disguised-connection` | The TLS server name is not one that the rules allow | serious |
| `refused-tools` | 5 calls of [plugin](mcp-plugins.md) tools refused within a minute | serious |
| `upload` | More than 200 MiB sent within ten minutes, also through published ports | note |
| `cpu` | 90% of its CPUs for ten minutes | note |

Every running sandbox is watched, from outside, so it cannot hide or fake a warning. The same one
comes at most every ten minutes. In the [web UI](web.md), **Watch** shows them as they happen.

> These are hints. A program that works slowly, or uses only what you allowed, causes none, and
> an ordinary build can cause one. The network rules protect you, not the warnings.

A sandbox that an older boxvm started is watched after you stop and start it.

## Change a sandbox

| Setting | How |
|---|---|
| Network rules | `boxvm net NAME …`, applies at once |
| Idle timeout | `boxvm idle NAME TIME`, applies at once |
| CPUs, memory, disk | `boxvm resize NAME --cpus 4 --memory 8G --disk 40G`, applies when it starts again. A disk can only grow |
| Published ports | `boxvm set NAME -p 8080:80 --unpublish 3000`, applies when it starts again |
| Shared directories | `boxvm set NAME -v ~/data:/data:ro --unmount /old`, applies when it starts again |
| Variables | `boxvm set NAME -e LEVEL=debug --unset-env TOKEN`, applies to new commands |
| Name | `boxvm rename NAME NEW`, while it is stopped |
| Image | Fixed. Create a new sandbox |

`--restart` makes `resize` and `set` apply at once. It ends the programs in the sandbox.

> What a [profile](profiles.md) hides or protects, such as `.env`, is not hidden in a directory
> that you share later. Give `--hide` and `--protect` together with `-v`.

On Kubernetes, the disk and the name are fixed and directories cannot be shared. On a remote
machine, directories cannot be shared either.

To move your work to a new sandbox, [copy it with tar](tasks.md#save-and-restore-files).
If you keep the settings in a [`boxvm.toml`](config.md#boxvmtoml) and the code in a
shared directory, a new sandbox costs only a moment.

## Snapshots and copies

A snapshot keeps the disk as it is now, for example before a risky upgrade:

```console
$ boxvm stop dev
$ boxvm snapshot dev create before-upgrade
$ boxvm snapshot dev                              # list them
$ boxvm snapshot dev restore before-upgrade       # what the disk has now is lost
$ boxvm snapshot dev rm before-upgrade
```

A copy is a new sandbox that starts with the same disk and settings:

```console
$ boxvm fork dev experiment
$ boxvm fork dev second --snapshot before-upgrade
```

- Only the disk is saved, not memory or running programs. The sandbox must therefore be
  stopped; `--restart` stops it and starts it again. Copying a snapshot works at any time.
- Restoring does not touch the settings, so a network rule that you removed stays removed.
- A copy has the same rules, variables with their values, shared directories and MCP plugins. It
  has no published ports, because two sandboxes cannot use the same one.
- Each takes as much space as the sandbox's own changes. On Btrfs and XFS, it takes space only
  for what changes later.
- `rm` deletes the snapshots of a sandbox too. Copies are independent and stay.
- Not available on Kubernetes. Use the volume snapshots of your storage there.

## Background jobs

```console
$ boxvm exec -d dev -- npm run build
1
$ boxvm jobs dev
 JOB STATUS       STARTED              COMMAND
   1 running      2026-01-05T10:20:30Z npm run build
$ boxvm jobs dev logs 1 -f                        # until it ends
$ boxvm jobs dev stop 1
```

The job goes on when you close the terminal. While one runs, the sandbox does not count as
[idle](config.md#stop-when-idle), so stop a server that you no longer need. Jobs end with the
sandbox and do not start again with it. boxvm keeps the output outside of the sandbox: at least the
last 8 MiB of each job, for the last 50 jobs.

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
| `alerts.log` | What `boxvm watch NAME` shows |
| `snapshots/` | Saved disks |
| `jobs/` | Background jobs and their output |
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
