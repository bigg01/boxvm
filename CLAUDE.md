# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

boxvm runs disposable Linux microVMs (QEMU/KVM) from container images, with network and filesystem policy enforced on the host. It works without root, locally or on Kubernetes.

## Commands

`make help` lists all targets.

```sh
make build                          # static musl release binary; tests/*.sh use this one, not a debug build
make check                          # lint, unit, e2e and docs in parallel
make lint                           # clippy, warnings are errors
cargo test policy::                 # one module's unit tests, or give a test name
cargo build --release && tests/e2e.sh net mcp    # only some scenarios: basic files net life mcp web
make test-sdk PYTHON=/path/to/venv/bin/python    # both SDKs against real VMs
make test-examples                  # or: tests/examples.sh go java
make test-k8s                       # installs into the CURRENT kubectl context; use a test cluster
```

- `tests/*.sh` do not build anything, so rebuild first or they test the old binary.
- e2e needs KVM, `/dev/vhost-vsock`, podman and internet access. Scenarios run in parallel and must stay independent.
- One Python SDK test: `cd sdk/python && python -m unittest tests.test_sdk.SdkTest.test_run`. One TypeScript test: `cd sdk/typescript && npx tsc && node --test --test-name-pattern=timeout "test/*.test.js"`. Both use the `boxvm` in `PATH`; put `target/x86_64-unknown-linux-musl/release` first. Adapter tests in Python are skipped if the framework is not installed.
- `make example` and `make ask` start real Claude Code sessions on the user's account.
- CI runs lint, unit, e2e, SDK tests and the image build, but not the example or Kubernetes tests.

## Architecture

One static binary plays every role: CLI, per-sandbox host daemon (`__daemon`), guest init and agent (when it is PID 1 as `/init`), web server (`serve`), MCP server (`mcp`), and the entry point of Kubernetes pods. It therefore has to stay fully static, and a change in `src/agent/` or `src/proto.rs` affects both sides of the VM boundary.

**Process model.** `boxvm start` spawns a daemon (`daemon.rs`) that owns QEMU and virtiofsd, both jailed in bubblewrap without network (`vmm.rs`). The CLI (`client.rs`) talks to it over a unix socket. The guest opens every vsock connection to the host and never listens.

**Network.** The guest has no network card. `agent/net.rs` answers DNS with made-up 198.18.x.x addresses, redirects outgoing TCP with nftables, and asks the daemon to connect by name. The daemon checks `policy.rs`, resolves, dials and verifies the TLS server name. Rules are read again for each connection, so changes apply at once.

**Disks and shares.** `setup.rs` turns a podman image into an ext4 base, and each sandbox gets a qcow2 overlay. `:ro`, `--hide` and `--protect` are bind mounts in virtiofsd's jail, not guest mount options.

**Programmatic access.** `serve.rs` (web UI, HTTP API) and `mcp.rs` go through `ops.rs`, which runs the CLI as a subprocess. That is what makes local and Kubernetes behave the same, so a new operation belongs in the CLI first. Both SDKs in `sdk/` are clients of the HTTP API; by default they start a private `boxvm serve --until-stdin-closes`.

**Kubernetes.** `k8s.rs` shells out to `kubectl`. A sandbox is a Secret (its definition), a PVC (its disk) and one privileged pod that runs the same daemon. An init container made from the user's image exports its root filesystem.

`docs/src/how-it-works.md` and `docs/src/security.md` have diagrams and the threat model.

## Rules that keep it secure

- The guest is untrusted, including its root and kernel. Policy decisions are made only on the host; treat everything the agent sends as hostile input.
- The MCP client is untrusted too: a model may only use directories, hosts and sandboxes the user approved with `boxvm mcp` flags, and must not be able to widen them. SDK tools for models likewise cannot create sandboxes or change rules.
- Private and local addresses need an explicit rule, even with `--net allow`.
- Every API call needs the token, also on localhost.

## Keep in step

- Files in `web/` and `assets/logo.svg` are embedded with `include_str!` and routed by hand in `serve.rs`: a new file needs a route, and a new top-level directory needs a `COPY` in `deploy/Containerfile`. The logo is copied to `docs/theme/favicon.svg` and `docs/src/images/logo.svg`.
- The two SDKs have the same API and the same tools; change both, and `docs/src/sdk.md`.
- `docs/src/examples.md` includes code by `ANCHOR` comments in the examples.
- Plugin versions in `plugins/boxvm/.claude-plugin` and `.codex-plugin` match each other, independent of `Cargo.toml`. The release tag must match `Cargo.toml` and both SDKs, and `deploy/k8s.yaml` names the image version twice.
