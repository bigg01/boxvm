from __future__ import annotations

import contextlib
import http.client
import json
import os
import secrets
import subprocess
import tempfile
import time
from dataclasses import dataclass
from typing import Any, Callable, Iterator, Mapping, Sequence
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


def _tar(args: list[str], **streams: Any) -> None:
    # The program, because it refuses to write outside of the directory.
    try:
        done = subprocess.run(["tar", *args], stderr=subprocess.PIPE, **streams)
    except OSError as e:
        raise BoxvmError(f"cannot run tar: {e}") from e
    if done.returncode:
        raise BoxvmError(f"tar failed: {done.stderr.decode(errors='replace').strip()}")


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
        with self._open(method, path, body) as response:
            return self._read(response)

    @staticmethod
    def _read(response: http.client.HTTPResponse, size: int | None = None) -> bytes:
        try:
            return response.read(size)
        except (OSError, http.client.HTTPException) as e:
            raise BoxvmError(f"the boxvm server ended the connection: {e!r}") from e

    @contextlib.contextmanager
    def _open(self, method: str, path: str, body: Any = None) -> Iterator[http.client.HTTPResponse]:
        # http.client on purpose: urllib would send the token through a configured proxy.
        kind = http.client.HTTPSConnection if self._url.scheme == "https" else http.client.HTTPConnection
        assert self._url.hostname
        conn = kind(self._url.hostname, self._url.port)
        headers = {"Authorization": f"Bearer {self._token}"}
        if self._host:
            headers["X-Boxvm-Host"] = self._host
        if body is not None and not isinstance(body, bytes) and not hasattr(body, "read"):
            body = json.dumps(body).encode()
            headers["Content-Type"] = "application/json"
        try:
            try:
                conn.request(method, self._url.path.rstrip("/") + "/api" + path, body, headers)
                response = conn.getresponse()
            except (OSError, http.client.HTTPException) as e:
                raise BoxvmError(f"cannot reach the boxvm server: {e}") from e
            if response.status >= 300:
                data = self._read(response)
                try:
                    message = json.loads(data)["error"]
                except (ValueError, KeyError, TypeError):
                    message = data.decode(errors="replace") or response.reason
                raise BoxvmError(message)
            yield response
        finally:
            conn.close()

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
        mcp: Sequence[str] = (),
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
        ``mcp`` names plugins of yours whose tools the sandbox may use.
        """
        name = name or f"sdk-{secrets.token_hex(6)}"
        spec = {
            "name": name, "profile": profile, "image": image, "cpus": cpus, "memory": memory, "disk": disk, "user": user, "workdir": workdir, "idle_timeout": idle_timeout,
            "clone": clone, "branch": branch, "depth": depth, "clone_dir": clone_dir, "config": config,
            "allow": list(allow), "deny": list(deny), "mounts": list(mounts), "hide": list(hide),
            "protect": list(protect), "ports": list(ports), "mcp": list(mcp), "env": dict(env or {}),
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

    def plugins(self) -> list[dict[str, Any]]:
        """Your MCP plugins, with the tools that each one allows."""
        return json.loads(self._request("GET", "/plugins"))

    def alerts(self) -> list[dict[str, Any]]:
        """Warnings about unusual behavior of all sandboxes, oldest first."""
        return json.loads(self._request("GET", "/alerts"))

    def prune(self) -> list[str]:
        """Delete the image disks that no sandbox uses. Returns their paths."""
        return json.loads(self._request("POST", "/prune"))["removed"]


class Job:
    """A command in the background. Get it from :meth:`Sandbox.start_job`."""

    def __init__(self, sandbox: Sandbox, id: int):
        self._sandbox = sandbox
        self.id = id

    def __repr__(self) -> str:
        return f"Job({self._sandbox.name!r}, {self.id})"

    def info(self) -> dict[str, Any]:
        """``state`` is ``running``, ``exited``, ``stopped`` or ``failed``; ``code`` is set for ``exited``."""
        for job in self._sandbox.jobs():
            if job["id"] == self.id:
                return job
        raise BoxvmError(f"sandbox {self._sandbox.name!r} has no job {self.id}")

    def logs(self) -> str:
        """What it wrote so far, at least the last 8 MiB."""
        return json.loads(self._sandbox._call("GET", f"/jobs/{self.id}/log"))["log"]

    def wait(self, timeout: float | None = None) -> dict[str, Any]:
        """Wait until it ends. Raises ``TimeoutError`` after ``timeout`` seconds, and the job goes on."""
        end = None if timeout is None else time.monotonic() + timeout
        while (info := self.info())["state"] == "running":
            if end is not None and time.monotonic() >= end:
                raise TimeoutError(f"job {self.id} still runs after {timeout} seconds")
            time.sleep(0.5)
        return info

    def stop(self) -> None:
        self._sandbox._call("DELETE", f"/jobs/{self.id}")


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
        return self._client._request(method, self._path(path), body)

    def _path(self, path: str) -> str:
        return f"/sandboxes/{quote(self.name, safe='')}{path}"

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
        on_output: Callable[[str, str], object] | None = None,
    ) -> Result:
        """Run a command and wait for it. A string runs in ``sh``, a list runs as is.

        After ``timeout`` seconds the command is killed and ``timed_out`` is set.
        ``on_output("stdout" or "stderr", text)`` is called while it runs. If that
        raises an exception, the command is killed.
        """
        argv = ["sh", "-c", command] if isinstance(command, str) else list(command)
        body = {"command": argv, "stdin": stdin, "env": dict(env or {}), "workdir": workdir, "user": user, "timeout_seconds": timeout}
        if on_output:
            result = self._stream(body, on_output)
        else:
            result = Result(**json.loads(self._call("POST", "/exec", body)))
        if check and not result.ok:
            raise CommandError(result)
        return result

    def _stream(self, body: dict[str, Any], on_output: Callable[[str, str], object]) -> Result:
        kept, truncated = {"stdout": "", "stderr": ""}, False
        with self._client._open("POST", self._path("/exec/stream"), body) as response:
            while True:
                try:
                    line = response.readline()
                except (OSError, http.client.HTTPException) as e:
                    raise BoxvmError(f"the boxvm server ended the connection: {e!r}") from e
                if not line:
                    raise BoxvmError("the boxvm server ended the connection")
                [(kind, value)] = json.loads(line).items()
                if kind == "end":
                    return Result(kept["stdout"], kept["stderr"], value["code"], truncated, value["timed_out"])
                room = (1 << 20) - len(kept[kind])
                kept[kind] += value[:room]
                truncated |= len(value) > room
                on_output(kind, value)

    def start_job(
        self,
        command: str | Sequence[str],
        *,
        env: Mapping[str, str] | None = None,
        workdir: str | None = None,
        user: str | None = None,
    ) -> Job:
        """Run a command in the background, without a time limit. While it runs, the sandbox does not count as idle."""
        argv = ["sh", "-c", command] if isinstance(command, str) else list(command)
        body = {"command": argv, "env": dict(env or {}), "workdir": workdir, "user": user}
        return Job(self, json.loads(self._call("POST", "/jobs", body))["id"])

    def jobs(self) -> list[dict[str, Any]]:
        """All jobs, oldest first, also those that have ended."""
        return json.loads(self._call("GET", "/jobs"))

    def job(self, id: int) -> Job:
        return Job(self, id)

    def upload(self, source: str | os.PathLike[str], directory: str) -> None:
        """Copy a file or directory of this machine into ``directory`` of the sandbox. Needs ``tar`` on both sides."""
        path = os.path.realpath(source)
        if not os.path.exists(path):
            raise BoxvmError(f"{os.fspath(source)}: no such file or directory")
        with tempfile.TemporaryFile() as archive:
            _tar(["-c", "-C", os.path.dirname(path), "--", os.path.basename(path)], stdout=archive)
            archive.seek(0)
            self._call("PUT", f"/archive?path={quote(directory, safe='')}", archive)

    def download(self, source: str, directory: str | os.PathLike[str]) -> None:
        """Copy a file or directory of the sandbox into ``directory`` of this machine. Needs ``tar`` on both sides."""
        with tempfile.TemporaryFile() as archive:
            # Complete before anything is unpacked.
            with self._client._open("GET", self._path(f"/archive?path={quote(source, safe='')}")) as response:
                while data := self._client._read(response, 1 << 20):
                    archive.write(data)
            archive.seek(0)
            os.makedirs(directory, exist_ok=True)
            _tar(["-x", "--no-same-owner", "--no-same-permissions", "-C", os.fspath(directory)], stdin=archive)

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

    def set_network_default(self, action: str) -> None:
        """``"allow"`` or ``"deny"``: what happens when no rule matches."""
        self._net("default", [action])

    def _net(self, action: str, rules: Sequence[str]) -> None:
        self._call("POST", "/net", {"action": action, "rules": list(rules)})

    def network_log(self) -> list[dict[str, Any]]:
        """Recent connection attempts, oldest first, with verdict and reason."""
        return json.loads(self._call("GET", "/net/log"))

    def export(self) -> str:
        """The settings as a ``boxvm.toml``, for ``create(config=…)``. Has no values of variables."""
        return json.loads(self._call("GET", "/export"))["config"]

    def set_idle_timeout(self, timeout: str) -> None:
        """Stop after this long without activity, such as ``"2h"`` or ``"never"``. Applies at once."""
        self._call("POST", "/idle", {"timeout": timeout})

    def resize(self, *, cpus: int | None = None, memory: str | None = None, disk: str | None = None, restart: bool = False) -> None:
        """Applies when it starts again; ``restart`` does that at once and ends its programs. A disk can only grow."""
        self._call("POST", "/resize", {"cpus": cpus, "memory": memory, "disk": disk, "restart": restart})

    def update(
        self,
        *,
        ports: Sequence[str] = (),
        unpublish: Sequence[int] = (),
        mounts: Sequence[str] = (),
        unmount: Sequence[str] = (),
        hide: Sequence[str] = (),
        protect: Sequence[str] = (),
        env: Mapping[str, str] | None = None,
        unset_env: Sequence[str] = (),
        restart: bool = False,
    ) -> None:
        """Add and remove ports, shared directories and variables.

        ``unpublish`` takes host ports and ``unmount`` paths in the sandbox.
        ``hide`` and ``protect`` are for the new ``mounts``. Variables apply to
        new commands, the rest when the sandbox starts again; ``restart`` does
        that at once and ends its programs.
        """
        self._call("POST", "/settings", {
            "ports": list(ports), "unpublish": list(unpublish), "mounts": list(mounts), "unmount": list(unmount), "hide": list(hide),
            "protect": list(protect), "env": dict(env or {}), "unset_env": list(unset_env), "restart": restart,
        })

    def allow_plugins(self, *plugins: str) -> None:
        """Let it use the tools of these MCP plugins of yours, effective at once."""
        self._call("POST", "/mcps", {"action": "allow", "plugins": list(plugins)})

    def remove_plugins(self, *plugins: str) -> None:
        self._call("POST", "/mcps", {"action": "remove", "plugins": list(plugins)})

    def stats(self) -> dict[str, Any]:
        """CPU, memory, disk and network use, with the last ten minutes in ``history``. It must be running."""
        return json.loads(self._call("GET", "/stats"))

    def alerts(self) -> list[dict[str, Any]]:
        """Warnings about unusual behavior, oldest first, with ``kind``, ``serious`` and ``message``."""
        return [a for a in self._client.alerts() if a["sandbox"] == self.name]

    def clear_alerts(self) -> None:
        self._call("DELETE", "/alerts")

    def stop_on_alert(self, stop: bool = True) -> None:
        """Whether a serious warning stops the sandbox. Applies at once."""
        self._call("POST", "/watch", {"stop": stop})

    def console(self) -> str:
        """Kernel messages."""
        return json.loads(self._call("GET", "/console"))["log"]

    def snapshot(self, name: str, *, restart: bool = False) -> None:
        """Save the disk. The sandbox must be stopped, or is stopped and started again with ``restart``."""
        self._call("POST", "/snapshots", {"name": name, "restart": restart})

    def snapshots(self) -> list[dict[str, Any]]:
        return json.loads(self._call("GET", "/snapshots"))

    def restore(self, name: str, *, restart: bool = False) -> None:
        """Go back to a saved disk. What it has now is lost; settings stay as they are."""
        self._call("POST", f"/snapshots/{quote(name, safe='')}/restore", {"restart": restart})

    def delete_snapshot(self, name: str) -> None:
        self._call("DELETE", f"/snapshots/{quote(name, safe='')}")

    def fork(self, name: str | None = None, *, snapshot: str | None = None, restart: bool = False) -> Sandbox:
        """A new sandbox with the same disk and settings, but no published ports.

        This one must be stopped, unless you copy a ``snapshot``, or is stopped
        and started again with ``restart``.
        """
        name = name or f"sdk-{secrets.token_hex(6)}"
        self._call("POST", "/fork", {"name": name, "snapshot": snapshot, "restart": restart})
        return Sandbox(self._client, name)

    def rename(self, name: str) -> None:
        """It must be stopped."""
        self._call("POST", "/rename", {"name": name})
        self.name = name

    def start(self) -> None:
        self._call("POST", "/start")

    def stop(self) -> None:
        """Shut down, keeping the disk."""
        self._call("POST", "/stop")

    def delete(self) -> None:
        """Stop the sandbox and delete it with its disk."""
        self._call("DELETE")
