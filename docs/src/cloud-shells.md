# Cloud shells: AWS, Azure, Google Cloud

Three templates give a cloud administrator a shell like the one in the cloud's own web
console. Yours runs on your machine and is separate from everything else on it. It stops
after [15 idle minutes](config.md#stop-when-idle), keeps its files and login, and starts again
with the next `boxvm shell`.

```console
$ boxvm create shop --profile aws       # or azure, gcp
$ boxvm shell shop
```

In the [web UI](web.md) and the [terminal UI](tui.md), choose the template when you create
a sandbox. Use one sandbox for each customer or environment, and their logins never mix.

![The three shells, with made-up accounts](images/cloud-shells.png)

## The prompt

It answers "where am I?" before you press enter: the account, subscription or project, the
region `◎`, the Kubernetes cluster `⎈`, the git branch `⎇`, how long an AWS login lasts, how
long a slow command took, and the exit code if it failed. It reads only local files, so it
never waits for the cloud.

If a name looks like production, a red **PROD** appears. Commands that delete, stop or
destroy something then ask you to type that name. The words are `prod`, `prd`, `production`
and `live`; to use others, set a pattern in `~/.bashrc`, before its first line:

```sh
CLOUD_PROD='prod|customer-a'
```

This protects from slips of the hand, not from a script or from someone who wants to get
around it. What you may really do is decided by the role you sign in with.

## One command for three clouds

| | |
|---|---|
| `cloud login` | Sign in with a link or a code in the browser of your own machine |
| `cloud whoami` | The account, your identity and the region |
| `cloud use` | Choose the profile, subscription or project from a list |
| `cloud region` | Choose the region from a list |
| `cloud k8s` | Choose a cluster and connect `kubectl` to it |
| `cloud ls` | What exists here. On AWS, only what has or had a tag |
| `cloud cost` | This month by service, as bars. AWS charges $0.01 for it. Google has no command for it, so you get the link |
| `cloud tip` | Something useful |

`cloud use`, `region` and `k8s` also take the name directly.

## Tools

| Template | Tools |
|---|---|
| `aws` | `aws`, `eksctl`, Session Manager plugin |
| `azure` | `az`, `bicep`, `kubelogin` |
| `gcp` | `gcloud`, `bq`, `gsutil`, GKE login plugin |
| all | `kubectl` (`k`), `helm`, `k9s`, OpenTofu (`tofu`, `tf`), `gh`, `git`, `jq`, `yq`, `fzf`, `rg`, `bat`, `tmux`, `python3` |

`ctrl-r` searches the history and `ctrl-t` finds files. The license of the Google Cloud CLI
does not allow it in our image, so the first `gcloud` downloads the official release from
`dl.google.com`.

For system packages, allow the Debian mirror first: `boxvm net shop allow @debian` on your
machine, then `sudo apt update` in the shell.

## Network

A cloud shell reaches its own cloud, GitHub and the registry of OpenTofu, and nothing else.
The likely additions:

- **A Kubernetes cluster with a private address**, or a Google cluster without the
  [DNS-based endpoint](https://cloud.google.com/kubernetes-engine/docs/concepts/network-isolation#dns-based_endpoint): allow its address, such as `boxvm net shop allow 10.0.0.2:443`.
- **Charts and modules** from other hosts: see `boxvm net shop log --denied`.

`gcloud` asks for `metadata.google.internal` and is refused. That is normal outside of Google.

> The presets cover a whole cloud, also the storage of strangers. A program in the sandbox
> could send data to a bucket that is not yours. For untrusted code, use another sandbox
> without a login.

## Your login

It is stored on the disk of the sandbox, not on your machine, and programs in the sandbox
can read it. `boxvm rm shop` deletes it with the sandbox. Prefer short logins and roles
over access keys, and a role that can only read for daily work.

## What we tested

The tools, the start of each sign-in and the network rules, with the real clouds but
without an account. The prompt and the `cloud` commands, with fake accounts and answers. We
have not used them with a real account yet.
