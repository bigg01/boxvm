# Pi, Hermes Agent and OpenMausBot

Any agent that runs on Linux runs in a sandbox. It can then do what it likes in there, but
it reaches only the hosts you allow and the directories you share. These three have a
ready configuration in `examples/agents/`.

An agent needs a login for its model, and everything in the sandbox can read that login. Use
a key with a spending limit, made only for this.

## Pi

There are two ways to use [Pi](https://pi.dev). They protect different things:

| | Pi runs | Its commands run |
|---|---|---|
| **In a sandbox** | in the sandbox | in the sandbox |
| **With boxvm tools** | on your machine | on your machine, or in a sandbox when it uses the boxvm tools |

**In a sandbox.** Share the project and start Pi in it:

```console
$ boxvm create pi -c examples/agents/pi.toml -v ~/code/app -e ANTHROPIC_API_KEY
$ boxvm exec pi -- npm install -g --ignore-scripts @earendil-works/pi-coding-agent
$ boxvm exec -w ~/code/app pi -- pi
```

Without a key, leave out `-e` and use `/login` in Pi. The login stays on the disk of the
sandbox. For scripts, use `pi -p "..." </dev/null`; without the redirection `pi -p` waits
for more input.

**With boxvm tools.** Pi can use the [MCP server](agents.md#what-an-agent-may-do) of boxvm:

```console
$ pi mcp add boxvm -- boxvm mcp
$ pi mcp list
boxvm: connected, 7 tools (codemode, global)
```

Pi still has its own `bash`, `write` and `edit` tools, which work on your machine. To leave
only reading and the sandbox, start it with `pi --exclude-tools bash,write,edit`.

## Hermes Agent

[Hermes](https://github.com/NousResearch/hermes-agent) runs all the time, answers in chat
apps and does scheduled jobs. Its memory and settings are in `/opt/data` on the disk of
the sandbox.

```console
$ boxvm create hermes -c examples/agents/hermes.toml
$ boxvm exec hermes -- hermes setup          # model, login and chat apps
$ boxvm exec hermes -- hermes                # talk to it here
$ boxvm exec hermes -- sh -c 'setsid nohup hermes gateway run >/opt/data/gateway.log 2>&1 </dev/null &'
```

The last command starts the gateway for the chat apps. Repeat it after the sandbox was
stopped. boxvm does not run the start script of the image, so its dashboard is not started.

Each chat app needs its host. See what is missing, then allow it:

```console
$ boxvm net hermes log --denied
$ boxvm net hermes allow api.telegram.org
```

These refusals are normal: `169.254.169.254` is Hermes looking for a cloud it might run
in, and `hermes-agent.nousresearch.com` and `hermes-assets.nousresearch.com` belong to
its project.

## OpenMausBot

[OpenMausBot](https://github.com/milind-soni/OpenMausBot) gives you a team of bots with a
web page. The bots use Claude Code or Codex, so install one of them too:

```console
$ boxvm create maus -c examples/agents/openmausbot.toml
$ boxvm exec maus -- npm install -g openmausbot @anthropic-ai/claude-code
$ boxvm exec maus -- claude                  # log in, then leave with /exit
$ boxvm exec maus -- sh -c 'setsid nohup openmausbot serve --no-open >/var/log/openmausbot.log 2>&1 </dev/null &'
```

Open <http://127.0.0.1:8799>. Repeat the last command after the sandbox was stopped. Its
data is in `/root/.openmausbot`.

> OpenMausBot treats connections from its own machine as the owner, and through the
> published port you are one. Keep the port on `127.0.0.1`: with `0.0.0.0`, everybody in
> your network would be the owner. For a phone, use its pairing instead.

## What we tested

Installation, start, the network rules, the web page of OpenMausBot and Pi's connection to
`boxvm mcp`. With a made-up key, Pi and Hermes reached the model provider, which refused
it. We have not run them with a real account, nor connected Hermes to a chat app.
