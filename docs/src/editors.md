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

## Start sandboxes from the editor

There is a plugin for VS Code and VSCodium, and one for IntelliJ IDEA and OpenIDE 2024.3 or
newer. Both list your sandboxes in a side bar, where you start, stop and delete them and open
a terminal. They run the `boxvm` program on your machine, so [install](install.md) that first.

Download the files from the [latest release](https://github.com/bigg01/boxvm/releases/latest),
or build them with `make editors`:

| Editor | Install |
|---|---|
| VS Code | `code --install-extension boxvm-vscode.vsix` |
| VSCodium | `codium --install-extension boxvm-vscode.vsix` |
| IntelliJ IDEA, OpenIDE | *Settings > Plugins > ⚙ > Install Plugin from Disk*, then choose `boxvm-jetbrains.zip` |

| Command | What it does |
|---|---|
| **Start Sandbox for Folder** (VS Code), **Tools > Start boxvm Sandbox for Project** (JetBrains) | You edit on your machine, and a terminal in the sandbox opens. The first time, it asks for a [profile](profiles.md) and a name |
| **Open Folder in Sandbox** (only VS Code and VSCodium) | The same as `boxvm code`: a new window that works in the sandbox. It needs the SSH extension above, but does not install the extensions named in `devcontainer.json` |

If the editor has not marked the project as trusted, a new sandbox ignores its `boxvm.toml` and
`devcontainer.json`. If boxvm is neither in `PATH` nor in `~/.local/bin`, set its path in the
settings, under `boxvm.path` or *Tools > boxvm*. Projects cannot change that setting. The
plugins show the sandboxes of this machine, not those on [remote machines](remote.md) or
Kubernetes.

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
