# CI/CD

Run a build or test step in a sandbox when it executes code you do not fully trust,
such as new dependencies or a contributor's pull request. The step then reaches only
the hosts you allow, and does not see the runner's files, variables or tokens.

A command's exit code becomes the exit code of `boxvm`, so a failing test fails the job.
Exit code 125 means that boxvm itself failed.

## What the runner needs

| Your runner | How |
|---|---|
| GitHub's hosted Linux runner | It has KVM. Use the workflow below |
| Your own machine or VM with KVM | [Install](install.md) boxvm once for the runner's user |
| No KVM | Run the sandboxes [on Kubernetes](#runners-without-kvm) or a [remote machine](remote.md) |

## GitHub Actions

```yaml
name: Test
on: pull_request

permissions:
  contents: read

jobs:
  test:
    runs-on: ubuntu-26.04 # 24.04 cannot share directories
    timeout-minutes: 15
    env:
      BOXVM_VERSION: 0.4.0
    steps:
      - uses: actions/checkout@v7
        with: { persist-credentials: false } # keeps the token out of .git/config

      - name: Install boxvm
        env: { GH_TOKEN: "${{ github.token }}" }
        run: |
          sudo apt-get update -q
          sudo apt-get install -qy --no-install-recommends \
            qemu-system-x86 qemu-utils virtiofsd bubblewrap podman uidmap e2fsprogs
          sudo modprobe vhost_vsock || {
            sudo apt-get install -qy "linux-modules-extra-$(uname -r)"
            sudo modprobe vhost_vsock
          }
          sudo chmod 666 /dev/kvm /dev/vhost-vsock
          sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0
          cd "$RUNNER_TEMP"
          gh release download "v$BOXVM_VERSION" -R bigg01/boxvm -p '*linux-x86_64.tar.gz' -p SHA256SUMS
          sha256sum -c --ignore-missing SHA256SUMS
          tar xzf boxvm-*-linux-x86_64.tar.gz
          sudo install -m755 boxvm-*-linux-x86_64/boxvm /usr/local/bin/boxvm

      - name: Test in a sandbox
        run: |
          boxvm run --no-config -i node:24 -a @npm -v .:/src:ro -- \
            sh -c 'cp -r /src /work && cd /work && npm ci && npm test'
```

The `chmod` and `sysctl` lines loosen the runner's protection. That is fine on a
hosted runner, which is deleted after the job. Do not copy them to your own machine;
follow [Install](install.md) there.

`--no-config` matters for pull requests: without it, a `boxvm.toml` in the pull
request could choose its own network rules and shared directories.

## Download first, then test without network

With a name, the sandbox stays for several steps, and you can remove a rule in between:

```bash
#!/usr/bin/env bash
set -euo pipefail
name=ci-$$
trap 'boxvm rm -f "$name"' EXIT
boxvm create "$name" --no-config -i node:24 -a @npm -v .:/src:ro
boxvm exec "$name" -- sh -c 'cp -r /src /work && cd /work && npm ci'
boxvm net "$name" remove @npm
boxvm exec "$name" -w /work -- npm test
boxvm cp "$name:/work/dist" ./out          # fetch a result
boxvm net "$name" log --denied             # what it tried to reach
```

## Secrets and deployment

- The sandbox gets no variables of the job. Pass one with `-e NAME`, only to the command that needs it.
- Keep deployment outside the sandbox: build in it, copy the result out, and deploy in a separate job that holds the credentials. The result is still made by untrusted code, so do not run it there.
- Treat files that come out of the sandbox as untrusted, and do not save them to a cache that trusted jobs use.

## GitLab, Jenkins, Forgejo and others

Any runner works if it executes commands directly on a Linux machine with KVM, for
example GitLab's shell executor. Install boxvm for the user the runner runs as, then:

```yaml
# .gitlab-ci.yml
test:
  tags: [kvm]
  script:
    - boxvm run --no-config -i node:24 -a @npm -v .:/src:ro -- sh -c 'cp -r /src /work && cd /work && npm ci && npm test'
```

We have not tested GitLab, Jenkins or Forgejo. A runner that puts each job in a
container needs access to `/dev/kvm` and `/dev/vhost-vsock`, and nested user namespaces.

If a job is killed on a machine you keep, its sandbox may remain. It stops when
it is [idle](config.md#stop-when-idle) if it has a name; delete it with `boxvm rm -f`.

## Runners without KVM

boxvm can start the VMs in a [Kubernetes cluster](kubernetes.md) instead. The runner
needs only the `boxvm` binary, `kubectl` and access to the cluster. Its directories
cannot be shared, so send the files:

```bash
export BOXVM_K8S=true
name=ci-$$
trap 'boxvm rm -f "$name"' EXIT
boxvm create "$name" --no-config -i node:24 -a @npm
git archive HEAD | boxvm exec "$name" -- sh -c 'mkdir /work && tar -x -C /work'
boxvm exec "$name" -w /work -- sh -c 'npm ci && npm test'
```

With `BOXVM_HOST=NAME` instead, the same script uses a [remote machine](remote.md).
