<img src="images/logo.svg" alt="" width="88" height="88">

# boxvm

> **Created 100% with AI, and without support.** All code and documentation in
> this project was made with AI. There is no support, no warranty and no promise
> of fixes or updates. Use it at your own risk, and read the
> [Security model](security.md) first.

boxvm gives you disposable Linux machines on your own computer. Each sandbox is
a small virtual machine with its own kernel, made from any container image. It
starts in about a second and needs no root.

You decide what a sandbox can reach:

- **Network:** nothing, until you allow a host. You can change the rules while it runs, and every attempt is logged.
- **Files:** nothing, until you share a directory. You can make it read-only, hide parts of it or protect parts of it.
- **Resources:** CPU, memory and disk are capped.

```console
$ boxvm run -i python:3.13 -a @pypi -v . -- sh -c 'pip install -q requests && python test.py'
```

Use it from the command line, from a [web UI](web.md), from
[coding agents](agents.md), from [Python and TypeScript](sdk.md), on [remote machines](remote.md), or on [Kubernetes](kubernetes.md).

## Buy me a coffee

If boxvm is useful to you, you can [buy me a coffee](https://paypal.me/bigg023) with PayPal.
It is a thank-you and does not buy support.
