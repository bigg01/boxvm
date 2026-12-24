# boxvm sandboxes

Start disposable Linux microVMs for your projects from VS Code or VSCodium.

- **Start Sandbox for Folder**: edit on your machine, with a terminal in the sandbox.
- **Open Folder in Sandbox**: a new window that works in the sandbox, over SSH. Needs
  `ms-vscode-remote.remote-ssh`, or `jeanp413.open-remote-ssh` in VSCodium.
- The boxvm side bar lists your sandboxes, to start, stop, open and delete them.

It needs [boxvm](https://github.com/bigg01/boxvm) on a Linux machine with KVM. If the program is
neither in `PATH` nor in `~/.local/bin`, set `boxvm.path` in your user settings.

A sandbox for a folder in Restricted Mode ignores its `boxvm.toml` and `devcontainer.json`.
