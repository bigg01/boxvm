# CI/CD

Run build and test steps in sandboxes when they execute code you do not fully trust,
such as new dependencies or someone's pull request. The sandboxes run on a
[remote machine](remote.md) or a [Kubernetes cluster](kubernetes.md), not on the CI
runner. The runner needs no KVM and no special rights, so any CI system works.

```mermaid
flowchart LR
  R[CI runner] -- "SSH or kubectl:<br>source in, results out" --> M
  subgraph M[Your machine or cluster]
    S[Sandbox per job]
  end
  S -- "only allowed hosts" --> N[(npm, PyPI, …)]
```

## 1. Prepare a machine

Do this once, from your own computer:

```console
$ boxvm host add ci root@203.0.113.7
$ ssh-keygen -t ed25519 -N '' -C ci -f ci-key
$ ssh root@203.0.113.7 'cat >> ~boxvm/.ssh/authorized_keys' < ci-key.pub
$ ssh-keyscan -t ed25519 203.0.113.7
```

`host add` as root creates the user `boxvm`, which has no root rights. The CI system
gets a key for that user only. The last command prints the machine's host key; compare
it with the machine before you trust it.

To prepare the machine with a script or by hand instead, see
[Prepare a remote machine](prepare-machine.md).

Store two secrets in your CI system: the content of `ci-key`, and the line that
`ssh-keyscan` printed. Then delete `ci-key` from your computer.

## 2. Add the job

The job creates a sandbox, sends the source, downloads the dependencies, cuts the
network, tests, and fetches the result. This is a GitHub Actions workflow:

```yaml
name: Test
on: push

permissions:
  contents: read

jobs:
  test:
    runs-on: ubuntu-latest
    timeout-minutes: 15
    env:
      MACHINE: boxvm@203.0.113.7
    steps:
      - uses: actions/checkout@v7
        with: { persist-credentials: false }

      - name: Set up SSH
        env:
          KEY: ${{ secrets.BOXVM_SSH_KEY }}
          KNOWN_HOSTS: ${{ secrets.BOXVM_KNOWN_HOSTS }}
        run: |
          install -d -m 700 ~/.ssh
          (umask 077; echo "$KEY" > ~/.ssh/id_ed25519)
          echo "$KNOWN_HOSTS" >> ~/.ssh/known_hosts

      - name: Test in a sandbox
        shell: bash
        run: |
          set -euo pipefail
          box() { ssh "$MACHINE" .local/bin/boxvm "$(printf '%q ' "$@")"; }
          name=ci-$GITHUB_RUN_ID-$GITHUB_RUN_ATTEMPT
          trap 'box rm -f "$name"' EXIT

          box create "$name" --no-config -i node:24 -a @npm
          git archive HEAD | box exec "$name" -- sh -c 'mkdir /work && tar -x -C /work'
          box exec "$name" -w /work -- npm ci
          box net "$name" remove @npm
          box exec "$name" -w /work -- npm test

          mkdir out
          box exec "$name" -- tar -c -C /work dist | tar -x -C out
```

A failing command in the sandbox fails the job with the same exit code. 125 means that
boxvm itself failed, and 255 often that SSH could not connect. To see what the code
tried to reach, add `box net "$name" log --denied`.

If one workflow run has several such jobs, add something unique to `name` for each.

### Other CI systems

The last step is plain Bash with `ssh`, `git` and `tar`, so it should work in GitLab CI,
Jenkins or Forgejo too, with the same two secrets. We have not tested those.

1. Save the step as a file in your repository, for example `ci/sandbox.sh`.
2. Build `name` from the system's job number, such as `ci-$CI_JOB_ID`.
3. Run it with `bash ci/sandbox.sh </dev/null`.

> Do not paste the commands into the job directly. If the CI system feeds the job to
> the shell through standard input, `ssh` swallows the lines after it. The tests are
> then skipped and the job still succeeds.

## Use Kubernetes instead

Install `boxvm` and `kubectl` on the runner, give it a kubeconfig, and replace one line
of the script. The rest stays the same:

```bash
box() { boxvm --k8s "$@"; }
```

[Prepare the cluster](kubernetes.md) first. Whoever can create pods in the `boxvm`
namespace can take over its nodes, so use a cluster or nodes just for this.

## Keep it safe

- **Protect the key.** It gives a shell as `boxvm` on the machine, and with it every sandbox there. Use a machine that has no other purpose. Anyone who can change the workflow can read the key.
- **Pull requests from forks** get no secrets from GitHub, so this job cannot run for them. Do not switch to `pull_request_target` to get around that and then run the pull request's own scripts on the runner.
- **The sandbox gets no variables of the job.** Pass one with `box exec -e NAME=VALUE`, only to the command that needs it.
- **Deploy in a separate job** that holds those credentials. The result was made by untrusted code, so do not run it in that job.

## Clean up

If a runner is killed, its sandbox stays. It stops by itself when it is
[idle](config.md#stop-when-idle), but keeps its disk. List and delete such sandboxes
from your own computer:

```console
$ boxvm --host ci ls
$ boxvm --host ci rm -f ci-1234-1
```

After you update boxvm, run `boxvm host setup ci` to update it on the machine.
