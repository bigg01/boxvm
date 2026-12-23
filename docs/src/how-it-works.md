# How it works

```mermaid
flowchart LR
  cli["boxvm CLI"]

  subgraph host["Your machine"]
    daemon["Sandbox daemon<br/>one per sandbox"]
    policy{{"Network policy<br/>allow / deny"}}
    log[("net.log")]
    dirs[("Shared<br/>directories")]

    subgraph jail["bubblewrap jail"]
      vfs["virtiofsd<br/>read-only, hide, protect"]
      subgraph vm["QEMU microVM (KVM)"]
        app["Your command"]
        agent["boxvm agent<br/>DNS and TCP relay, exec"]
        disk[("Root disk<br/>from a container image")]
      end
    end
  end

  net(("Internet"))

  cli -- "exec, stop<br/>(unix socket)" --> daemon
  app -- "any TCP" --> agent
  app --- disk
  agent -- "connect to name:port?<br/>(vsock)" --> daemon
  daemon --> policy
  policy -- "allowed: host resolves and dials" --> net
  policy -- "every attempt" --> log
  app -- "virtiofs" --> vfs
  vfs --> dirs
```

Each running sandbox has one daemon on the host. The daemon starts the VM, is
its only way to the network, and passes your commands to the agent inside it.

QEMU and virtiofsd run in bubblewrap, without network and with access to only
the files they need. A bug in either does not directly expose your account.

## Opening a connection

The VM has no network card. The agent answers DNS itself with made-up
addresses, catches every outgoing TCP connection and asks the host to make it.

```mermaid
sequenceDiagram
  participant P as Program in VM
  participant A as Agent in VM
  participant D as Daemon on host
  participant R as github.com
  P->>A: DNS: github.com?
  A-->>P: 198.18.1.0 (made up, no query leaves the VM)
  P->>A: TCP to 198.18.1.0:443 (redirected by nftables)
  A->>D: connect to github.com:443?
  D->>D: check the name, resolve it, check the address
  alt allowed
    D->>R: dial the checked address
    P->>D: TLS hello
    D->>D: TLS server name must match too
    D->>R: forward
  else denied
    D-->>P: connection closed, attempt logged
  end
```

Even root in the VM can only *ask*. The rules, the name lookup and the
connection are all on the host, so there is nothing in the VM to bypass. DNS
queries never leave the VM either, so they cannot be used to send data out.

## Starting a sandbox

1. podman pulls the image, and boxvm turns it into an ext4 disk. This happens once per image.
2. The sandbox gets a copy-on-write layer on top, so creating one is instant.
3. QEMU boots an Alpine kernel. The first program in the VM is boxvm itself: the same static binary is the CLI, the daemon and the guest's init.
4. The agent grows the disk, mounts shared directories, sets up the network relay and connects back to the host.

The guest always opens the connection to the host, never the other way round.
Other users on your machine therefore cannot connect to a sandbox.
