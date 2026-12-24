# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

boxvm runs disposable Linux microVMs (QEMU/KVM) from container images, with network and filesystem policy enforced on the host. It works without root, locally or on Kubernetes.

## Commands

`make help` lists all targets.

```sh
make build                          # static musl release binary; tests/*.sh use this one, not a debug build
make check                          # lint, unit, e2e, cloud plugins and docs in parallel
make lint                           # clippy, warnings are errors
cargo test policy::                 # one module's unit tests, or give a test name
cargo build --release && tests/e2e.sh net mcp    # only some scenarios: basic files net life mcp web split code profile claude idle clone export all mcps copy set jobs watch
make test-sdk PYTHON=/path/to/venv/bin/python    # both SDKs against real VMs
make test-examples                  # or: tests/examples.sh go java
make test-remote                    # remote machines, in a nested VM; tests/remote.sh providers needs no VM
make test-k8s                       # installs into the CURRENT kubectl context; use a test cluster
```

- `tests/*.sh` do not build anything, so rebuild first or they test the old binary.
- e2e needs KVM, `/dev/vhost-vsock`, podman and internet access. Scenarios run in parallel and must stay independent.
- One Python SDK test: `cd sdk/python && python -m unittest tests.test_sdk.SdkTest.test_run`. One TypeScript test: `cd sdk/typescript && npx tsc && node --test --test-name-pattern=timeout "test/*.test.js"`. Both use the `boxvm` in `PATH`; put `target/x86_64-unknown-linux-musl/release` first. Adapter tests in Python are skipped if the framework is not installed.
- `make example` and `make ask` start real Claude Code sessions on the user's account.
- CI runs lint, unit, e2e, cloud plugin tests, SDK tests and the image build, but not the example or Kubernetes tests.

## Architecture

One static binary plays every role: CLI, per-sandbox host daemon (`__daemon`), guest init and agent (when it is PID 1 as `/init`), web server (`serve`), MCP server (`mcp`), and the entry point of Kubernetes pods. It therefore has to stay fully static, and a change in `src/agent/` or `src/proto.rs` affects both sides of the VM boundary.

**Process model.** `boxvm start` spawns a daemon (`daemon.rs`) that owns QEMU and virtiofsd, both jailed in bubblewrap without network (`vmm.rs`). The CLI (`client.rs`) talks to it over a unix socket. The guest opens every vsock connection to the host and never listens.

**Network.** The guest has no network card. `agent/net.rs` answers DNS with made-up 198.18.x.x addresses, redirects outgoing TCP with nftables, and asks the daemon to connect by name. The daemon checks `policy.rs`, resolves, dials and verifies the TLS server name. Rules are read again for each connection, so changes apply at once.

**MCP plugins.** `gateway.rs` answers `mcp.internal` for the guest: it checks the tool against the user's plugin file, adds the login and calls the real server. Not to be confused with `mcp.rs`, which offers sandboxes to an agent on the host. Your own network presets (`preset.rs`) are replaced by their hosts in the CLI, so daemons elsewhere never need the file.

**Disks and shares.** `setup.rs` turns a podman image into an ext4 base, and each sandbox gets a qcow2 overlay. `:ro`, `--hide` and `--protect` are bind mounts in virtiofsd's jail, not guest mount options.

**Programmatic access.** `serve.rs` (web UI, HTTP API) and `mcp.rs` go through `ops.rs`, which runs the CLI as a subprocess. That is what makes local and Kubernetes behave the same, so a new operation belongs in the CLI first. Both SDKs in `sdk/` are clients of the HTTP API; by default they start a private `boxvm serve --until-stdin-closes`.

**Copies and jobs.** `manage.rs` has `fork`, `snapshot`, `rename`, `set` and `jobs`. Disks are copied as files while holding the lock of the daemon, never opened by a tool on the host outside of a jail. Restoring brings back the disk and never the settings, or removed rules would return. A job is a session that the daemon itself holds (`start_job` in `daemon.rs`), with its output in `jobs/` on the host.

**Warnings.** `watch.rs` has the limits and `boxvm watch`; the daemon feeds it with refused connections, refused tools and usage, and stops the sandbox if `stop_on_alert` is set. Only measure on the host, and escape names from the guest.

