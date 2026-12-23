"""Runs against real sandboxes. ``boxvm`` must be in PATH."""

import asyncio
import importlib.util
import json
import os
import subprocess
import sys
import time
import unittest
from concurrent.futures import ThreadPoolExecutor

from boxvm import Boxvm, BoxvmError, CommandError, sandbox_tools

IMAGE = "docker.io/library/alpine:3.22"


def needs(module):
    return unittest.skipUnless(importlib.util.find_spec(module), f"{module} is not installed")


class SdkTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.boxvm = Boxvm()
        cls.addClassCleanup(cls.boxvm.close)
        cls.sandbox = cls.boxvm.create(IMAGE, memory="512M", env={"FOO": "bar"})
        cls.addClassCleanup(cls.sandbox.delete)

    def test_run(self):
        r = self.sandbox.run("echo $FOO $X; cat; echo oops >&2; exit 3", stdin="in", env={"X": "a b"}, workdir="/tmp")
        self.assertEqual((r.stdout, r.stderr, r.code, r.ok), ("bar a b\nin", "oops\n", 3, False))
        self.assertEqual(self.sandbox.run(["echo", "$FOO"]).stdout, "$FOO\n")
        self.assertEqual(self.sandbox.run("id -u", user="1234").stdout, "1234\n")
        with self.assertRaises(CommandError) as e:
            self.sandbox.run("exit 9", check=True)
        self.assertEqual(e.exception.result.code, 9)

    def test_timeout(self):
        t = time.monotonic()
        self.assertTrue(self.sandbox.run("sleep 30", timeout=1).timed_out)
        self.assertLess(time.monotonic() - t, 5)

    def test_binary_files(self):
        data = bytes(range(256)) * 20_000
        self.sandbox.write_file("/a b/ü&?.bin", data)
        self.assertEqual(self.sandbox.read_file("/a b/ü&?.bin"), data)
        with self.assertRaisesRegex(BoxvmError, "(?i)no such file"):
            self.sandbox.read_file("/missing")

    def test_network_rules(self):
        with self.boxvm.create(IMAGE, memory="512M") as s:
            get = "wget -T8 -qO- http://example.com | grep -c '<title>'"
            self.assertNotEqual(s.run(get).stdout, "1\n")
            self.assertEqual(s.network_log()[-1]["verdict"], "deny")
            s.allow("example.com:80")
            self.assertEqual(s.run(get).stdout, "1\n")
            s.remove_rules("example.com:80")
            self.assertNotEqual(s.run(get).stdout, "1\n")
            name = s.name
        with self.assertRaises(BoxvmError):
            self.boxvm.get(name)

    def test_clone_and_export(self):
        git = "docker.io/alpine/git:latest"
        with self.boxvm.create(git, memory="256M", clone="octocat/Hello-World", branch="test", depth=1, clone_dir="/src") as s:
            self.assertEqual(s.run("pwd; git branch --show-current").stdout, "/src\ntest\n")
            with self.boxvm.create(config=s.export(), allow=["example.com"]) as again:
                self.assertEqual(again.run("pwd; git branch --show-current").stdout, "/src\ntest\n")

    def test_parallel(self):
        with ThreadPoolExecutor(8) as pool:
            out = list(pool.map(lambda i: self.sandbox.run(f"echo {i}").stdout, range(40)))
        self.assertEqual(out, [f"{i}\n" for i in range(40)])

    def test_errors(self):
        with self.assertRaisesRegex(BoxvmError, "unknown preset"):
            self.boxvm.create(IMAGE, allow=["@nope"])
        with self.assertRaisesRegex(BoxvmError, "installed"):
            Boxvm(binary="does-not-exist")
        with self.assertRaisesRegex(BoxvmError, "token"):
            Boxvm(url=self.boxvm._url.geturl(), token="wrong").list()

    def test_server_ends_with_a_crashed_program(self):
        code = "import os, boxvm; b = boxvm.Boxvm(); print(b._server.pid, flush=True); os.kill(os.getpid(), 9)"
        pid = int(subprocess.run([sys.executable, "-c", code], stdout=subprocess.PIPE, text=True).stdout)
        for _ in range(50):
            if not os.path.exists(f"/proc/{pid}"):
                return
            time.sleep(0.05)
        self.fail("the server outlived its parent")

    def test_neutral_tools(self):
        t = {t.name: t for t in sandbox_tools(self.sandbox)}
        self.assertIn("wrote", t["write_file"].run({"path": "/n/x", "content": "hey"}))
        self.assertEqual(t["read_file"].run({"path": "/n/x"}), "hey")
        self.assertIn("exit code: 2", t["run_command"].run({"command": "exit 2"}))
        self.assertIn("error:", t["read_file"].run({"path": "/missing"}))
        self.assertIn("missing command", t["run_command"].run({}))

    @needs("langchain_core")
    def test_langchain(self):
        from boxvm.langchain import tools

        t = tools(self.sandbox)[0]
        self.assertIn("lc", t.invoke({"command": "echo lc"}))
        self.assertIn("lc", asyncio.run(t.ainvoke({"command": "echo lc"})))

    @needs("agents")
    def test_openai_agents(self):
        from boxvm.openai_agents import tools

        t = tools(self.sandbox)[0]
        self.assertIn("oa", asyncio.run(t.on_invoke_tool(None, json.dumps({"command": "echo oa"}))))

    @needs("claude_agent_sdk")
    def test_claude_agent_sdk(self):
        from boxvm.claude_agent_sdk import server, tools

        self.assertEqual(server(self.sandbox)["type"], "sdk")
        r = asyncio.run(tools(self.sandbox)[0].handler({"command": "echo ca"}))
        self.assertIn("ca", r["content"][0]["text"])


if __name__ == "__main__":
    unittest.main()
