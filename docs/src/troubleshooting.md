# Troubleshooting

Three commands answer most questions:

```console
$ boxvm net NAME log --denied      # was a connection refused?
$ boxvm console NAME               # what did the VM say?
$ boxvm inspect NAME               # how is it really set up?
```

If a sandbox does not start, also look at
`~/.local/share/boxvm/sandboxes/NAME/daemon.log`.

## Starting

**`opening /dev/kvm` or `opening /dev/vhost-vsock` fails.** Check both devices:

```console
$ ls -l /dev/kvm /dev/vhost-vsock
$ id -nG | grep -w kvm
```

- *Permission denied:* run `sudo usermod -aG kvm $USER`, then log out and in again.
- *No `/dev/kvm`:* turn on virtualization (VT-x or AMD-V) in the firmware. In a cloud VM you need nested virtualization.
- *No `/dev/vhost-vsock`:* run `sudo modprobe vhost_vsock`. To load it at every start: `echo vhost_vsock | sudo tee /etc/modules-load.d/boxvm.conf`.

**`unexpected argument '--translate-uid'`.** Your virtiofsd is older than 1.13, as on
Ubuntu 24.04. Sandboxes work, but not with shared directories.

**bubblewrap reports `Operation not permitted` or `setting up uid map`.** The system
blocks unprivileged user namespaces. On Ubuntu:

```console
$ sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0
```

This lifts a protection for all programs, and lasts until the next restart.

**`publishing port …: Address in use`.** Another program or sandbox uses that port.
Find it with `ss -ltnp`, or publish another one.

**`the image needs a disk of at least …`.** Create the sandbox with a larger `--disk`.

**`could not pull image`.** The line above it has podman's reason. Check the name with
`podman pull IMAGE`. For a private registry, run `podman login` first.

**`Disk quota exceeded` or `No space left on device`.** See
[Free disk space](manage.md#free-disk-space).

**`resolving …: No such file or directory`.** A path after `-v`, `--hide` or `--protect`
does not exist on your machine.

## Network

**A download fails, a connection is reset, or a package is "not found".** The rules
probably refuse it. Programs often report this badly:

| Program | Says |
|---|---|
| `pip` | `No matching distribution found` |
| `curl` with HTTPS | `TLS connect error … unexpected eof` |
| `curl` with HTTP | `Empty reply from server` |
| `wget` in Alpine | `error getting response` |

[Find out which rules you need](network.md#find-out-which-rules-you-need).

**`ping` does not work, even with `--net allow`.** Only TCP is supported. Use
`curl -v https://HOST` to test a connection.

**A name resolves to `198.18.…`.** That is normal. The sandbox gets made-up addresses,
and your machine looks up the real one when connecting.

**It works on my machine, but the log says `DNS:` or `connect:`.** The rules allow the
connection, but it failed. If your network needs an HTTP proxy, boxvm does not use it.

**A published port does not answer.** Is the program running, and on that port?

```console
$ boxvm exec NAME -- sh -c 'curl -sv http://127.0.0.1:PORT'
```

If this works and the published port does not, compare it with the `ports` in
`boxvm inspect NAME`.

## Files

**Changes on my machine show up late.** Shared directories cache for about a second.

**File watching does not notice changes.** Changes made on your machine cause no
events in the sandbox, although their content arrives. Turn on polling in your tool, for example
`CHOKIDAR_USEPOLLING=true` for many Node.js tools.

**`Read-only file system`.** The path is protected, or the share has `:ro`. Profiles
protect `.git/hooks`, `.vscode` and similar files.

**`only directories can be mounted`.** Share its directory, or copy the file with `boxvm cp`.

**Installing dependencies is slow.** Put them on the sandbox's own disk instead of a
shared directory; see [Share files](files.md#which-way-to-use).

## Running programs

**`cannot run "…": No such file or directory`.** The program is not in the image, or
you used shell syntax without a shell. Use `sh -c`:

```console
$ boxvm exec dev -- sh -c 'cd /work && make | tee build.log'
```

**A program ends without a message, or with code 137.** It may have run out of memory.
Look for `Out of memory` in `boxvm console NAME`, and create the sandbox with more `-m`.

**The server or database of the image does not run.** boxvm ignores the entrypoint. See
[Run a database](tasks.md#run-a-database).

**A background program is gone.** The sandbox was stopped, perhaps because it was
[idle](config.md#stop-when-idle). For a server, use `boxvm idle NAME never`.

## Kubernetes and remote machines

**`no route to host` or `Unable to connect to the server`.** kubectl cannot reach the
cluster. Test it without boxvm: `kubectl get nodes`.

**My sandbox is missing from the list.** Each place has its own list. Compare
`boxvm ls`, `boxvm --host NAME ls` and `boxvm --k8s ls`, and check whether `BOXVM_HOST`
or `BOXVM_K8S` is set.

## Report a problem

There is no support, but [issues](https://github.com/bigg01/boxvm/issues) are open.
Include `boxvm --version`, your distribution, the command and its full output.
**Remove secrets first:** `boxvm inspect` and `sandbox.json` contain the variables
you set with `-e`.
