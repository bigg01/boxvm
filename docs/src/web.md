# Web UI and HTTP API

```console
$ boxvm serve
boxvm web UI: http://127.0.0.1:7777/#token=…
```

![A sandbox with its terminal, network rules and connection log](images/web-ui.png)

Open the printed link. You can create sandboxes, use a terminal, edit network
rules and watch connections. A connection that no rule allows has an **Allow** button.

**Overview** compares what all sandboxes use. A running sandbox shows its CPU, memory and
network of the last ten minutes; point at a graph to read a value. See
[what they mean](manage.md#what-they-use).

![CPU, memory and network of a sandbox](images/web-ui-usage.png)

For a sandbox with a [browser](browser.md), it shows that too, next to the terminal.

**Overview** lists all sandboxes and what they use. **Stop all** and **Delete all** show which ones
and ask first; to delete, you type a word.

**CSV** and **JSON** next to **Connections** download the whole connection log. **Export**
next to **Settings** downloads the settings, so that you can [create the same sandbox
again](tasks.md#create-the-same-sandbox-again).

**Settings** changes the CPUs and memory of a sandbox. It gets them when it starts again;
**Restart now** does that at once.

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
| `GET /api/sandboxes/NAME/files?path=/a/b` | Returns the file, up to 64 MiB |
| `PUT /api/sandboxes/NAME/files?path=/a/b` | The file's content |
| `POST /api/sandboxes/NAME/net` | `{"action": "allow", "rules": ["example.com:443"]}` |
| `POST /api/sandboxes/NAME/resize` | `{"cpus": 4, "memory": "8G", "restart": true}`; without `restart` it applies at the next start |
| `POST /api/sandboxes/NAME/idle` | `{"timeout": "2h"}`, or `"never"` |
| `GET /api/sandboxes/NAME/net/log` | The last 200 connections; all with `?all=true` |
| `GET /api/sandboxes/NAME/export` | Returns the settings as `{"config": "…"}`, without values of variables |
| `GET /api/stats`, `GET /api/sandboxes/NAME/stats` | The numbers of `boxvm stats --json` |
| `GET /api/hosts`, `GET /api/providers` | |
| `POST /api/hosts` | `{"name": "big", "address": "root@203.0.113.7"}` or `{"name": "b1", "provider": "gcp", "options": {}}`; answers before the machine is ready |
| `POST /api/hosts/NAME/start`, `…/stop`, `…/setup` | |
| `DELETE /api/hosts/NAME` | Deletes a created machine |

To use a [remote machine](remote.md), add the header `X-Boxvm-Host: NAME`.

Creating also accepts `cpus`, `memory`, `disk`, `user`, `workdir`, `mounts`,
`hide`, `protect`, `deny`, `net`, `ports`, `env`, `idle_timeout`, `clone`, `branch`, `depth`, `clone_dir` and `config` (the text of a `boxvm.toml`), with the same meaning as on
the command line. Errors come back as `{"error": "…"}`.
