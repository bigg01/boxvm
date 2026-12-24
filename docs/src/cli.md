# Command reference

`boxvm COMMAND --help` prints the options of your version. `boxvm --version` tells
you which one you have. The same commands work as `kubectl boxvm` on a
[cluster](kubernetes.md#as-a-kubectl-plugin).

## Commands

**Run things**

| Command | What it does |
|---|---|
| `run [OPTIONS] [-- COMMAND]` | Create a sandbox, run a command or a shell in it, then delete it. `--name NAME` keeps it |
| `create [OPTIONS] NAME` | Define a sandbox without starting it; with `--clone`, it starts |
| `exec NAME -- COMMAND` | Run a command; starts the sandbox if needed. Options: `-u USER`, `-w DIRECTORY`, `-e NAME=VALUE`, `-d` for the [background](manage.md#background-jobs) |
| `jobs NAME` | List background jobs. `jobs NAME logs JOB [-f]` prints the output, `jobs NAME stop JOB` ends one |
| `tmux [NAME...]` | Shells of several sandboxes [side by side](manage.md#several-at-once) in tmux |
| `shell NAME` | Open a shell; starts the sandbox if needed. `--tmux` opens a tmux session that goes on when you leave, or comes back to it |
| `claude [OPTIONS] [-- ARGUMENTS]` | Run [Claude Code](profiles.md#claude-code) on the current directory |
| `code [NAME]` | Open in an [editor](editors.md). `--editor none` only prints the SSH address |

**Manage sandboxes**

| Command | What it does |
|---|---|
| `ls [--json]` | List sandboxes |
| `start NAME`, `stop NAME...` | Start it, or shut it down and keep its disk. `stop --all` stops all that are running |
| `rm [-f] NAME...` | Delete sandboxes and their disks. `-f` also deletes running ones. `rm --all` lists all of them and asks first; `-y` skips the question |
| `cp SOURCE TARGET` | Copy into the directory `TARGET`. One side is `NAME:/path` |
| `inspect NAME` | Print the full definition as JSON |
| `export [--with-env] NAME` | Print the settings as a [`boxvm.toml`](tasks.md#create-the-same-sandbox-again) |
| `resize NAME [--cpus N] [--memory SIZE] [--disk SIZE] [--restart]` | [Change the size](manage.md#change-a-sandbox) for the next start. A disk can only grow |
| `set NAME [OPTIONS]` | [Change ports, shared directories and variables](manage.md#change-a-sandbox): `-p`, `--unpublish`, `-v`, `--unmount`, `--hide`, `--protect`, `-e`, `--unset-env`, `--restart` |
| `rename NAME NEW` | Give a stopped sandbox another name |
| `fork NAME NEW [--snapshot SNAPSHOT] [--restart]` | [Copy](manage.md#snapshots-and-copies) a sandbox with its disk and settings |
| `snapshot NAME` | List snapshots of the disk. `snapshot NAME create`, `restore` or `rm`, and a name |
| `idle NAME [TIME]` | Show or set the [idle timeout](config.md#stop-when-idle) |
| `stats [NAME...] [--json]` | [CPU, memory, disk and network](manage.md#what-they-use) that running sandboxes use |
| `watch [NAME] [-f] [--json]` | [Warnings](manage.md#watch-for-unusual-behavior) about unusual behavior. `--stop on` stops the sandbox on a serious one, `--clear` forgets them |
| `console NAME` | Print the kernel messages of the VM |

**Network rules**

| Command | What it does |
|---|---|
| `net NAME` | Print the rules |
| `net NAME allow RULE...` | Add allow rules |
| `net NAME deny RULE...` | Add deny rules, which win |
| `net NAME remove RULE...` | Remove rules of either kind |
| `net NAME default allow` or `deny` | What happens when no rule matches |
| `net NAME log` | Connection attempts. Options: `-f` follow, `-d` only denied, `--last N`, `--json` |
| `net NAME presets` | List the presets |

**MCP plugins**

| Command | What it does |
|---|---|
| `mcps [--json]` | List your [MCP plugins](mcp-plugins.md) |
| `mcps --tools PLUGIN` | Ask its server which tools it has |
| `mcps NAME` | Plugins that a sandbox may use |
| `mcps NAME allow PLUGIN...`, `mcps NAME remove PLUGIN...` | Change that, at once |
| `mcps NAME log` | Tool calls. Same options as `net NAME log` |

**Interfaces and setup**

| Command | What it does |
|---|---|
| `tui` | [Terminal UI](tui.md) |
| `serve [--listen ADDRESS:PORT]` | [Web UI and HTTP API](web.md), by default on `127.0.0.1:7777` |
| `mcp` | Tools for [coding agents](agents.md). Options: `--allow-mount`, `--allow`, `--sandbox` |
| `profile`, `profile show NAME`, `profile new NAME [--from OTHER]` | [Profiles](profiles.md), also called templates |
| `host ls`, `add`, `create`, `start`, `stop`, `rm`, `setup`, `providers` | [Remote machines](remote.md) |
| `setup` | Download or update the guest kernel |
| `prune` | Delete image disks that no sandbox uses |
| `completion SHELL` | Print a [completion script](install.md) |

## Options of run, create, claude and code

| Option | Default | |
|---|---|---|
| `-i`, `--image IMAGE` | Debian with git and curl | Any container image |
| `--pull` | | Look for a newer image |
| `--profile NAME`, `--template NAME` | | Start from a [profile](profiles.md) |
| `-c`, `--config FILE` | `./boxvm.toml`, if it exists | [Settings file](config.md#boxvmtoml), or `-` for the input |
| `--no-config` | | Ignore `./boxvm.toml` |
| `--cpus N` | 4, or fewer if your machine has fewer | |
| `-m`, `--memory SIZE` | `2G` | At least `128M` |
| `--disk SIZE` | `20G` | At least the size of the image |
| `-v`, `--mount DIRECTORY[:PATH][:ro]` | | [Share a directory](files.md) |
| `--hide PATH` | | Make a shared path look empty |
| `--protect PATH` | | Make a shared path read-only |
| `-a`, `--allow RULE` | | [Allow connections](network.md) |
| `--deny RULE` | | Refuse connections; wins over `--allow` |
| `--net allow` or `deny` | `deny` | When no rule matches |
| `--mcp PLUGIN` | | Allow the tools of an [MCP plugin](mcp-plugins.md) |
| `-p`, `--publish [ADDRESS:]PORT[:PORT]` | | [Publish a port](network.md#publish-a-port) |
| `-e`, `--env NAME[=VALUE]` | | Set a variable, or copy it from your shell |
| `-u`, `--user USER` | The image's user | |
| `-w`, `--workdir PATH` | The first shared directory | |
| `--clone REPOSITORY` | | Start with a [git repository](tasks.md#start-with-a-git-repository) |
| `--branch NAME`, `--depth N`, `--clone-dir PATH` | Its default branch, all commits, `/work/NAME` | Details for `--clone` |
| `--idle-timeout TIME` | `15m` | Such as `90s`, `2h`, `1d` or `never` |

You can repeat `-v`, `--hide`, `--protect`, `-a`, `--deny`, `-p` and `-e`.
Sandbox names have up to 40 letters, digits, `-` and `_`.

## Options before the command

| Option | |
|---|---|
| `--host NAME` | Use a [remote machine](remote.md) |
| `--k8s` | Use a [Kubernetes cluster](kubernetes.md) |
| `--context`, `-n` or `--namespace`, `--runner-image`, `--storage-class` | Details for Kubernetes |

They come before the command: `boxvm --host big ls`.

## Environment variables

| Variable | Same as, or meaning |
|---|---|
| `BOXVM_HOST` | `--host` |
| `BOXVM_K8S=true` | `--k8s` |
| `BOXVM_CONTEXT`, `BOXVM_NAMESPACE`, `BOXVM_RUNNER_IMAGE`, `BOXVM_STORAGE_CLASS` | The options of the same names |
| `BOXVM_IDLE_TIMEOUT` | Idle timeout of new sandboxes |
| `BOXVM_TOKEN` | Token of `boxvm serve`, and for the SDKs |
| `BOXVM_URL` | Server that the SDKs use |
| `XDG_DATA_HOME` | Where sandboxes and images are stored, instead of `~/.local/share` |
| `XDG_CONFIG_HOME` | Where profiles are stored, instead of `~/.config` |

## Exit codes

| Code | Meaning |
|---|---|
| 0 to 124, 126 and up | From your command. 128 plus a number means that a signal ended it: 137 is a kill, often for lack of memory |
| 125 | boxvm itself failed, for example because the sandbox does not exist or the program was not found |
