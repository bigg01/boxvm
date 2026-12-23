# Cloud shells: AWS, Azure, Google Cloud, Hetzner

Four templates give a cloud administrator a shell like the one in the cloud's own web
console. Yours runs on your machine and is separate from everything else on it. It stops
after [15 idle minutes](config.md#stop-when-idle), keeps its files and login, and starts again
with the next `boxvm shell`.

```console
$ boxvm create shop --profile aws       # or azure, gcp, hetzner
$ boxvm shell shop
```

In the [web UI](web.md) and the [terminal UI](tui.md), choose the template when you create
a sandbox. Use one sandbox for each customer or environment, and their logins never mix.

The pictures show the web UI with made-up accounts.

**AWS**, in production. Deleting a bucket asks for the name of the account first:

![The AWS shell in the web UI: account, cost by service, and a refused deletion in production](images/cloud-aws.png)

**Azure**, with the resources and the cost of a subscription:

![The Azure shell in the web UI: subscription, resources and cost by service](images/cloud-azure.png)

**Google Cloud**, choosing a Kubernetes cluster:

![The Google Cloud shell in the web UI: project, resources and a list of clusters](images/cloud-gcp.png)

**Hetzner Cloud**, with what a month costs:

![The Hetzner shell in the web UI: project, resources and cost](images/cloud-hetzner.png)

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

## One command for every cloud

| | |
|---|---|
| `cloud login` | Sign in with a link or a code in the browser of your own machine |
| `cloud whoami` | The account, your identity and the region |
| `cloud use` | Choose the profile, subscription or project from a list |
| `cloud region` | Choose the region from a list |
| `cloud k8s` | Choose a cluster and connect `kubectl` to it |
| `cloud ls` | What exists here. On AWS, only what has or had a tag |
| `cloud cost` | This month by service, as bars. AWS charges $0.01 for it. Google has no command for it, so you get the link. Hetzner: a full month of what exists now |
| `cloud tip` | Something useful |

On Hetzner some things differ:

- `cloud login` asks for an [API token](https://docs.hetzner.com/cloud/api/getting-started/generating-api-token/), which belongs to one project. Read access is enough to look around.
- `cloud region` sets where `hcloud server`, `volume`, `load-balancer` and `primary-ip create` put new things, unless you say `--location`.
- `cloud k8s` is for servers with [k3s](https://k3s.io), because Hetzner has no Kubernetes service. It copies the access file over SSH.
- To reach a server at all, allow its address: `boxvm net shop allow 203.0.113.7:22`, and `:6443` for `kubectl`.

`cloud use`, `region` and `k8s` also take the name directly.

## Tab completes

| Type, then tab | You get |
|---|---|
| `aws ec2 des`, `az group `, `gcloud comp`, `hcloud server ` | Commands and options of the cloud's CLI. `gcloud`, `bq` and `gsutil` know only their first word until they are installed |
| `kubectl`, `k`, `helm`, `tofu`, `tf`, `gh`, `git`, `yq`, `k9s`, `eksctl`, `kubelogin`, `bicep` | Their commands, and for `kubectl` also the names in the cluster |
| `cloud use `, `cloud region `, `cloud k8s ` | Your accounts, regions and clusters |

Upper and lower case do not matter, and `shift-tab` walks through the list. Names in the
cloud need a login and take a moment.

## Edit files

`fresh FILE`, or `e FILE`, opens [Fresh](https://getfresh.dev), an editor written in Rust with
menus, mouse support and the usual keys: `ctrl-s` saves, `ctrl-q` quits. `kubectl edit` and
`git commit` use it too. For another one, put `export EDITOR=nano` in `~/.bashrc`.

Fresh normally looks for updates once a day and sends anonymous usage data with that. In
these images both are off.

## Tools

| Template | Tools |
|---|---|
| `aws` | `aws`, `eksctl`, Session Manager plugin |
| `azure` | `az`, `bicep`, `kubelogin` |
| `gcp` | `gcloud`, `bq`, `gsutil`, GKE login plugin |
| `hetzner` | `hcloud`, and `rclone` for Object Storage and Storage Boxes |
| all | `kubectl` (`k`), `helm`, `k9s`, OpenTofu (`tofu`, `tf`), `gh`, `git`, `jq`, `yq`, `fzf`, `rg`, `bat`, `tmux`, `fresh`, `nano`, `python3` |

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
without an account. The prompt and the `cloud` commands, with fake accounts and answers; for Hetzner,
with the real `hcloud` and a made-up API. We
have not used them with a real account yet.
