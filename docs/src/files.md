# Share files

A sandbox sees none of your files until you share a directory:

```console
$ boxvm run -v .                    # current directory, at the same path
$ boxvm run -v ~/data:/data:ro      # read-only, at another path
```

The first shared directory becomes the working directory. Files a sandbox
creates belong to you, whichever user created them.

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

## Copy instead

`boxvm cp` copies without sharing anything. The second argument is the directory
to copy into:

```console
$ boxvm cp ./project dev:/work
$ boxvm cp dev:/work/project/out ./results
```
