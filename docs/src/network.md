# Control the network

A new sandbox has no network. Allow what it needs with `-a`:

```console
$ boxvm run -a pypi.org:443 -a '*.pythonhosted.org' -i python:3.13
```

## Rules

| Rule | Matches |
|---|---|
| `example.com` | That host, any port |
| `example.com:443` | That host, one port |
| `example.com:8000-8010` | A port range |
| `*.example.com` | All subdomains, but not `example.com` itself |
| `203.0.113.7`, `10.0.0.0/8:22` | An address or network |
| `host.internal:11434` | A service on your own machine's loopback interface |
| `@pypi` | A preset. `boxvm net NAME presets` lists them |
| `*` | Any public host |

Quote rules that contain `*`, or your shell may expand them. You can repeat `-a`,
and later add and remove rules one by one.

### Presets

| Preset | For |
|---|---|
| `@pypi`, `@npm`, `@crates`, `@go`, `@maven` | Packages for Python, Node.js, Rust, Go and Java |
| `@debian`, `@ubuntu`, `@alpine` | System packages |
| `@github`, `@docker` | Code and images |
| `@anthropic`, `@openai` | Claude and OpenAI, including login |
| `@aws`, `@azure`, `@gcp`, `@hetzner` | [Cloud shells](cloud-shells.md): the APIs, logins, registries and storage of a cloud, **of every customer** |
| `@vscode`, `@open-vsx`, `@jetbrains` | [Editor](editors.md) downloads and extensions |

A preset is only a list of hosts. `boxvm net NAME presets` prints it.

### Your own presets

Write them in `~/.config/boxvm/presets.toml`, without the `@`:

```toml
work = ["git.example.com:443", "*.internal.example.com", "10.1.2.3:5432"]
python-work = ["@pypi", "@work"]      # presets can contain other presets
```

Then use them like the others, also in [`boxvm.toml`](config.md#boxvmtoml) and
[profiles](profiles.md):

```console
$ boxvm create dev -a @python-work
$ boxvm net dev allow @work
```

- boxvm replaces your preset with its hosts when you add it, so `boxvm net dev` shows
  the hosts. This also works with `--host` and `--k8s`.
- If you change the file, existing sandboxes keep their rules. Add the preset again to
  allow new hosts, and remove old hosts by name.
- Built-in names are taken. To extend `@pypi`, include it in a preset of your own.

### How a connection is decided

1. Does a deny rule match the name? Refused.
2. Does an allow rule match, or is the default `allow`? If not, refused.
3. Your machine looks up the name. Is the address private, or your own, without a rule for that address? Refused.
4. For TLS, is the server name in the first message also allowed? If not, refused.

`--deny` takes the same rules and always wins over `--allow`. With
`--net allow`, everything public is reachable except what you deny.

> Prefer allow rules. A deny list is easy to get around, for example through a
> proxy on a host you did not think of.

## Find out which rules you need

Start without rules, run the program and read the log:

```console
$ boxvm net dev log -f --denied
2026-12-23T15:20:31Z deny  pypi.org:443  no allow rule matches
2026-12-23T15:20:34Z deny  192.168.1.1:80  192.168.1.1 is a private or host address and has no explicit rule
```

Each line has the time in UTC, the verdict, the destination and the reason. Allow
the hosts you recognize, then try again: many programs contact the next host only
after the first one works. In the [web UI](web.md), a denied connection has an
**Allow** button.

| Reason | What to do |
|---|---|
| `no allow rule matches` | Allow the host, if you want it reachable |
| `matches a deny rule` | Remove the deny rule. An allow rule does not override it |
| `is a private or host address and has no explicit rule` | Allow the address or network, such as `192.168.1.10:443` |
| `host access needs an explicit … rule` | Allow `host.internal:PORT` |
| `TLS server name …` | The program asked one host for another host's site. Allow that name too, if you trust it |
| `DNS: …`, `connect: …` | The rules allow it, but your machine could not reach it |

## Private addresses need their own rule

Your local network, cloud metadata services and your own machine are never
reachable by accident, not even with `--net allow` or `*`. A name that resolves
to a private address is refused too. Add an address or network rule for these.

## Change rules while it runs

```console
$ boxvm net dev allow api.example.com:443
$ boxvm net dev remove @npm
$ boxvm net dev log --denied
```

Changes apply to new connections. Connections that are already open stay open.

## Reach a service on your own machine

`host.internal` is your machine as seen from a sandbox. It reaches services that
listen on `127.0.0.1`, one port per rule:

```console
$ boxvm create dev -a host.internal:8000
$ boxvm exec dev -- curl http://host.internal:8000
```

Do this only for services that you want the code in the sandbox to use. Many local
services have no password.

## Publish a port

```console
$ boxvm create web -p 8080:80
```

This makes port 80 of the sandbox available at `127.0.0.1:8080`. To accept
connections from other machines, use `-p 0.0.0.0:8080:80`.

| Option | Your machine | Sandbox |
|---|---|---|
| `-p 3000` | `127.0.0.1:3000` | 3000 |
| `-p 8080:80` | `127.0.0.1:8080` | 80 |
| `-p 0.0.0.0:8080:80` | Port 8080 on all addresses | 80 |

Publishing needs no network rule: rules are about connections that the sandbox
makes. Two running sandboxes cannot publish the same port of your machine.

## What does not work

Only TCP is supported, plus DNS lookups of addresses. `ping`, UDP and QUIC do
not work. Browsers and HTTP clients fall back from QUIC to TCP by themselves.
boxvm connects directly and does not use `HTTP_PROXY` from your environment.
Every name appears to resolve inside the sandbox; whether it exists shows when
connecting.
