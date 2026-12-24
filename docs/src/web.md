# Web UI and HTTP API

```console
$ boxvm serve
boxvm web UI: http://127.0.0.1:7777/#token=…
```

![A sandbox with its terminal, network rules and connection log](images/web-ui.png)

Open the printed link. You can create sandboxes, use a terminal, edit network
rules and watch connections. A connection that no rule allows has an **Allow** button.

**tmux**, above the terminal, keeps your session in the sandbox when you close the page, and
comes back to it later. The first time, it installs tmux if the image has none, and allows the
package mirror until that is done. A shell that is already open cannot move into tmux: it ends,
and a new one starts. `boxvm shell NAME --tmux` opens the same session from your terminal. The
session ends when the sandbox stops, also when it [stops because it is
idle](config.md#stop-when-idle).

**Split view** shows the terminals of several running sandboxes side by side. Choose them at the
top; each has its own **tmux** button. In your own terminal, use [`boxvm
tmux`](manage.md#several-at-once).

**Watch** shows [warnings about unusual behavior](manage.md#watch-for-unusual-behavior) of all
sandboxes as they happen, with buttons to open or stop the sandbox. There you also choose which
sandboxes a serious warning stops. A new warning appears on every page, and as a number next to
the sandbox.

**Overview** compares what all sandboxes use. A running sandbox shows its CPU, memory and
network of the last ten minutes; point at a graph to read a value. See
[what they mean](manage.md#what-they-use).

![CPU, memory and network of a sandbox](images/web-ui-usage.png)

For a sandbox with a [browser](browser.md), it shows that too, next to the terminal.

**Overview** lists all sandboxes and what they use. **Stop all** and **Delete all** show which ones
and ask first; to delete, you type a word. **Free disk space** deletes image disks that no sandbox uses.

**CSV** and **JSON** next to **Connections** download the whole connection log. **Export**
next to **Settings** downloads the settings, so that you can [create the same sandbox
again](tasks.md#create-the-same-sandbox-again).

**Settings** changes the CPUs, memory and disk of a sandbox. It gets them when it starts again;
**Restart now** does that at once.

Below that, sections open with a click: [background jobs](manage.md#background-jobs) with their
output, files to download and upload, [snapshots](manage.md#snapshots-and-copies), ports, variables and
shared directories, [MCP plugins](mcp-plugins.md) and kernel messages. **Duplicate** copies a sandbox
with its disk, and **Rename** needs it to be stopped. What needs a restart asks first.

**Connect** shows how to reach a sandbox from outside the browser, each with a **Copy**
button: a shell, one command, VS Code, SSH, the Python and TypeScript SDKs, and a
description of the sandbox to paste into a ticket or a prompt.

![Commands and code to connect to a sandbox, with copy buttons](images/web-ui-connect.png)

A new sandbox can start from a **Template**: a [profile](profiles.md), such as `claude`,
that sets the image and permissions.

Here `example.com` is allowed and `containerize.ch` is blocked by a **Deny** rule.
The connection fails in the terminal, and the list shows why:

![The terminal and connection log after a blocked request to containerize.ch](images/web-ui-blocked.png)

> The token gives full control: its holder can create a sandbox that shares any
> of your files. Keep the server on `127.0.0.1`. For access from elsewhere, use
> an SSH tunnel or a proxy with HTTPS.

The token is stored in `~/.local/share/boxvm/web-token`. Delete the file and
restart to get a new one, or set your own in `BOXVM_TOKEN`.

## API

From Python or TypeScript, use the [SDK](sdk.md) instead.

Send the token as `Authorization: Bearer TOKEN`.

| Request | Body |
|---|---|
| `GET /api/sandboxes` | |
| `POST /api/sandboxes` | `{"name": "dev", "image": "node:24", "allow": ["@npm"]}`; creates and starts it |
| `POST /api/sandboxes/NAME/start`, `…/stop` | |
| `DELETE /api/sandboxes/NAME` | |
| `POST /api/sandboxes/NAME/exec` | `{"command": ["npm", "test"], "timeout_seconds": 60}` |
| `POST /api/sandboxes/NAME/exec/stream` | The same. Returns the output as it comes, one JSON object per line: `{"stdout": "…"}` or `{"stderr": "…"}`, and at the end `{"end": {"code": 0, "timed_out": false}}`. Closing the connection ends the command |
| `GET`, `POST /api/sandboxes/NAME/jobs` | Like `exec`, but in the background and without a time limit; returns `{"id": 1}` |
| `GET /api/sandboxes/NAME/jobs/ID/log` | Returns `{"log": "…"}` |
| `DELETE /api/sandboxes/NAME/jobs/ID` | Ends the job |
| `GET /api/sandboxes/NAME/archive?path=/a/b` | Returns a file or directory as a tar archive, of any size |
| `PUT /api/sandboxes/NAME/archive?path=/a/b` | A tar archive, unpacked into that directory |
| `GET /api/sandboxes/NAME/files?path=/a/b` | Returns the file, up to 64 MiB |
| `PUT /api/sandboxes/NAME/files?path=/a/b` | The file's content |
| `POST /api/sandboxes/NAME/net` | `{"action": "allow", "rules": ["example.com:443"]}`; also `deny`, `remove`, and `default` with `["allow"]` or `["deny"]` |
| `POST /api/sandboxes/NAME/resize` | `{"cpus": 4, "memory": "8G", "disk": "40G", "restart": true}`; without `restart` it applies at the next start |
| `POST /api/sandboxes/NAME/idle` | `{"timeout": "2h"}`, or `"never"` |
| `POST /api/sandboxes/NAME/settings` | Any of `ports`, `unpublish`, `mounts`, `unmount`, `hide`, `protect`, `env`, `unset_env` and `restart`, as for `boxvm set` |
| `POST /api/sandboxes/NAME/fork`, `…/rename` | `{"name": "new"}`; `fork` also takes `snapshot` and `restart` |
| `GET`, `POST /api/sandboxes/NAME/snapshots` | `{"name": "before", "restart": false}` |
| `POST /api/sandboxes/NAME/snapshots/SNAPSHOT/restore` | `{"restart": false}` |
| `DELETE /api/sandboxes/NAME/snapshots/SNAPSHOT` | |
| `GET /api/alerts` | [Warnings](manage.md#watch-for-unusual-behavior) of all sandboxes |
| `DELETE /api/sandboxes/NAME/alerts` | Forgets them |
| `POST /api/sandboxes/NAME/watch` | `{"stop": true}`: a serious warning stops the sandbox |
| `GET /api/plugins` | Your MCP plugins and their allowed tools |
| `POST /api/sandboxes/NAME/mcps` | `{"action": "allow", "plugins": ["jira"]}`, or `remove` |
| `GET /api/sandboxes/NAME/console` | Kernel messages as `{"log": "…"}` |
| `POST /api/prune` | Deletes image disks that no sandbox uses |
| `GET /api/sandboxes/NAME/net/log` | The last 200 connections; all with `?all=true` |
| `GET /api/sandboxes/NAME/export` | Returns the settings as `{"config": "…"}`, without values of variables |
| `GET /api/stats`, `GET /api/sandboxes/NAME/stats` | The numbers of `boxvm stats --json` |
| `GET /api/hosts`, `GET /api/providers` | |
| `POST /api/hosts` | `{"name": "big", "address": "root@203.0.113.7"}` or `{"name": "b1", "provider": "gcp", "options": {}}`; answers before the machine is ready |
| `POST /api/hosts/NAME/start`, `…/stop`, `…/setup` | |
| `DELETE /api/hosts/NAME` | Deletes a created machine |

To use a [remote machine](remote.md), add the header `X-Boxvm-Host: NAME`.

Creating also accepts `cpus`, `memory`, `disk`, `user`, `workdir`, `mounts`,
`hide`, `protect`, `deny`, `net`, `ports`, `mcp`, `env`, `idle_timeout`, `clone`, `branch`, `depth`, `clone_dir` and `config` (the text of a `boxvm.toml`), with the same meaning as on
the command line. Errors come back as `{"error": "…"}`.
