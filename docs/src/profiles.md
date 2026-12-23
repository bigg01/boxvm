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
| `aws`, `azure`, `gcp`, `hetzner` | That cloud, GitHub, OpenTofu registry | A [shell for cloud administrators](cloud-shells.md) |
| `browser` | none, until you allow a site | [Chromium, shown in the web UI](browser.md) |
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
$ boxvm claude
```

It shares the current directory at the same path, so Claude's changes appear in your
project at once. The first time it creates a sandbox called `claude-app`; after that
it opens the same one, with your login and history. After [15 idle minutes](config.md#stop-when-idle)
the sandbox stops, also if Claude is still open; `boxvm claude -- --continue` takes up
the conversation again.

```console
$ boxvm claude -- --continue                        # arguments for Claude Code go after --
$ boxvm claude -- --dangerously-skip-permissions    # no questions; the sandbox is the limit
$ boxvm claude -a api.example.com --memory 8G       # options for a new sandbox
$ boxvm net claude-app allow api.example.com        # or allow a host later
```

Your settings and plugins in `~/.claude` are not shared. The project's `boxvm.toml`
and `devcontainer.json` are not used, because they must not decide what Claude may do;
to use one, pass `--config boxvm.toml`. With `--host` or `--k8s`, Claude works on a
copy of the directory.

In the [web UI](web.md) and the [terminal UI](tui.md), choose the template `claude`
for a new sandbox, then run `claude` in its shell.

![Claude Code running in a sandbox in the web UI, with its allowed and denied connections](images/web-ui-claude.png)

The image has Node.js, Python, git, `gh` and `ripgrep`, but not Claude Code: the
first start installs the official release from `claude.ai` into the sandbox. Sign in
with the link it prints. If `ANTHROPIC_API_KEY` or `CLAUDE_CODE_OAUTH_TOKEN` is set in your
shell, `boxvm claude` passes it on for that session, except to other machines. The login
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
