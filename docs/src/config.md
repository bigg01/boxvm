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

[env]
NODE_ENV = "development"

[network]
default = "deny"
allow = ["@npm", "@github", "host.internal:5432"]
deny = []
```

Two more keys: `profile` starts from a [permission profile](profiles.md), and
`read_only = true` makes all shared directories read-only.

Paths are relative to the file. Read the file before you use a project from
someone else, because it decides what gets shared. `--no-config` ignores it.
