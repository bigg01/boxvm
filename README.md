# boxvm

Local microVM sandboxes for Linux, fully open source and rootless. Every sandbox
is a real VM with its own kernel, and the **host** decides what it can reach.

```console
$ boxvm run -i python:3.13 -a @pypi -v . -- sh -c 'pip install -q requests && python test.py'
```

- No network until you allow a host. Rules apply live, and every attempt is logged.
- Shared directories can be read-only, or have parts hidden or protected.
- Works from the CLI, a web UI, and Claude Code, Codex and OpenCode.
- Runs on your machine or on Kubernetes.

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

The full documentation is an [mdBook](https://rust-lang.github.io/mdBook/) in [`docs/`](docs/src/SUMMARY.md):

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
