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

`--deny` takes the same rules and always wins over `--allow`. With
`--net allow`, everything public is reachable except what you deny.

> Prefer allow rules. A deny list is easy to get around, for example through a
> proxy on a host you did not think of.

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

## Publish a port

```console
$ boxvm create web -p 8080:80
```

This makes port 80 of the sandbox available at `127.0.0.1:8080`. To accept
connections from other machines, use `-p 0.0.0.0:8080:80`.

## What does not work

Only TCP is supported, plus DNS lookups of addresses. `ping`, UDP and QUIC do
not work. Browsers and HTTP clients fall back from QUIC to TCP by themselves.
Every name appears to resolve inside the sandbox; whether it exists shows when
connecting.
