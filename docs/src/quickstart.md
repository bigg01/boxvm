# First sandbox

This page takes about ten minutes. You run a command in a throwaway VM, then keep
a sandbox for a small Python project, see a connection being refused, allow it,
and clean up. You need a working [installation](install.md).

## 1. Run one command

```console
$ boxvm run -i alpine:3.22 -- uname -r
6.12.123-0-virt
```

That is not your kernel. boxvm turned the container image `alpine:3.22` into a
disk, started a virtual machine from it, ran `uname -r` there and deleted the VM.
The first run downloads a kernel and the image; later ones start in about a second.

The `--` separates the options of boxvm from your command. The exit code of your
command becomes the exit code of `boxvm`, so this works in scripts.

## 2. Look around

Without a command you get a shell, and without `-i` you get Debian with git and curl:

```console
$ boxvm run
root@tmp-4e32b:/# curl https://example.com
curl: (35) TLS connect error: error:0A000126:SSL routines::unexpected eof while reading
root@tmp-4e32b:/# exit
```

You are root, but only in the VM. It has no network and sees none of your files,
because you have not allowed any. When you leave the shell, the sandbox is deleted.

## 3. Keep a sandbox for a project

Make a small project:

```console
$ mkdir hello && cd hello
$ echo 'print("hello from", __import__("platform").node())' > main.py
```

Then create a sandbox with a name, a Python image and this directory:

```console
$ boxvm create dev -i python:3.13 -v .
$ boxvm exec dev -- python main.py
hello from dev
```

- `create` only defines the sandbox. `exec` starts it, and so does `boxvm shell dev`.
- `-v .` shares the current directory. It appears at the same path in the sandbox and
  is where commands run. Edit files with your usual editor; both sides see the changes.

## 4. See a connection being refused

Try to install a package:

```console
$ boxvm exec dev -- pip install requests
ERROR: No matching distribution found for requests
```

The message is misleading, as it often is when a program has no network. The log
shows what really happened:

```console
$ boxvm net dev log --denied
2026-12-23T15:20:31Z deny  pypi.org:443  no allow rule matches
```

## 5. Allow what it needs

`@pypi` is a preset for the hosts of the Python package index:

```console
$ boxvm net dev allow @pypi
$ boxvm exec dev -- pip install -q requests
$ boxvm net dev log --last 2
2026-12-23T15:20:32Z allow pypi.org:443  2a04:4e42::223
2026-12-23T15:20:32Z allow files.pythonhosted.org:443  2a04:4e42::223
```

The rule applied at once, without a restart. Everything else is still refused. Next
time, allow it when you create the sandbox: `boxvm create dev -a @pypi ...`.

## 6. Stop, continue, delete

```console
$ boxvm stop dev
$ boxvm exec dev -- python -c 'import requests; print(requests.__version__)'
2.34.2
$ boxvm rm -f dev
```

The installed package survived the stop, because the sandbox has its own disk.
`rm` deletes that disk. It does not touch `hello/`, which belongs to you.

## Where to go next

| You want to | Read |
|---|---|
| Do something specific, such as run a database or a web server | [Everyday tasks](tasks.md) |
| Let Claude Code work in a sandbox | `boxvm claude`, see [Permission profiles](profiles.md#claude-code) |
| Open a project in VS Code | [Editors](editors.md) |
| Not type the options each time | [`boxvm.toml`](config.md#boxvmtoml) and [profiles](profiles.md) |
| Click instead of type | [Web UI](web.md) or [terminal UI](tui.md) |
| Know what boxvm protects you from | [Security model](security.md) |
| Look up an option | [Command reference](cli.md) |
