# Prepare a VM on Google Cloud

This page creates an Ubuntu VM on Google Compute Engine by hand and lets boxvm run
sandboxes in it. The sandboxes are VMs inside that VM, so it needs *nested virtualization*.

> There is a shorter way: [`boxvm host create -p gcp`](remote.md#create-a-machine) does all
> of this. Use this page if you want your own network, no public address, or an existing VM.

> The commands follow Google's documentation and exist in the current `gcloud`, but we have
> not run them in a real project. The setup inside the VM is tested with Ubuntu 24.04.

**The VM costs money while it runs, and its disk also while it is stopped.**
[Delete it](#stop-or-delete-it) when you no longer need it.

You need a project with billing and the Compute Engine API turned on, and
[`gcloud`](https://cloud.google.com/sdk/docs/install), logged in. The examples use these
values; set your own:

```console
$ gcloud auth login
$ export PROJECT=my-project ZONE=europe-west3-a VM=boxvm-1
$ gcloud config set project $PROJECT
```

## 1. Choose a machine type

| Type | Works |
|---|---|
| Intel, such as `n2` and `n4` | Yes |
| AMD | Only `n4d` |
| `e2` | **No** |
| Arm | **No**, and boxvm needs x86-64 |
| Memory-optimized | Only `m4` and `m4n` |

`n2-standard-2` (2 CPUs, 8 GB) is enough for two or three small sandboxes. Google's
[overview](https://docs.cloud.google.com/compute/docs/instances/nested-virtualization/overview)
has the current list.

An organization can forbid nested virtualization. If you work in one, check both rules; it
must not say `enforce: true`:

```console
$ gcloud org-policies describe compute.managed.disableNestedVirtualization --project=$PROJECT --effective
$ gcloud org-policies describe compute.disableNestedVirtualization --project=$PROJECT --effective
```

## 2. Create the VM

```console
$ gcloud compute instances create $VM --zone=$ZONE \
    --machine-type=n2-standard-2 --enable-nested-virtualization \
    --image-family=ubuntu-2404-lts-amd64 --image-project=ubuntu-os-cloud \
    --boot-disk-size=60GB \
    --no-service-account --no-scopes \
    --metadata=enable-oslogin=FALSE --tags=boxvm
```

| Option | Why |
|---|---|
| `--enable-nested-virtualization` | **Required** |
| `--no-service-account --no-scopes` | The VM gets no access to your project |
| `enable-oslogin=FALSE` | boxvm needs an ordinary Linux user on the VM. OS Login makes users that podman cannot use without extra setup |
| `--tags=boxvm` | Lets firewall rules name this VM |

> A sandbox may reach `169.254.169.254`, Google's metadata server, only with an explicit
> rule. Do not add one.

### Use a VM you already have

Write its settings to a file:

```console
$ gcloud compute instances export $VM --zone=$ZONE --destination=vm.yaml
```

Add these lines to `vm.yaml`, or change them if they exist:

```yaml
advancedMachineFeatures:
  enableNestedVirtualization: true
```

Then apply it. **This restarts the VM:**

```console
$ gcloud compute instances update-from-file $VM --zone=$ZONE --source=vm.yaml \
    --most-disruptive-allowed-action=RESTART
```

## 3. Set up SSH

Choose one of these ways.

### With a public address

```console
$ gcloud compute config-ssh
$ ssh $VM.$ZONE.$PROJECT 'grep -cwE "vmx|svm" /proc/cpuinfo'
2
```

`config-ssh` creates a key if you have none, adds it **to the whole project**, and writes
names such as `boxvm-1.europe-west3-a.my-project` to `~/.ssh/config`. A number other than `0`
means that nested virtualization works.

In the `default` network, SSH is open to the whole internet, with keys only. To allow only
your own address, create your own network without that rule, and then:

```console
$ gcloud compute firewall-rules create boxvm-ssh --network=my-network --direction=INGRESS \
    --action=allow --rules=tcp:22 --source-ranges=203.0.113.7/32 --target-tags=boxvm
```

### Without a public address

Google's Identity-Aware Proxy (IAP) can forward SSH. Add `--no-address` when you create the
VM, and allow only the proxy:

```console
$ gcloud compute firewall-rules create boxvm-iap --direction=INGRESS --action=allow \
    --rules=tcp:22 --source-ranges=35.235.240.0/20 --target-tags=boxvm
```

The VM still has to download packages and images, so it needs Cloud NAT:

```console
$ gcloud compute routers create boxvm-router --network=default --region=europe-west3
$ gcloud compute routers nats create boxvm-nat --router=boxvm-router --region=europe-west3 \
    --auto-allocate-nat-external-ips --nat-all-subnet-ip-ranges
```

Your account needs the role `roles/iap.tunnelResourceAccessor`. Connect once with `gcloud`,
which creates the key and the user:

```console
$ gcloud compute ssh $VM --zone=$ZONE --tunnel-through-iap
```

Then give the VM a name in `~/.ssh/config`, so that boxvm uses the same way:

```text
Host boxvm-1
  User YOUR_USER
  IdentityFile ~/.ssh/google_compute_engine
  ProxyCommand gcloud compute start-iap-tunnel %h %p --listen-on-stdin --project my-project --zone europe-west3-a
```

`YOUR_USER` is what `whoami` prints on the VM. Check it with `ssh boxvm-1` and confirm the
host key.

## 4. Connect boxvm

Use the name from step 3. Your user has `sudo` on the VM, and will run the sandboxes. This
takes a few minutes:

```console
$ boxvm host add gcp $USER@$VM.$ZONE.$PROJECT        # with a public address
$ boxvm host add gcp YOUR_USER@boxvm-1               # through IAP
$ boxvm --host gcp run -i alpine:3.22 -- uname -r
```

To run the sandboxes as a user without `sudo`, which is safer, follow
[the script](prepare-machine.md#2-run-the-script) on the VM and use `--prepared`.

To describe all of this in a file instead, use the [OpenTofu example](opentofu.md).

## Stop or delete it

```console
$ gcloud compute instances stop $VM --zone=$ZONE
$ gcloud compute instances start $VM --zone=$ZONE
```

A public address usually changes after a stop. Update the names, and boxvm finds the VM again:

```console
$ gcloud compute config-ssh --remove && gcloud compute config-ssh
```

`boxvm host rm gcp` only makes boxvm forget the VM. **This deletes it with all its
sandboxes:**

```console
$ gcloud compute instances delete $VM --zone=$ZONE
```

If you made them, also delete what else costs money or stays open:

```console
$ gcloud compute routers delete boxvm-router --region=europe-west3
$ gcloud compute firewall-rules delete boxvm-iap
```

## If it does not work

| Problem | What to do |
|---|---|
| `this machine has no /dev/kvm` | Nested virtualization is off or the type cannot do it: steps 1 and 2 |
| Creating fails because of a constraint | An organization policy forbids it. Ask your administrator |
| The zone has no free machines, or a quota is reached | Try another zone or type |
| `Permission denied (publickey)` | `gcloud compute ssh $VM --zone=$ZONE --dry-run` shows the user and key that Google expects |
| `Host key verification failed` | Connect once with `ssh` and confirm the key |
| SSH does not answer | Check the firewall rule, its `--target-tags` and the network |
| Packages cannot be downloaded | A VM without a public address needs Cloud NAT |

More in [Check the result](prepare-machine.md#check-the-result) and
[Troubleshooting](troubleshooting.md). Sources: Google's pages on
[enabling nested virtualization](https://docs.cloud.google.com/compute/docs/instances/nested-virtualization/enabling),
[its policies](https://docs.cloud.google.com/compute/docs/instances/nested-virtualization/managing-constraint) and
[IAP](https://docs.cloud.google.com/iap/docs/using-tcp-forwarding).
