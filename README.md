<p align="center"><img src="assets/logo.svg" alt="" width="96" height="96"></p>

# boxvm

[![CI](https://github.com/bigg01/boxvm/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/bigg01/boxvm/actions/workflows/ci.yml)
[![Docs](https://github.com/bigg01/boxvm/actions/workflows/docs.yml/badge.svg?branch=main)](https://bigg01.github.io/boxvm/)
[![License: MIT or Apache 2.0](https://img.shields.io/badge/license-MIT%20or%20Apache--2.0-blue)](#license)
[![Platform: Linux x86-64](https://img.shields.io/badge/platform-Linux%20x86--64-lightgrey)](docs/src/install.md)
[![Buy me a coffee](https://img.shields.io/badge/buy%20me%20a%20coffee-PayPal-0070ba?logo=paypal)](https://paypal.me/bigg023)

> **Created 100% with AI, and without support.** All code and documentation in
> this project was made with AI. There is no support, no warranty and no promise
> of fixes or updates. Use it at your own risk, and read the
> [Security model](docs/src/security.md) first.

MicroVM sandboxes for Linux, fully open source and rootless: on your machine, on a
server or cloud over SSH, or on Kubernetes. Every sandbox is a real VM with its own
kernel, and the **host** decides what it can reach.

Created by [Oliver Guggenbühl](https://github.com/bigg01).

```console
$ boxvm run -i python:3.13 -a @pypi -v . -- sh -c 'pip install -q requests && python test.py'
```

**Control**

- No network until you allow a host. Rules apply live, and every attempt is logged.
- Shared directories can be read-only, or have parts hidden or protected.
- [Permission profiles](docs/src/profiles.md) for Claude Code, Node, Python, Go, Java and Rust, or your own.
- [Cloud shells](docs/src/cloud-shells.md) for AWS, Azure, Google Cloud and Hetzner administrators.
- [A browser](docs/src/browser.md) that opens only the sites you allow, shown in the web UI.
- [Start with a git repository](docs/src/tasks.md#start-with-a-git-repository), and [export the settings](docs/src/tasks.md#create-the-same-sandbox-again) to create the same sandbox again.

**Use it from**

- The command line, a [web UI](docs/src/web.md) or a [terminal UI](docs/src/tui.md).
- [Claude Code, Codex and OpenCode](docs/src/agents.md), as a plugin or MCP server.
- [VS Code, VSCodium and JetBrains IDEs](docs/src/editors.md), with plugins to start sandboxes from the editor. It reads `devcontainer.json`.
- [Python and TypeScript](docs/src/sdk.md), with adapters for agent frameworks.

**Run it on**

- Your own machine with KVM.
- [A remote machine](docs/src/remote.md) over SSH. Plugins create one on Proxmox, AWS, Google Cloud or Azure, or use your Hetzner dedicated server.
- [Kubernetes](docs/src/kubernetes.md), with a Helm chart and Argo CD and Flux examples.

![The web UI after a sandbox tried to reach containerize.ch, which a rule blocks](docs/src/images/web-ui-blocked.png)

Claude Code in a sandbox made from the [`claude` template](docs/src/profiles.md#claude-code):

![Claude Code running in a sandbox in the web UI, with its allowed and denied connections](docs/src/images/web-ui-claude.png)

Chromium in a sandbox, from the [`browser` template](docs/src/browser.md):

![Chromium in a sandbox, shown in the web UI next to its allowed and refused connections](docs/src/images/browser.png)

The [terminal UI](docs/src/tui.md):

![Sandboxes on the left; the network rules and connections of the chosen one on the right](docs/src/images/tui.png)

A [cloud shell](docs/src/cloud-shells.md) for AWS, with a made-up account. In production, it asks before it deletes:

![The AWS shell in the web UI: account, cost by service, and a refused deletion in production](docs/src/images/cloud-aws.png)

## Install

You need x86-64 Linux with KVM, plus QEMU, podman, bubblewrap and virtiofsd.
Follow [Install](docs/src/install.md), or build it with `make install`. Then:

```console
$ boxvm run                       # a shell in a new sandbox, deleted when you leave
$ boxvm claude                    # Claude Code on the current directory, in a sandbox
$ boxvm serve                     # the web UI
$ source <(boxvm completion bash) # tab completion; also zsh and fish
```

## How it works

```mermaid
flowchart LR
  cli["boxvm CLI"]

  subgraph host["Your machine"]
    daemon["Sandbox daemon<br/>one per sandbox"]
    policy{{"Network policy<br/>allow / deny"}}
    log[("net.log")]
    dirs[("Shared<br/>directories")]

    subgraph jail["bubblewrap jail"]
      vfs["virtiofsd<br/>read-only, hide, protect"]
      subgraph vm["QEMU microVM (KVM)"]
        app["Your command"]
        agent["boxvm agent<br/>DNS and TCP relay, exec"]
        disk[("Root disk<br/>from a container image")]
      end
    end
  end

  net(("Internet"))

  cli -- "exec, stop<br/>(unix socket)" --> daemon
  app -- "any TCP" --> agent
  app --- disk
  agent -- "connect to name:port?<br/>(vsock)" --> daemon
  daemon --> policy
  policy -- "allowed: host resolves and dials" --> net
  policy -- "every attempt" --> log
  app -- "virtiofs" --> vfs
  vfs --> dirs
```

## Documentation

Read it at **<https://bigg01.github.io/boxvm/>**. It is an [mdBook](https://rust-lang.github.io/mdBook/)
in [`docs/`](docs/src/SUMMARY.md); to serve it locally:

```console
$ make docs-serve
```

To see a coding agent use it, run `make example` or read the [Claude Code example](docs/src/example-claude.md).

Start with [Install](docs/src/install.md) and [First sandbox](docs/src/quickstart.md).
Read the [Security model](docs/src/security.md) before you rely on it.

## Development

```console
$ make            # list all targets
$ make install    # build and install to ~/.local/bin
$ make check      # lint, unit tests, tests with real VMs, docs
```

To release, set the version in `Cargo.toml`, `sdk/python/pyproject.toml`,
`sdk/typescript/package.json`, `deploy/k8s.yaml` and `deploy/helm/boxvm/Chart.yaml`,
commit, and push a matching tag:

```console
$ git tag v0.8.0 && git push origin v0.8.0
```

GitHub Actions then runs the checks and publishes the Linux binary, both SDKs and
the container images.

## Buy me a coffee

If boxvm is useful to you, you can [buy me a coffee](https://paypal.me/bigg023) with PayPal.
It is a thank-you and does not buy support.

## License

Free for everyone to use, change and share, including commercially, under
either the [MIT](LICENSE-MIT) or the [Apache 2.0](LICENSE-APACHE) license, as
you prefer.
