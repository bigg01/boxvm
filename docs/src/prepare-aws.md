# Prepare a VM on AWS

This page creates an Ubuntu instance on Amazon EC2 by hand and lets boxvm run sandboxes in
it. The sandboxes are VMs inside that VM, so it needs *nested virtualization*.

> There is a shorter way: [`boxvm host create -p aws`](remote.md#create-a-machine) does all
> of this. Use this page if you want your own network, no public address, or an existing
> instance.

> The commands follow Amazon's documentation and are checked with its command line tool, but
> we have not run them in a real account. The setup inside the VM is tested with Ubuntu 24.04.

**The instance costs money while it runs, and its disk also while it is stopped.**
[Delete it](#stop-or-delete-it) when you no longer need it.

You need [`aws`](https://docs.aws.amazon.com/cli/latest/userguide/getting-started-install.html),
logged in, and a public SSH key. If your version does not know `NestedVirtualization`,
update it. The examples use the default network (VPC) and these values; set your own:

```console
$ export AWS_DEFAULT_REGION=eu-central-1 TYPE=m8i.large
$ aws sts get-caller-identity
```

## 1. Choose an instance type

Virtual instances of these families can run VMs. Others, such as `t3` and all AMD and
Graviton types, cannot:

| For | Families |
|---|---|
| General use | `m8i`, `m8i-flex`, `m8id`, `m7i`, `m7i-flex` |
| Much CPU | `c8i`, `c8i-flex`, `c8id`, `c7i`, `c7i-flex` |
| Much memory | `r8i`, `r8i-flex`, `r8id`, `r7i`, `r7iz`, `x8i` |
| Fast local disks | `i7i`, `i7ie` |

Bare metal instances work too, but cost much more. `m8i.large` (2 CPUs, 8 GB) is enough for
two or three small sandboxes. This prints what your region offers:

```console
$ aws ec2 describe-instance-types \
    --filters Name=processor-info.supported-features,Values=nested-virtualization \
    --query 'InstanceTypes[].InstanceType' --output text | tr '\t' '\n' | sort
```

## 2. Create a key and a firewall

Give Amazon your **public** key:

```console
$ aws ec2 import-key-pair --key-name boxvm --public-key-material fileb://$HOME/.ssh/id_ed25519.pub
```

Allow SSH from your current address only:

```console
$ SG=$(aws ec2 create-security-group --group-name boxvm --description "SSH for boxvm" \
    --query GroupId --output text)
$ aws ec2 authorize-security-group-ingress --group-id $SG --protocol tcp --port 22 \
    --cidr $(curl -s https://checkip.amazonaws.com)/32
```

## 3. Create the instance

```console
$ ID=$(aws ec2 run-instances --instance-type $TYPE --cpu-options NestedVirtualization=enabled \
    --image-id resolve:ssm:/aws/service/canonical/ubuntu/server/24.04/stable/current/amd64/hvm/ebs-gp3/ami-id \
    --key-name boxvm --security-group-ids $SG --associate-public-ip-address \
    --metadata-options HttpTokens=required \
    --block-device-mappings 'DeviceName=/dev/sda1,Ebs={VolumeSize=60,VolumeType=gp3,Encrypted=true}' \
    --tag-specifications 'ResourceType=instance,Tags=[{Key=Name,Value=boxvm}]' \
    --query 'Instances[0].InstanceId' --output text)
$ aws ec2 wait instance-running --instance-ids $ID
$ aws ec2 describe-instances --instance-ids $ID \
    --query 'Reservations[0].Instances[0].PublicIpAddress' --output text
203.0.113.7
```

| Option | Why |
|---|---|
| `NestedVirtualization=enabled` | **Required** |
| `HttpTokens=required` | Makes the metadata service harder to misuse |
| No `--iam-instance-profile` | The instance gets no access to your account |

> A sandbox may reach `169.254.169.254`, the metadata service, only with an explicit rule.
> Do not add one.

### Use an instance you already have

Its type must be in the list above. Stop it, and look up its CPU settings:

```console
$ aws ec2 stop-instances --instance-ids $ID
$ aws ec2 wait instance-stopped --instance-ids $ID
$ aws ec2 describe-instances --instance-ids $ID --query 'Reservations[0].Instances[0].CpuOptions'
```

Use the same numbers here, then start it:

```console
$ aws ec2 modify-instance-cpu-options --instance-id $ID --core-count 1 --threads-per-core 2 \
    --nested-virtualization enabled
$ aws ec2 start-instances --instance-ids $ID
```

## 4. Set up SSH

Give the instance a name in `~/.ssh/config`. Its address changes when you stop it, and then
you only have to change it here:

```text
Host boxvm-aws
  HostName 203.0.113.7
  User ubuntu
  IdentityFile ~/.ssh/id_ed25519
```

Connect once and confirm the host key. A number other than `0` means that nested
virtualization works:

```console
$ ssh boxvm-aws 'grep -cwE "vmx|svm" /proc/cpuinfo'
2
```

To compare the host key first, wait a few minutes and look for `SSH HOST KEY FINGERPRINTS` in:

```console
$ aws ec2 get-console-output --instance-id $ID --latest --output text
```

### Without a public address

With Session Manager, no port has to be open. The instance needs a role with the policy
`AmazonSSMManagedInstanceCore` and a way to the internet, such as a NAT gateway. You need the
[Session Manager plugin](https://docs.aws.amazon.com/systems-manager/latest/userguide/session-manager-working-with-install-plugin.html).
Then use the instance's id instead of an address:

```text
Host boxvm-aws
  HostName i-0123456789abcdef0
  User ubuntu
  IdentityFile ~/.ssh/id_ed25519
  ProxyCommand sh -c "aws ssm start-session --target %h --document-name AWS-StartSSHSession --parameters 'portNumber=%p'"
```

Here the instance does have a role. Its login is at the metadata service, which is one more
reason not to open that to a sandbox.

## 5. Connect boxvm

This takes a few minutes:

```console
$ boxvm host add aws ubuntu@boxvm-aws
$ boxvm --host aws run -i alpine:3.22 -- uname -r
```

The user `ubuntu` has `sudo` and will run the sandboxes. To use one without `sudo`, which is
safer, follow [the script](prepare-machine.md#2-run-the-script) on the VM and use `--prepared`.

To describe all of this in a file instead, use the [OpenTofu example](opentofu.md).

## Stop or delete it

```console
$ aws ec2 stop-instances --instance-ids $ID
$ aws ec2 start-instances --instance-ids $ID
```

After a start, put the new address into `~/.ssh/config`. An Elastic IP address stays the same,
but costs money also while the instance is stopped.

`boxvm host rm aws` only makes boxvm forget the instance. **This deletes it with all its
sandboxes:**

```console
$ aws ec2 terminate-instances --instance-ids $ID
$ aws ec2 wait instance-terminated --instance-ids $ID
$ aws ec2 delete-security-group --group-id $SG
$ aws ec2 delete-key-pair --key-name boxvm
```

In a new terminal, `ID` and `SG` are empty. Find them with:

```console
$ aws ec2 describe-instances --filters Name=tag:Name,Values=boxvm \
    --query 'Reservations[].Instances[].[InstanceId,State.Name,SecurityGroups[0].GroupId]' --output text
```

## If it does not work

| Problem | What to do |
|---|---|
| `this machine has no /dev/kvm` | Nested virtualization is off or the type cannot do it: steps 1 and 3 |
| `VcpuLimitExceeded` | Ask for a higher limit under **Service Quotas**, or choose a smaller type |
| `InsufficientInstanceCapacity` | Try another availability zone or type |
| `No default VPC` | Add `--vpc-id` when you create the security group, and `--subnet-id` for the instance |
| SSH does not answer | Your own address may have changed: add it with `authorize-security-group-ingress` |
| `Permission denied (publickey)` | The user is `ubuntu`, and the key must be the one from step 2 |
| `Host key verification failed` | Connect once with `ssh` and confirm the key. After a new address, `ssh` asks again |

More in [Check the result](prepare-machine.md#check-the-result) and
[Troubleshooting](troubleshooting.md). Sources: Amazon's pages on
[nested virtualization](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/amazon-ec2-nested-virtualization.html) and
[SSH through Session Manager](https://docs.aws.amazon.com/systems-manager/latest/userguide/session-manager-getting-started-enable-ssh-connections.html),
and Ubuntu's on [finding images](https://ubuntu.com/aws/docs/aws-how-to/instances/find-ubuntu-images/).
