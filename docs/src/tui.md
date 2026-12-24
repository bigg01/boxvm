# Terminal UI

```console
$ boxvm tui
```

It shows your sandboxes, their network rules and their connections as they
happen. It also works over SSH, and with `--host` and `--k8s`.

![Sandboxes on the left; the network rules and connections of the chosen one on the right](images/tui.png)

| Key | |
|---|---|
| `enter` | Open a shell |
| `e` | Open in VS Code or VSCodium |
| `s` | Start or stop |
| `n` | Create: choose a [template](profiles.md) with `tab`, then type a name and the options of `boxvm create` |
| `f`, `r` | [Copy with its disk](manage.md#snapshots-and-copies), or rename |
| `o` | Snapshots: type `create`, `restore` or `rm` and a name |
| `p` | [MCP plugins](mcp-plugins.md): type `allow` or `remove` and a name |
| `t` | Switch what happens when no network rule matches |
| `c` | Change the CPUs and memory, for the next start. Add `restart` to apply it at once |
| `i` | Change the [idle timeout](config.md#stop-when-idle) |
| `D` | Delete, after a question |
| `a`, `d` | Allow or deny a host. On a connection, it fills in that host |
| `x` | Remove the selected rule |
| `m` | [Remote machines](remote.md): use, add, start, stop, delete |
| `tab` | Next pane |
| `?` | All keys |
