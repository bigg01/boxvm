"""Runs against real sandboxes. ``boxvm`` must be in PATH."""

import asyncio
import filecmp
import importlib.util
import json
import os
import subprocess
import sys
import tempfile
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

    def test_output_while_it_runs(self):
        seen = []
        r = self.sandbox.run("echo a; sleep 2; echo é >&2; exit 4", on_output=lambda kind, text: seen.append((kind, text, time.monotonic())))
        self.assertEqual((r.stdout, r.stderr, r.code, r.timed_out), ("a\n", "é\n", 4, False))
        self.assertEqual([s[:2] for s in seen], [("stdout", "a\n"), ("stderr", "é\n")])
        self.assertGreater(seen[1][2] - seen[0][2], 1)
        r = self.sandbox.run("head -c 3000000 /dev/zero | tr '\\0' x", on_output=lambda *_: None)
        self.assertEqual((len(r.stdout), r.truncated), (1 << 20, True))
        self.assertTrue(self.sandbox.run("sleep 30", timeout=1, on_output=print).timed_out)
        with self.assertRaises(ZeroDivisionError):
            self.sandbox.run("echo x; exec sleep 4321", on_output=lambda *_: 1 / 0)
        time.sleep(2)
        self.assertEqual(self.sandbox.run("pgrep -f 'sleep 432[1]'").stdout, "", "the command goes on")

    def test_alerts(self):
        with self.boxvm.create(IMAGE, memory="256M") as s:
            self.assertEqual(s.alerts(), [])
            s.run("for i in 1 2 3 4 5; do wget -T2 -qO- http://10.9.8.$i; done")
            self.assertEqual([(a["kind"], a["serious"]) for a in s.alerts()], [("private-network", True)])
            s.clear_alerts()
            self.assertEqual(s.alerts(), [])
            s.stop_on_alert()
            self.assertTrue(next(x for x in self.boxvm.list() if x["name"] == s.name)["stop_on_alert"])

    def test_jobs(self):
        job = self.sandbox.start_job("echo $J; sleep 1; echo done; exit 5", env={"J": "hey"})
        self.assertEqual(job.info()["state"], "running")
        self.assertEqual((job.wait(20)["code"], job.logs()), (5, "hey\ndone\n"))
        job = self.sandbox.start_job(["sleep", "1000"])
        with self.assertRaises(TimeoutError):
            job.wait(0)
        job.stop()
        self.assertEqual(self.sandbox.job(job.id).info()["state"], "stopped")

    def test_directories(self):
        with tempfile.TemporaryDirectory() as d:
            os.makedirs(f"{d}/in/sub")
            with open(f"{d}/in/sub/f", "wb") as f:
                f.write(os.urandom(70 << 20))  # more than fits in a request for a file
            self.sandbox.upload(f"{d}/in", "/up/here")
            self.sandbox.download("/up/here/in", f"{d}/out")
            self.assertTrue(filecmp.cmp(f"{d}/in/sub/f", f"{d}/out/in/sub/f", shallow=False))
            with self.assertRaisesRegex(BoxvmError, "(?i)no such file"):
                self.sandbox.download("/missing", d)
            with self.assertRaisesRegex(BoxvmError, "(?i)no such file"):
                self.sandbox.upload(f"{d}/missing", "/up")
        self.sandbox.run("rm -r /up")

    def test_change_and_copy(self):
        with self.boxvm.create(IMAGE, memory="256M", disk="1G") as s:
            s.run("echo one > /root/f; sync")
            s.set_idle_timeout("2h")
            s.set_network_default("allow")
            s.update(env={"NEW": "v"}, ports=["18111:80"])
            s.resize(cpus=1, memory="300M", disk="2G", restart=True)
            info = next(x for x in self.boxvm.list() if x["name"] == s.name)
            self.assertEqual((info["idle_timeout"], info["network"]["default"], info["memory_mib"], info["disk_mib"], info["ports"][0]["host"]), ("2h", "allow", 300, 2048, 18111))
            self.assertEqual((s.run("echo $NEW").stdout, s.stats()["memory_limit_bytes"]), ("v\n", 300 << 20))
            self.assertIsInstance(s.console(), str)
            with self.assertRaisesRegex(BoxvmError, "running"):
                s.snapshot("a")
            s.snapshot("a", restart=True)
            s.run("echo two > /root/f; sync")
            s.update(unset_env=["NEW"], unpublish=[18111])
            s.stop()
            with s.fork() as copy, s.fork(snapshot="a") as old:
                self.assertEqual((copy.run("cat /root/f").stdout, old.run("cat /root/f").stdout), ("two\n", "one\n"))
            s.restore("a")
            self.assertEqual(s.run("cat /root/f; echo $NEW").stdout, "one\n\n")
            self.assertEqual([x["name"] for x in s.snapshots()], ["a"])
            s.delete_snapshot("a")
            self.assertEqual(s.snapshots(), [])
            s.stop()
            s.rename(s.name + "-b")
            self.assertEqual(s.run("hostname").stdout, s.name + "\n")
        self.assertIsInstance(self.boxvm.plugins(), list)
        with self.assertRaises(BoxvmError):
            self.sandbox.allow_plugins("does-not-exist")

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
