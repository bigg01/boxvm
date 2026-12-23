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

New here? [Install](install.md) it, then follow [First sandbox](quickstart.md). For
recipes, see [Everyday tasks](tasks.md).

## See and control everything

**The [web UI](web.md)** has a terminal for each sandbox, its connections as they happen, and
a button to allow what was refused. Start it with `boxvm serve`.

[![Claude Code in a sandbox in the web UI, next to its rules and connections](images/web-ui-claude.png)](web.md)

**The [terminal UI](tui.md)** does the same without a browser, also over SSH. Start it with
`boxvm tui`.

[![The terminal UI: sandboxes, rules and connections](images/tui.png)](tui.md)

## Start from a template

A [profile](profiles.md) is a ready-made set of tools and permissions. Choose one in either
UI, or with `--profile`:

<div class="shots">
<figure><a href="profiles.html#claude-code"><img src="images/web-ui-claude.png" alt="Claude Code in a sandbox"></a><figcaption><b>claude</b>: Claude Code, limited to one directory and the hosts it needs. <code>boxvm claude</code></figcaption></figure>
<figure><a href="browser.html"><img src="images/browser.png" alt="Chromium in a sandbox, in the web UI"></a><figcaption><b>browser</b>: Chromium for links you do not trust. It opens only sites you allow.</figcaption></figure>
<figure><a href="cloud-shells.html"><img src="images/cloud-aws.png" alt="The AWS shell"></a><figcaption><b>aws</b>, <b>azure</b>, <b>gcp</b>, <b>hetzner</b>: a cloud shell that asks before it deletes in production.</figcaption></figure>
<figure><a href="cloud-shells.html"><img src="images/cloud-gcp.png" alt="The Google Cloud shell with a list of clusters"></a><figcaption>Each cloud has its own tools, colors and tab completion.</figcaption></figure>
</div>

There are more for [Python, Node, Go, Java and Rust](profiles.md), for work without any
network, and you can [write your own](profiles.md#add-your-own).

## What people use it for

- **Coding agents.** Let Claude Code or another agent work without watching every command.
- **Code from others.** Try a package, a pull request or an install script.
- **Clean environments.** Test on a fresh system, or on several versions at once.
- **Services for development.** Run a database without installing it.

## Terms

| Term | Meaning |
|---|---|
| Sandbox | One virtual machine with a name, a disk and rules |
| Image | The container image a sandbox starts from |
| Rule | A host that a sandbox may or may not connect to |
| Preset | A named list of hosts, such as `@pypi` |
| Profile, template | Saved settings and permissions, such as `python` or `claude` |
| Share | A directory of yours that a sandbox can see |
| Host | Your machine, or a [remote machine](remote.md) that runs sandboxes |

Use it from the command line, from a [web UI](web.md), from
[coding agents](agents.md), from [Python and TypeScript](sdk.md), on [remote machines](remote.md), or on [Kubernetes](kubernetes.md).

## Buy me a coffee

If boxvm is useful to you, you can [buy me a coffee](https://paypal.me/bigg023) with PayPal.
It is a thank-you and does not buy support.
