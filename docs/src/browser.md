# A browser in a sandbox

The `browser` template runs Chromium in a sandbox and shows it in the [web UI](web.md). Open
a link you do not trust, or look at a web application that runs in the sandbox.

```console
$ boxvm create surf --profile browser
$ boxvm serve
```

Open `surf` in the web UI and press **Start**. You can also create it there, with the
template `browser`.

![Chromium in a sandbox, shown in the web UI next to its allowed and refused connections](images/browser.png)

## Allow a site

At first it reaches nothing. Type an address, press **Allow** next to it under
**Connections**, and load the page again. Pages often need more hosts, for pictures, scripts
or a redirect. They appear in the same list.

To open every public site instead, choose **Allow public hosts** under **Network**, or create
the sandbox with `--net allow`. Your own network stays out of reach.

## Copy and paste

Text goes between your machine and the sandbox only when you press a button:

- **Paste** types the text of your clipboard into the sandbox.
- **Copy** puts what you last copied in the sandbox on your clipboard.

A page in the sandbox can neither read nor change your clipboard. **Paste** needs a page on
`localhost` or with HTTPS.

## Good to know

- Tabs and logins stay on the disk of the sandbox until you delete it.
- To open an address from your machine: `boxvm exec surf -- browse https://example.com`.
- Downloads are in `/home/web/Downloads`. Get one with `boxvm cp surf:/home/web/Downloads/file .`
- There is no sound, and no graphics card, so videos and 3D are slow.
- Keys such as `ctrl-w` go to your own browser. Close a tab in the sandbox with the mouse.
- While the browser is on your screen, the sandbox counts as busy and does not
  [stop when idle](config.md#stop-when-idle).
- Chromium's sign-in, sync, and usage reports are off.

## How it works

No port is open, in the sandbox or on your machine. The web UI runs the command
`boxvm-screen` in the sandbox and speaks VNC over its input and output, with the same token
as everything else. That is why it also works with [remote machines](remote.md) and
[Kubernetes](kubernetes.md).

Your own image can do the same: add a command `boxvm-screen` that connects its input and
output to a VNC server, and put `screen = true` in a [profile](profiles.md) or in
[`boxvm.toml`](config.md#boxvmtoml).
