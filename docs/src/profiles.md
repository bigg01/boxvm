# Permission profiles

A profile is a named set of permissions, so that you do not have to list them
for each sandbox.

```console
$ boxvm run --profile python -v .
```

| Profile | Network | Image |
|---|---|---|
| `python` | PyPI, GitHub | `python:3.13` |
| `node` | npm, GitHub | `node:24` |
| `rust` | crates.io, GitHub | `rust:1` |
| `go` | Go module proxy, GitHub | `golang:1` |
| `java` | Maven Central, Gradle, GitHub | `maven:3-eclipse-temurin-21` |
| `agent` | Claude and OpenAI APIs, npm, PyPI, GitHub | `node:24` |
| `claude` | Claude, npm, PyPI, GitHub | `boxvm-agent`, see [below](#claude-code) |
| `offline` | none | default |
| `review` | none; shared directories are read-only | default |

In every shared directory, they all

- hide secrets such as `.env` and `.npmrc`
- protect files that tools on your machine run or trust, such as `.git/hooks`,
  `.vscode` and `.claude`

This applies to files that exist when you create the sandbox. A profile shares no
directory by itself. Code that can reach GitHub can also upload there; use
`offline` if that matters.

## Claude Code

This runs Claude Code itself in a sandbox, so that even without permission prompts
it can only change the directories you share and reach the hosts you allow:

```console
$ cd ~/code/app
$ boxvm create claude-app --profile claude -v .
$ boxvm exec claude-app -- claude
```

In the [web UI](web.md) and the [terminal UI](tui.md), choose the template `claude`
for a new sandbox, then run `claude` in its shell.

![Claude Code running in a sandbox in the web UI, with its allowed and denied connections](images/web-ui-claude.png)

The image has Node.js, Python, git, `gh` and `ripgrep`, but not Claude Code: the
first start installs the official release from `claude.ai` into the sandbox. Sign in
with the link it prints, or pass your own key with `-e ANTHROPIC_API_KEY`. The login
stays on the sandbox's disk until you delete the sandbox.

- Everything in the sandbox can read that login or key, and send data to the allowed hosts.
- Connectors from claude.ai are blocked. To use them, allow `mcp-proxy.anthropic.com`.
- `claude --dangerously-skip-permissions` works, because the image does not run as root.
  On Kubernetes, also set `--user node`.

## Add your own

```console
$ boxvm profile new work --from python
/home/you/.config/boxvm/profiles/work.toml
```

Edit the file. It has the format of [`boxvm.toml`](config.md#boxvmtoml):

```toml
# Python with our package index
profile = "python"
memory = "4G"
hide = ["secrets"]

[network]
allow = ["pypi.example.com:443"]
```

Then use it with `--profile work`. Lists are added to those of the profile it
starts from, and other values replace them. To leave out something that is
built in, copy the profile instead:

```console
$ boxvm profile show python > ~/.config/boxvm/profiles/python-strict.toml
```

A profile with the name of a built-in one replaces it. `boxvm profile` lists them
all. In a project, put `profile = "work"` in `boxvm.toml`. The SDKs and the HTTP
API accept `profile` too.
