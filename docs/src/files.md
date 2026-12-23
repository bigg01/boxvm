# Share files

A sandbox sees none of your files until you share a directory:

```console
$ boxvm run -v .                    # current directory, at the same path
$ boxvm run -v ~/data:/data:ro      # read-only, at another path
```

| Option | On your machine | In the sandbox |
|---|---|---|
| `-v .` | Current directory | The same path |
| `-v ~/code/app:/work` | `~/code/app` | `/work` |
| `-v ~/data:/data:ro` | `~/data` | `/data`, read-only |

You can share up to 16 directories, but no single files. Shares are fixed when you
create the sandbox.

The first shared directory becomes the working directory. Files a sandbox
creates belong to you, whichever user created them.

> Share the project, not your home directory. A sandbox that sees `~` also sees your
> SSH keys, browser profiles and tokens.

## Which way to use

| You want | Use |
|---|---|
| To edit on your machine and run in the sandbox | `-v .` |
| To let code read a project but never change it | `-v .:/src:ro` |
| To give away one file, or fetch a result | `boxvm cp` |
| Code you do not trust to work freely | `boxvm cp` into the sandbox, then review what you copy out |
| Files only the sandbox needs, such as caches and databases | Its own disk, outside shared directories |

The last row is also about speed. The sandbox's own disk is faster than a shared
directory, which matters for `node_modules`, build output and databases. In our test,
writing, reading and deleting 3000 small files took 0.1 seconds there and 1.8 seconds in
a shared directory.

## Hide and protect

```console
$ boxvm run -v . --hide .env --hide secrets --protect .git/hooks --protect .git/config
```

- `--hide` makes a file or directory look empty.
- `--protect` makes it read-only.

The host enforces both, so root in the sandbox cannot undo them. The paths must
exist when the sandbox starts.

> A writable share lets the sandbox change files that you may later run, such as
> build scripts, git hooks and editor settings. Protect `.git/hooks` and
> `.git/config` when you share a repository with code you do not trust, and
> review changes before you run them.

A program in the sandbox then sees this:

```console
$ boxvm run -v .:/w --hide .env --protect .git/hooks -- sh -c 'cat /w/.env; touch /w/.git/hooks/x'
touch: cannot touch '/w/.git/hooks/x': Read-only file system
```

The [profiles](profiles.md) hide and protect the usual files for you, if they exist.

## Copy instead

`boxvm cp` copies without sharing anything. The second argument is the directory
to copy into:

```console
$ boxvm cp ./project dev:/work
$ boxvm cp dev:/work/project/out ./results
```

This gives `/work/project` in the sandbox and `./results/out` on your machine. The
sandbox needs `tar`, which almost every image has.
