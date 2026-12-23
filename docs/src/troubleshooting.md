# Troubleshooting

**A download fails or a connection is reset.** The rules probably deny it:

```console
$ boxvm net NAME log --denied
```

**`opening /dev/kvm` or `/dev/vhost-vsock` fails.** Join the `kvm` group and log in
again. If `/dev/kvm` does not exist, turn on virtualization in the firmware. If
`/dev/vhost-vsock` does not exist, run `sudo modprobe vhost_vsock`.

**The sandbox does not start.** The error includes the last console output. For
more, see `boxvm console NAME` and `~/.local/share/boxvm/sandboxes/NAME/daemon.log`.

**`the image needs a disk of at least …`.** Create the sandbox with a larger `--disk`.

**A program cannot find files that were just changed on the host.** Shared
directories cache for about a second.

**`--hide` or `--protect` fails to start.** The path must exist on the host.
