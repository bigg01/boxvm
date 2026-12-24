# Everyday tasks

Short recipes. Each one works by itself. They use images from Docker Hub; any
other registry works too.

## Try a script you do not trust

Copy it in instead of sharing a directory, and give it no network:

```console
$ boxvm create check
$ boxvm cp ./install.sh check:/tmp
$ boxvm exec check -- bash /tmp/install.sh
$ boxvm net check log
$ boxvm rm -f check
```

The log lists every host the script wanted to reach. If it needs one of them,
allow that host and run it again.

## Run a project's tests in a clean environment

```console
$ boxvm run -i node:24 -a @npm -v .:/src:ro -- sh -c 'cp -r /src /work && cd /work && npm ci && npm test'
```

The project is shared read-only and copied inside the VM, so the tests cannot
change your files.

## Test with several versions

```console
$ for v in 3.11 3.12 3.13; do
>   boxvm run -i python:$v -v .:/src:ro -- python /src/main.py || echo "failed on $v"
> done
```

## Develop a web application

Publish the port of the development server with `-p HOST:SANDBOX`:

```console
$ boxvm create web -i node:24 -a @npm -v . -p 3000:3000
$ boxvm exec web -- npm run dev -- --host 0.0.0.0
```

Open `http://127.0.0.1:3000`. A server that listens only on `127.0.0.1` in the
sandbox works too. The port is reachable only from your machine; see
[Publish a port](network.md#publish-a-port) to change that.

## Run a server in the background

A command started with `exec` ends with it. Use `setsid` and send the output to a
file to leave a program running:

```console
$ boxvm exec web -- sh -c 'setsid npm start >/var/log/app.log 2>&1 </dev/null &'
$ boxvm exec web -- tail -f /var/log/app.log
```

It runs until the sandbox stops, and does not start again by itself. A sandbox
[stops when it is idle](config.md#stop-when-idle); for a server, set
`boxvm idle web never`.

## Run a database

boxvm ignores the entrypoint of an image, so start it yourself:

```console
$ boxvm create db -i postgres:17 -p 5432:5432 -e POSTGRES_PASSWORD=example --idle-timeout never
$ boxvm exec db -- sh -c 'setsid docker-entrypoint.sh postgres >/var/log/pg.log 2>&1 </dev/null &'
$ psql -h 127.0.0.1 -U postgres
```

The data is on the sandbox's disk and survives `stop`. After a restart, run the
second command again. To find the entrypoint of another image:

```console
$ podman image inspect -f '{{.Config.Entrypoint}} {{.Config.Cmd}}' redis:8
```

## Connect one sandbox to another

Sandboxes cannot reach each other directly. Publish a port of the first one, then
allow the second one to use it through your machine:

```console
$ boxvm create app -i python:3.13 -a host.internal:5432
$ boxvm exec app -- python -c 'import socket; socket.create_connection(("host.internal", 5432)); print("connected")'
connected
```

The same works for a service that runs on your machine, such as a local model
server: `-a host.internal:11434`.

## Start with a git repository

```console
$ boxvm create app --clone owner/repo               # on GitHub
$ boxvm create app --clone https://gitlab.com/group/project --branch v2 --depth 1
$ boxvm shell app                                   # opens in /work/project
```

`boxvm run` takes the same options, to try something and throw it away:

```console
$ boxvm run -i node:24 -a @npm --clone owner/repo -- sh -c 'npm ci && npm test'
```

- git runs in the sandbox, so nothing from the repository reaches your machine.
- The host of the repository is allowed, and stays allowed. To close it again:
  `boxvm net app remove github.com:443`. Submodules and large files (LFS) may need more hosts.
- The image needs git. The default image has it, and so do `node:24`, `python:3.13` and
  `golang:1`, but not their `slim` and `alpine` variants.
- If cloning fails, the sandbox is deleted again.

The web UI has fields for the repository and branch, and in the terminal UI you type the
options after the name.

## Create the same sandbox again

```console
$ boxvm export app > app.toml
$ boxvm create app2 -c app.toml
```

In the web UI, press **Export** next to **Settings**, and choose the file as **Settings file**
for a new sandbox. The file is a normal [`boxvm.toml`](config.md#boxvmtoml), so you can edit it
or put it in a project.

It has the image, size, network rules, shared directories, ports and git repository, but not
the disk: installed programs and files are not copied. Variables you set with `-e` are only
named, because their values are often secret; `--with-env` includes them.

## Export the connection log

```console
$ boxvm net app log --json > connections.jsonl
```

The web UI has it as **CSV**, for a spreadsheet, and as **JSON**.

## Work with a private repository

Clone it on your machine and share the directory. The sandbox can then work on the
code without ever seeing your SSH key or token:

```console
$ git clone git@github.com:you/private.git && cd private
$ boxvm create private -v . --protect .git/hooks --protect .git/config
```

Commit in the sandbox or on your machine, and push from your machine.

## Give it a secret

`-e NAME` copies a variable from your shell, so the value is not in your shell history:

```console
$ boxvm exec dev -e API_KEY -- ./deploy-test.sh
```

With `exec`, only that command gets it. With `create`, it is stored with the
sandbox and every program in it can read it. Use a key with few rights, and allow
only the hosts that need it.

## Install system packages

The package mirrors are not reachable by default either:

```console
$ boxvm net dev allow @debian          # or @ubuntu, @alpine
$ boxvm exec dev -- sh -c 'apt-get update && apt-get install -y jq'
$ boxvm net dev remove @debian
```

To have them in every new sandbox, build an image:

```console
$ printf 'FROM python:3.13\nRUN apt-get update && apt-get install -y jq\n' | podman build -t my-python -
$ boxvm run -i localhost/my-python -- jq --version
```

## Run containers in a sandbox

Each sandbox has its own kernel, so container tools work inside it:

```console
$ boxvm create ctr -i alpine:3.22 -a @alpine -a @docker
$ boxvm exec ctr -- apk add -q podman
$ boxvm exec ctr -- podman run --rm --network host alpine:3.22 echo nested
nested
```

We tested only `--network host`.

## Save and restore files

To save the whole disk, use a [snapshot](manage.md#snapshots-and-copies).

`exec` passes standard input and output through, so `tar` makes a good backup:

```console
$ boxvm exec dev -- tar -C /root -cz . > backup.tar.gz
$ boxvm exec dev2 -- tar -C /root -xz < backup.tar.gz
```

## Use it in a script

```bash
#!/usr/bin/env bash
set -euo pipefail
name=ci-$$
trap 'boxvm rm -f "$name"' EXIT
boxvm create "$name" --no-config -i python:3.13 -a @pypi -v .:/src:ro
boxvm exec "$name" -- pip install -q -r /src/requirements.txt
boxvm net "$name" remove @pypi          # the tests run without network
boxvm exec "$name" -- python -m pytest -p no:cacheprovider /src   # /src is read-only
```

`--no-config` ignores a `boxvm.toml` in the current directory. `boxvm ls --json`
and `boxvm net NAME log --json` are easier to parse than the tables. For
programs, use the [Python or TypeScript SDK](sdk.md).
