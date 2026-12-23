# VS Code, VSCodium and JetBrains

`boxvm code` opens a project in a sandbox, much like a dev container. The
terminal, language servers and debugger run in the VM.

```console
$ cd ~/code/shop
$ boxvm code --profile node
```

The first time, this creates a sandbox named after the directory, shares the
directory with it, installs an SSH server in it and opens your editor. After
that, the same command opens the same sandbox. You need one extension:

| Editor | Install |
|---|---|
| VS Code | `code --install-extension ms-vscode-remote.remote-ssh` |
| VSCodium | `codium --install-extension jeanp413.open-remote-ssh` |

VSCodium downloads its server inside the sandbox, so allow `@github`. To install
extensions, allow `@vscode` or, for VSCodium, `@open-vsx`. Choose an editor with
`--editor codium`. With `--editor none` you only get the SSH address.

> A remote editor session trusts the machine it connects to. For code you
> distrust, edit on your machine and use `boxvm shell` instead.

## Settings

A new sandbox takes its settings from the options you pass and from the first of
these that exists:

1. `boxvm.toml`
2. `.devcontainer/devcontainer.json` or `.devcontainer.json`
3. Defaults

From `devcontainer.json`, boxvm uses `image`, `remoteUser`, `containerEnv`,
`workspaceFolder`, `forwardPorts`, the create commands and the VS Code
extensions. It tells you what it ignores, such as `features`. It never runs
`initializeCommand` on your machine, and refuses files that build an image. Add
network rules like this:

```json
"customizations": { "boxvm": { "allow": ["@npm", "@github", "@vscode"] } }
```

## How it connects

boxvm adds one `Include` line to `~/.ssh/config`. After that, every sandbox you
opened once is reachable as `NAME.boxvm`, also for `ssh`, `scp` and `rsync`. No port is
opened: SSH runs through `boxvm`, which starts the sandbox if needed.

## On Kubernetes

```console
$ boxvm --k8s code --profile node
```

A cluster cannot see your files, so the sandbox gets a **copy** of the project,
without files that git ignores. The `.git` directory is included. Push your work
or fetch it with `boxvm --k8s cp` before you delete the sandbox.

## IntelliJ IDEA and OpenIDE

**With local files.** This works with the free editions and with OpenIDE. The IDE
runs on your machine and your code runs in the sandbox:

```console
$ boxvm code --editor openide      # or: --editor idea
```

Then set **Settings > Tools > Terminal > Shell path** to `boxvm shell NAME`. To
run something with a button, add a *Shell Script* run configuration with
`boxvm exec NAME -- COMMAND`. To debug Java, publish a port with `-p 5005`, start
the program with `-agentlib:jdwp=transport=dt_socket,server=y,suspend=n,address=*:5005`
and use *Remote JVM Debug*.

**With the IDE in the sandbox.** This needs a paid JetBrains edition, and we have
not tested it. Run `boxvm code --editor none -m 8G -a @jetbrains`, then connect to
`NAME.boxvm` under *Remote Development > SSH* with *OpenSSH config* as the
authentication type.
