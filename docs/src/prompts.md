# Skills and example prompts

The [plugin](agents.md) comes with two skills. A skill is a set of instructions
that the agent loads when it fits the task.

| Skill | What it is for |
|---|---|
| `boxvm` | How to use sandboxes well. The agent loads it by itself |
| `build-in-sandbox` | Write code, test it in a sandbox, fix it until it works, and report honestly |

In Claude Code, you can also start a skill yourself:

```text
/boxvm:build-in-sandbox a command-line tool that turns titles into URL slugs, with tests
```

If you installed the plugin before a skill was added, update it and start a new session:

```console
$ claude plugin marketplace update boxvm
$ claude plugin update boxvm@boxvm
```

## Prompts to copy

The first three were tried with Claude Code and worked as described.

### Build something new

```text
/boxvm:build-in-sandbox a Python function and command-line tool `slugify` that
turns titles into URL slugs, with tests. Put it in this project.
```

Claude writes the code into your project but runs it only in the VM. At the end
it lists what it did not verify.

### Inspect a package before you install it

```text
Install the npm package esbuild in a boxvm sandbox, without mounting anything.
Which install scripts does it run, which hosts did it contact, and what did it
leave on disk? Show the evidence.
```

The network log comes from the host, so the package cannot hide a connection
attempt.

### Check several versions

```text
Does loader.py in this project import on Python 3.9, 3.11 and 3.13? Check each
version in its own boxvm sandbox, with the project mounted read-only. Give me a
table with the exact errors.
```

The three sandboxes run at the same time, and none can change your project.

### More ideas

```text
Run this project's test suite in a clean boxvm sandbox and tell me which
dependencies or setup steps our README does not mention.
```

```text
Reproduce the bug in this issue in a boxvm sandbox without network. Do not fix
it yet. Give me the smallest script that shows it.
```

```text
Try upgrading our dependencies in a boxvm sandbox on a copy of the project. Run
the tests and tell me which upgrades break something.
```

## Write your own

A good prompt says:

- **Where to run:** "in a boxvm sandbox". In a normal session Claude also has your shell, so add "do not run it on my machine" if that matters.
- **What to share:** nothing, the project read-only, or the project writable.
- **What it may reach:** no network, or a preset such as `@pypi`.
- **What counts as proof:** the test output, the network log or an example run.

## Try a prompt from the command line

```console
$ make ask PROMPT="Which glibc version does debian:trixie have? Check in a boxvm sandbox."
```

This starts Claude Code with the skills and the boxvm tools, but without your
shell, files or other MCP servers. It uses your account.

## Add a skill

Create `plugins/boxvm/skills/NAME/SKILL.md`:

```markdown
---
name: NAME
description: What it does, and when the agent should use it.
---

Instructions for the agent.
```

Claude Code and Codex both read it from there. Raise `version` in both
`plugin.json` files so that installed copies get the update. For reference, this
is `build-in-sandbox`:

```markdown
{{#include ../../plugins/boxvm/skills/build-in-sandbox/SKILL.md}}
```