**Editors.** `code.rs` installs sshd in the guest and writes an ssh config whose ProxyCommand is the hidden `boxvm __ssh`, so no port is opened. In a cluster that command runs inside the pod, so the runner image must be as new as the CLI. Under WSL it also writes the Windows-side config. `tui.rs` runs the CLI for everything, like `ops.rs`.

The editor plugins in `plugins/vscode` (plain JavaScript, no build step) and `plugins/jetbrains` (Java) only run the CLI and read `ls --json`, `profile ls` and the last two lines of `code --editor none`. The path of the program is a setting that neither a project nor a remote window can change. `make test-editors` tests both.

**Settings.** `define()` in `main.rs` layers profile (`profile.rs`, `profiles/*.toml`), then `boxvm.toml` or a converted `devcontainer.json`, then options.

**Remote machines.** `place.rs` is the choice between Kubernetes and a machine; both offer the same operations. `host.rs` runs `boxvm` on the machine over SSH (`__create` and `__list` are its hidden helpers), so both sides must be the same version. `providers/*.sh` create machines with the cloud's own CLI; the comments at their top are parsed for the CLI, web and TUI forms. A provider must clean up when `create` fails and must check in `delete` that the machine is ours.

**Kubernetes.** `k8s.rs` shells out to `kubectl`. A sandbox is a Secret (its definition), a PVC (its disk) and one privileged pod that runs the same daemon. An init container made from the user's image exports its root filesystem.

`docs/src/how-it-works.md` and `docs/src/security.md` have diagrams and the threat model.

## Rules that keep it secure

- The guest is untrusted, including its root and kernel. Policy decisions are made only on the host; treat everything the agent sends as hostile input.
- The MCP client is untrusted too: a model may only use directories, hosts and sandboxes the user approved with `boxvm mcp` flags, and must not be able to widen them. Remote machines and providers are never exposed to it. SDK tools for models likewise cannot create sandboxes or change rules.
- Private and local addresses need an explicit rule, even with `--net allow`.
- Files that come with a project (`devcontainer.json`) must not run anything on the host or read its environment.
- Logins of MCP plugins never enter the guest, a log or an error message, and a project cannot turn plugins on. `~/.config/boxvm` is never visible in a sandbox.
- Every API call needs the token, also on localhost.

## Keep in step

- Files in `web/`, `profiles/`, `providers/` and `assets/logo.svg` are embedded with `include_str!`. A new file in `web/` needs a route in `serve.rs`, and a new top-level directory needs a `COPY` in `deploy/Containerfile`. `assets/prepare-host.sh` is embedded too, and `docs/src/prepare-machine.md` shows it. The logo is copied to `docs/theme/favicon.svg` and `docs/src/images/logo.svg`.
- `deploy/k8s.yaml` and the chart in `deploy/helm/boxvm` must render the same objects; `make helm` checks it. `appVersion` follows `Cargo.toml`.
- `deploy/cloud` builds the images of the `aws`, `azure`, `gcp` and `hetzner` profiles; run `make image-cloud && tests/cloud.sh` after a change. Its prompt must never put text from files or git into `PS1` directly, because bash would run `$(...)` in it. The gcloud CLI is not in the image, for its license.
- `deploy/browser` is the image of the `browser` profile; `make image-browser && tests/browser.sh`. With `screen = true`, the web UI runs `boxvm-screen` in the guest and shows its VNC with `web/vendor/novnc.js` (noVNC `core/rfb.js`, bundled by esbuild as an ES module). Never give the guest access to the clipboard without a click.
- The two SDKs have the same API and the same tools; change both, and `docs/src/sdk.md`.
- `docs/src/examples.md` includes code by `ANCHOR` comments in the examples.
- `nameFor` and `validName` in both editor plugins repeat `name_for` and `valid_name`. Their versions are their own.
- Plugin versions in `plugins/boxvm/.claude-plugin` and `.codex-plugin` match each other, independent of `Cargo.toml`. The release tag must match `Cargo.toml` and both SDKs, and `deploy/k8s.yaml` names the image version twice.
