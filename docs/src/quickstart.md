# First sandbox

Run one command in a new sandbox. The sandbox is deleted afterwards:

```console
$ boxvm run -i alpine:3.22 -- uname -r
6.12.123-0-virt
```

Without a command you get a shell. Without `-i` you get Debian with git and curl.

## Keep a sandbox

Give it a name to keep it:

```console
$ boxvm create dev -i node:24 -a @npm -v ~/code/app
$ boxvm shell dev
$ boxvm exec dev -- npm test
$ boxvm stop dev
$ boxvm rm dev
```

`shell` and `exec` start the sandbox if it is stopped. Its disk survives stops
and restarts, until you delete it.

## Useful commands

| Command | What it does |
|---|---|
| `boxvm ls` | List sandboxes |
| `boxvm net dev` | Show network rules |
| `boxvm net dev log -f` | Watch connection attempts |
| `boxvm cp file.txt dev:/tmp` | Copy into a sandbox; swap the sides to copy out |
| `boxvm inspect dev` | Show the full configuration |
| `boxvm prune` | Delete cached image disks nothing uses |

`boxvm COMMAND --help` lists all options.
