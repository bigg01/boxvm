"use strict";
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const cli = require("../cli");

function temp(t) {
  const d = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "boxvm-vscode-")));
  t.after(() => fs.rmSync(d, { recursive: true }));
  return d;
}

function fake(dir, script) {
  const p = path.join(dir, "boxvm");
  fs.writeFileSync(p, `#!/bin/sh\n${script}\n`, { mode: 0o755 });
  return p;
}

test("finds the program, but never in a relative directory", (t) => {
  const home = temp(t);
  assert.equal(cli.find("", { PATH: ".:bin", HOME: home }), undefined);
  fs.mkdirSync(path.join(home, ".local/bin"), { recursive: true });
  const p = fake(path.join(home, ".local/bin"), "");
  assert.equal(cli.find("", { PATH: "/nonexistent", HOME: home }), p);
  assert.equal(cli.find("/x/boxvm", { PATH: "", HOME: home }), "/x/boxvm");
});

test("names follow the rules of boxvm", () => {
  assert.equal(cli.nameFor("/a/My App_2.0!"), "my-app-2-0");
  assert.equal(cli.nameFor("/a/..."), "");
  assert.ok(cli.validName("a_B-1"));
  for (const n of ["", "-a", "_a", "a b", "a;b", "x".repeat(41)]) assert.ok(!cli.validName(n), n);
});

test("reads profiles", () => {
  assert.deepEqual(cli.parseProfiles("node         built-in  Node.js: install\nmine         yours     \n"), [
    { name: "node", kind: "built-in", description: "Node.js: install" },
    { name: "mine", kind: "yours", description: "" },
  ]);
});

test("reads the address, and only from boxvm itself", () => {
  const evil = "ssh x@evil.example\nfolder: /evil\n";
  assert.deepEqual(cli.parseAddress(`${evil}ssh root@shop.boxvm\nfolder: /workspaces/it\\'s \\u{301}\n`), { host: "root@shop.boxvm", folder: "/workspaces/it's \u0301" });
  assert.throws(() => cli.parseAddress("ssh -oProxyCommand=x\nfolder: /a\n"));
  assert.throws(() => cli.parseAddress(""));
});

test("finds the sandboxes of a folder, also through a link", (t) => {
  const d = temp(t);
  fs.mkdirSync(path.join(d, "real"));
  fs.symlinkSync("real", path.join(d, "link"));
  const all = [{ name: "a", mounts: [{ source: path.join(d, "real") }] }, { name: "b", mounts: [{ source: d }] }, { name: "c", mounts: [] }];
  assert.deepEqual(cli.sharing(all, path.join(d, "link")).map((s) => s.name), ["a"]);
});

test("ignores the project's settings if it is not trusted", () => {
  assert.deepEqual(cli.codeArgs("a", { profile: "node" }), ["code", "a", "--editor=none", "--profile=node"]);
  assert.deepEqual(cli.codeArgs("a", { trusted: false }), ["code", "a", "--editor=none", "--no-config"]);
});

test("reports the last message, and stops when cancelled", async (t) => {
  const d = temp(t);
  await assert.rejects(cli.run(fake(d, "echo 'boxvm: creating' >&2; echo 'boxvm: no such image' >&2; exit 1"), []), { message: "no such image" });
  await assert.rejects(cli.run(path.join(d, "missing"), []), /cannot run/);
  const abort = new AbortController();
  const p = cli.run(fake(d, `trap 'echo gone > ${d}/gone; exit 1' TERM; echo ready; while :; do sleep 0.05; done`), [], { signal: abort.signal, onOutput: () => abort.abort() });
  await assert.rejects(p);
  assert.ok(fs.existsSync(path.join(d, "gone")));
});

test("understands the real program", { skip: !process.env.BOXVM_TEST_BIN && "BOXVM_TEST_BIN is not set" }, async () => {
  const bin = process.env.BOXVM_TEST_BIN;
  assert.ok(Array.isArray(JSON.parse(await cli.run(bin, ["ls", "--json"]))));
  assert.ok(cli.parseProfiles(await cli.run(bin, ["profile", "ls"])).some((p) => p.name === "node" && p.description));
});
