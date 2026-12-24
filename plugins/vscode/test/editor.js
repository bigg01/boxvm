// Runs inside a real editor, started by test/editor.sh with a fake boxvm.
"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vscode = require("vscode");

exports.run = async () => {
  const calls = () => fs.readFileSync(path.join(process.env.BOXVM_TEST_DIR, "calls"), "utf8");
  const until = async (what, f) => {
    for (let i = 0; i < 100; i++) {
      if (await f()) return;
      await new Promise((r) => setTimeout(r, 100));
    }
    throw new Error(`${what}; calls:\n${calls()}`);
  };
  const ext = vscode.extensions.getExtension("bigg01.boxvm");
  await ext.activate();
  const known = await vscode.commands.getCommands(true);
  for (const c of ext.packageJSON.contributes.commands) assert.ok(known.includes(c.command), c.command);

  // The folder has a sandbox already, so nothing is asked.
  await vscode.commands.executeCommand("boxvm.startFolder");
  assert.match(calls(), /^code shop --editor=none$/m);
  await until("no terminal", () => vscode.window.terminals.some((t) => t.name === "boxvm: shop"));
  await until("the terminal is not in the sandbox", () => /^shell shop$/m.test(calls()));

  await vscode.commands.executeCommand("boxvm.stop", { name: "shop" });
  assert.match(calls(), /^stop shop$/m);

  // The settings of the project say /bin/false.
  assert.equal(vscode.workspace.getConfiguration("boxvm").get("path"), path.join(process.env.BOXVM_TEST_DIR, "bin/boxvm"));
  console.log("editor test passed");
};
