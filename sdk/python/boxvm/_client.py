from __future__ import annotations

import http.client
import json
import os
import secrets
import subprocess
from dataclasses import dataclass
from typing import Any, Mapping, Sequence
from urllib.parse import quote, urlsplit


class BoxvmError(Exception):
    """boxvm could not do what was asked."""


@dataclass(frozen=True)
class Result:
    """Outcome of a command. A failing command is a result, not an exception."""

    stdout: str
    stderr: str
    code: int
    #: More than 1 MiB of output; the rest was dropped.
    truncated: bool
    timed_out: bool

    @property
    def ok(self) -> bool:
        return self.code == 0


class CommandError(BoxvmError):
    """A command run with ``check=True`` failed."""

    def __init__(self, result: Result):
        super().__init__(f"command exited with code {result.code}: {result.stderr.strip()[-2000:]}")
        self.result = result


class Boxvm:
    """Connection to a boxvm server.

    With a ``url`` (or ``BOXVM_URL``) it uses that server. Otherwise it starts a
    private one on this machine, which ends with this object or process. Safe to
    use from several threads. ``host`` selects a remote machine that
    ``boxvm host`` knows.
    """

    def __init__(self, url: str | None = None, token: str | None = None, *, binary: str = "boxvm", host: str | None = None):
        self._server: subprocess.Popen[str] | None = None
        url = url or os.environ.get("BOXVM_URL")
        token = token or os.environ.get("BOXVM_TOKEN")
        if url is None:
            token = secrets.token_hex(24)
            url = self._start(binary, token)
        elif not token:
            raise BoxvmError("a token is required to connect to a boxvm server")
        self._url = urlsplit(url)
        if self._url.scheme not in ("http", "https") or not self._url.hostname:
            raise BoxvmError(f"invalid url {url!r}")
        self._token = token
        self._host = host

    def _start(self, binary: str, token: str) -> str:
        try:
            self._server = subprocess.Popen(
                [binary, "serve", "--listen", "127.0.0.1:0", "--until-stdin-closes"],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env={**os.environ, "BOXVM_TOKEN": token},
            )
        except OSError as e:
            raise BoxvmError(f"cannot start {binary!r}; is boxvm installed? ({e})") from e
        assert self._server.stdout
        line = self._server.stdout.readline()
        if "http://" not in line:
            self.close()
            raise BoxvmError("the boxvm server did not start")
        return line[line.index("http://"):].strip()

    def close(self) -> None:
        """Stop the private server, if any. Sandboxes keep running."""
        if self._server:
            assert self._server.stdin and self._server.stdout
            self._server.stdin.close()
            self._server.wait()
            self._server.stdout.close()
            self._server = None

    def __enter__(self) -> Boxvm:
        return self

    def __exit__(self, *_: object) -> None:
        self.close()

    def _request(self, method: str, path: str, body: Any = None) -> bytes:
        # http.client on purpose: urllib would send the token through a configured proxy.
        kind = http.client.HTTPSConnection if self._url.scheme == "https" else http.client.HTTPConnection
        assert self._url.hostname
        conn = kind(self._url.hostname, self._url.port)
        headers = {"Authorization": f"Bearer {self._token}"}
        if self._host:
            headers["X-Boxvm-Host"] = self._host
        if body is not None and not isinstance(body, bytes):
            body = json.dumps(body).encode()
            headers["Content-Type"] = "application/json"
        try:
            conn.request(method, self._url.path.rstrip("/") + "/api" + path, body, headers)
            response = conn.getresponse()
            data = response.read()
        except (OSError, http.client.HTTPException) as e:
            raise BoxvmError(f"cannot reach the boxvm server: {e}") from e
        finally:
            conn.close()
        if response.status >= 300:
            try:
                message = json.loads(data)["error"]
            except (ValueError, KeyError, TypeError):
                message = data.decode(errors="replace") or response.reason
            raise BoxvmError(message)
        return data

    def create(
        self,
        image: str | None = None,
        *,
        name: str | None = None,
        profile: str | None = None,
        allow: Sequence[str] = (),
        deny: Sequence[str] = (),
        mounts: Sequence[str] = (),
        hide: Sequence[str] = (),
        protect: Sequence[str] = (),
        ports: Sequence[str] = (),
        env: Mapping[str, str] | None = None,
        cpus: int | None = None,
        memory: str | None = None,
        disk: str | None = None,
        user: str | None = None,
        workdir: str | None = None,
        idle_timeout: str | None = None,
        clone: str | None = None,
        branch: str | None = None,
        depth: int | None = None,
        clone_dir: str | None = None,
        config: str | None = None,
    ) -> Sandbox:
        """Create and start a sandbox. As a context manager, it deletes itself.

        Options mean the same as for ``boxvm create``. There is no network
        without ``allow``, for example ``["@pypi", "api.example.com:443"]``.
        The sandbox stops after 15 minutes without activity, or ``idle_timeout``
        such as ``"2h"`` or ``"never"``, and starts again when it is used.
        ``clone`` starts it with a git repository in ``/work``, such as
        ``"owner/repo"`` on GitHub, and allows its host.
        ``config`` is the text of a ``boxvm.toml``, for example from
        :meth:`Sandbox.export`; other options are added to it or win.
        """
        name = name or f"sdk-{secrets.token_hex(6)}"
        spec = {
            "name": name, "profile": profile, "image": image, "cpus": cpus, "memory": memory, "disk": disk, "user": user, "workdir": workdir, "idle_timeout": idle_timeout,
            "clone": clone, "branch": branch, "depth": depth, "clone_dir": clone_dir, "config": config,
            "allow": list(allow), "deny": list(deny), "mounts": list(mounts), "hide": list(hide),
            "protect": list(protect), "ports": list(ports), "env": dict(env or {}),
        }
        self._request("POST", "/sandboxes", spec)
        return Sandbox(self, name)

    def get(self, name: str) -> Sandbox:
        """An existing sandbox."""
        if not any(s["name"] == name for s in self.list()):
            raise BoxvmError(f"no sandbox named {name!r}")
        return Sandbox(self, name)

    def list(self) -> list[dict[str, Any]]:
        """All sandboxes with their status and configuration."""
        return json.loads(self._request("GET", "/sandboxes"))


