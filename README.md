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

Local microVM sandboxes for Linux, fully open source and rootless. Every sandbox
is a real VM with its own kernel, and the **host** decides what it can reach.

```console
$ boxvm run -i python:3.13 -a @pypi -v . -- sh -c 'pip install -q requests && python test.py'
```

- No network until you allow a host. Rules apply live, and every attempt is logged.
- Shared directories can be read-only, or have parts hidden or protected.
- Works from the CLI, a web UI, and Claude Code, Codex and OpenCode.
- [Python and TypeScript SDKs](docs/src/sdk.md) for agent frameworks.
- Runs on your machine or on Kubernetes.

![The web UI after a sandbox tried to reach containerize.ch, which a rule blocks](docs/src/images/web-ui-blocked.png)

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

To release, set the version in `Cargo.toml`, `sdk/python/pyproject.toml` and
`sdk/typescript/package.json`, commit, and push a matching tag:

```console
$ git tag v0.1.0 && git push origin v0.1.0
```

GitHub Actions then runs the checks and publishes the Linux binary, both SDKs and
the container image.

## Buy me a coffee

If boxvm is useful to you, you can [buy me a coffee](https://paypal.me/bigg023) with PayPal.
It is a thank-you and does not buy support.

## License

Free for everyone to use, change and share, including commercially, under
either the [MIT](LICENSE-MIT) or the [Apache 2.0](LICENSE-APACHE) license, as
you prefer.
