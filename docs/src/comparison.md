# Compared with other tools

Many tools can isolate code you do not trust. This page helps you pick one, also
when that is not boxvm. It is based on the documentation of each project in
December 2026, not on tests of our own. These projects change quickly, so
follow the links before you decide.

## Which one to use

| You want | Consider |
|---|---|
| Local VMs on Linux with no network by default, or the same on your own Kubernetes cluster | boxvm |
| Local VMs on macOS or Windows | [Docker Sandboxes](https://docs.docker.com/ai/sandboxes/), [microsandbox](https://github.com/superradcompany/microsandbox) |
| API keys that the sandbox can use but not read | Docker Sandboxes, microsandbox, E2B, Azure Sandboxes |
| To snapshot or fork a running sandbox | microsandbox, [E2B](https://github.com/e2b-dev/runtime), Azure Sandboxes |
| A hosted service, so you run nothing yourself | E2B, Docker Sandboxes, [Daytona](https://www.daytona.io/docs/) |
| A hosted service inside your Azure network, with Entra identities | [Azure Container Apps Sandboxes](https://sandboxes.azure.com/docs/sandboxes) |
| To restrict one command, without a VM or image | [sandbox-runtime](https://github.com/anthropics/sandbox-runtime) |
| A long-lived Linux VM for development | [Lima](https://lima-vm.io) |
| Stronger isolation for pods you already have | [gVisor](https://gvisor.dev), [Kata Containers](https://katacontainers.io) |

## Sandboxes for agents and untrusted code

| | boxvm | Docker Sandboxes | microsandbox | E2B | Azure Sandboxes | sandbox-runtime |
|---|---|---|---|---|---|---|
| Isolation | VM (QEMU) | VM | VM (libkrun) | VM (Firecracker) | VM | Host kernel, restricted process |
| Runs on | Linux x86-64 | Linux, macOS, Windows, Docker's cloud | Linux, macOS, Windows, their cloud | Their cloud, or Linux with KVM | Azure only | Linux, macOS, Windows |
| Network by default | None | A preset you choose; "Balanced" allows common development hosts | Public internet | Public internet | Public internet | None |
| Rules by host name | Yes | Yes | Yes | Yes | Yes | Yes |
| Your files by default | None | Current directory, writable | None | None, it is remote | None, it is remote | All readable, none writable |
| Keeps API keys out of the sandbox | No | Yes | Yes | Yes | Yes | Yes, with its experimental TLS termination |
| Fork a running sandbox | No, only a stopped one | Not documented | Yes | Yes | Yes, from a snapshot | Does not apply |
| Account needed | No | Yes | No, for local use | Yes, for the cloud | Yes, an Azure subscription | No |
| License | MIT or Apache 2.0 | Proprietary | Apache 2.0 | Apache 2.0 | Proprietary service | Apache 2.0 |

Azure Sandboxes is short for Azure Container Apps Sandboxes. Azure also has
[dynamic sessions](https://learn.microsoft.com/azure/container-apps/sessions),
which run short pieces of code in a managed pool. Those block outgoing traffic
by default, but the setting is only on or off, without rules per host.

Daytona is not in the table because its open-source repository has been
[archived](https://github.com/daytonaio/daytona) since development moved to a
private codebase in June 2026. The hosted service continues.

## Building blocks

These solve a different part of the problem, and some can be combined.

- **Docker or Podman containers** share the host kernel, so a kernel bug can be
  enough to escape. They start faster and need no KVM. boxvm uses the same images.
- **gVisor** runs containers on a kernel written in Go, which handles their
  system calls instead of the host kernel. It does not need KVM.
- **Kata Containers** runs each pod in a VM through a Kubernetes runtime class. It
  fits into an existing cluster better than boxvm does. See
  [below](#why-not-kata-containers).
- **[Agent Sandbox](https://github.com/kubernetes-sigs/agent-sandbox)** manages
  long-lived sandbox pods on Kubernetes and leaves the isolation to gVisor or Kata.
- **Firecracker** is only the virtual machine monitor. You add images,
  networking, file sharing and an API yourself, or use E2B.
- **Lima** gives you a general-purpose VM. By default it mounts your home
  directory read-only and has network access, so change both for untrusted code.

## Why not Kata Containers?

Both put your code in a VM with its own kernel. Kata is a container runtime, so
network rules and tools for agents come from elsewhere. boxvm includes them.

| | boxvm | Kata Containers |
|---|---|---|
| Runs on | One x86-64 Linux machine, or Kubernetes | Mainly Kubernetes, also Docker and containerd; several CPU architectures |
| Root on the host | Not needed locally | Needed. The VM itself can run as an unprivileged user |
| Network | No network card. The host opens each connection after checking the rules | A network card on the pod network, open unless you limit it |
| Rules by host name | Built in | [Not in Kubernetes network policies](https://kubernetes.io/docs/concepts/services-networking/network-policies/). Some network plugins add them, such as [Cilium](https://docs.cilium.io/en/stable/security/dns/) |
| Log of blocked connections | Built in | Depends on the network plugin |
| Agent tools | CLI, web UI, MCP server, SDKs | None. Agent Sandbox adds SDKs |
| Sandbox pods on Kubernetes | Privileged | Ordinary pods |

**Use Kata** if you run a cluster, can install a runtime on its nodes, and want
VM isolation for ordinary pods. It is much more mature, and with Agent Sandbox
and a network plugin that knows host names it covers much of what boxvm does.

**Use boxvm** on your own machine, without root, or if you want the same
commands and host name rules there and on Kubernetes.

## Where boxvm is weaker

- It was created entirely with AI, is new and has not been audited. See the
  [Security model](security.md).
- It comes without support or a promise of updates.
- It runs only on x86-64 Linux with KVM. [WSL 2](install.md#windows-wsl-2) is untested.
- Only TCP works, not UDP, QUIC or `ping`.
- Its snapshots and copies are of the disk, not of a running sandbox, and it starts in about a second. microsandbox
  advertises less than 100 ms, and E2B resumes from a snapshot instead of booting.
- Secrets you pass with `-e` can be read by everything in the sandbox.
- On Kubernetes its pods are privileged. Kata and gVisor do not need that for your pods.
- There is no hosted version.