class Sandbox:
    """One microVM. Obtain it from :meth:`Boxvm.create` or :meth:`Boxvm.get`."""

    def __init__(self, client: Boxvm, name: str):
        self._client = client
        self.name = name

    def __repr__(self) -> str:
        return f"Sandbox({self.name!r})"

    def __enter__(self) -> Sandbox:
        return self

    def __exit__(self, *_: object) -> None:
        self.delete()

    def _call(self, method: str, path: str = "", body: Any = None) -> bytes:
        return self._client._request(method, f"/sandboxes/{quote(self.name, safe='')}{path}", body)

    def run(
        self,
        command: str | Sequence[str],
        *,
        stdin: str = "",
        env: Mapping[str, str] | None = None,
        workdir: str | None = None,
        user: str | None = None,
        timeout: int = 120,
        check: bool = False,
    ) -> Result:
        """Run a command and wait for it. A string runs in ``sh``, a list runs as is.

        After ``timeout`` seconds the command is killed and ``timed_out`` is set.
        """
        argv = ["sh", "-c", command] if isinstance(command, str) else list(command)
        body = {"command": argv, "stdin": stdin, "env": dict(env or {}), "workdir": workdir, "user": user, "timeout_seconds": timeout}
        result = Result(**json.loads(self._call("POST", "/exec", body)))
        if check and not result.ok:
            raise CommandError(result)
        return result

    def write_file(self, path: str, content: str | bytes) -> None:
        """Write a file, creating parent directories. ``path`` is absolute."""
        data = content.encode() if isinstance(content, str) else content
        self._call("PUT", f"/files?path={quote(path, safe='')}", data)

    def read_file(self, path: str) -> bytes:
        """Read a file of up to 64 MiB. ``path`` is absolute."""
        return self._call("GET", f"/files?path={quote(path, safe='')}")

    def allow(self, *rules: str) -> None:
        """Allow more connections, effective at once."""
        self._net("allow", rules)

    def deny(self, *rules: str) -> None:
        """Deny connections; wins over allow rules."""
        self._net("deny", rules)

    def remove_rules(self, *rules: str) -> None:
        self._net("remove", rules)

    def _net(self, action: str, rules: Sequence[str]) -> None:
        self._call("POST", "/net", {"action": action, "rules": list(rules)})

    def network_log(self) -> list[dict[str, Any]]:
        """Recent connection attempts, oldest first, with verdict and reason."""
        return json.loads(self._call("GET", "/net/log"))

    def export(self) -> str:
        """The settings as a ``boxvm.toml``, for ``create(config=…)``. Has no values of variables."""
        return json.loads(self._call("GET", "/export"))["config"]

    def start(self) -> None:
        self._call("POST", "/start")

    def stop(self) -> None:
        """Shut down, keeping the disk."""
        self._call("POST", "/stop")

    def delete(self) -> None:
        """Stop the sandbox and delete it with its disk."""
        self._call("DELETE")
