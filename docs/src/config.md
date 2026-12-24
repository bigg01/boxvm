# Images, resources and boxvm.toml

Any container image works, including your own local podman images. boxvm uses its
files, environment, user and working directory. It ignores the entrypoint and
command.

```console
$ podman build -t my-env . && boxvm run -i localhost/my-env
```

| Option | Default |
|---|---|
| `--cpus` | 4, or fewer if your machine has fewer |
| `--memory` | `2G`. Memory the sandbox frees goes back to the host |
| `--disk` | `20G`. Only used space takes up room |

## Stop when idle

A sandbox stops after **15 minutes without activity**, which frees its memory. Its disk
stays, and the next `exec`, `shell` or `code` starts it again. Running
programs do not survive that.

```console
$ boxvm create dev --idle-timeout 2h     # or 90s, 30m, 1d, never
$ boxvm idle dev                         # show it
$ boxvm idle dev never                   # change it; applies at once
```

To change the default for new sandboxes, set `BOXVM_IDLE_TIMEOUT=1h` in your shell. In
`boxvm.toml` or a [profile](profiles.md), use `idle_timeout = "1h"`. The web UI and
the terminal UI can change it too.

This counts as activity:

- input or output in a terminal. A terminal that is only left open does not count
- a command that `boxvm exec` or the API is waiting for, even if it is silent
- a [background job](manage.md#background-jobs), until it ends
- an open connection from an editor or SSH
- traffic on a published port
- more than 5% use of one CPU core, for example by a build in the background

> Set `never` for a server that waits for requests. A request does not start a
> stopped sandbox. The same goes for programs that you put in the background
> yourself and that mostly wait or download slowly; as a job, they count.

`boxvm run` without `--name` has no timeout by default, because the sandbox is deleted when
it ends.

## boxvm.toml

Put a `boxvm.toml` in a project to share its settings. `run` and `create` read
it from the current directory. Options on the command line are added to it or
override it.

```toml
image = "node:24"
cpus = 4
memory = "4G"
disk = "20G"
mounts = ["."]
hide = [".env"]
protect = [".git/hooks", ".git/config"]
ports = ["3000"]
idle_timeout = "1h"

[env]
NODE_ENV = "development"

[network]
default = "deny"
allow = ["@npm", "@github", "host.internal:5432"]
deny = []
```

To start with a [git repository](tasks.md#start-with-a-git-repository), add `clone`, and
if you like `branch`, `depth` and `clone_dir`.

Two more keys: `profile` starts from a [permission profile](profiles.md), and
`read_only = true` makes all shared directories read-only.

Paths are relative to the file. Read the file before you use a project from
someone else, because it decides what gets shared. `--no-config` ignores it.
