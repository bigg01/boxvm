"use strict";
const vscode = require("vscode");
const cli = require("./cli");

const REMOTE_SSH = ["ms-vscode-remote.remote-ssh", "jeanp413.open-remote-ssh"];
const REFRESH_MS = 5000;

let output;

function program() {
  // This setting has the scope "application". With any other, a project or the
  // sandbox behind a remote window could choose a program to run on this machine.
  const p = cli.find(vscode.workspace.getConfiguration("boxvm").get("path"));
  if (!p) throw new Error("boxvm was not found. Install it, or set boxvm.path in your user settings.");
  return p;
}

const run = (args, options) => cli.run(program(), args, options);
const list = async () => JSON.parse(await run(["ls", "--json"]));

class Sandboxes {
  constructor() {
    this.changed = new vscode.EventEmitter();
    this.onDidChangeTreeData = this.changed.event;
    this.items = [];
    this.seen = "";
  }

  async refresh() {
    if (this.busy) return;
    this.busy = true;
    let items = [], error;
    try {
      items = await list();
    } catch (e) {
      error = e.message;
    } finally {
      this.busy = false;
    }
    this.view.message = error;
    const now = JSON.stringify(items);
    if (now === this.seen) return; // redrawing would close menus
    this.seen = now;
    this.items = items;
    this.changed.fire();
  }

  getChildren(parent) {
    return parent ? [] : this.items;
  }

  getTreeItem(s) {
    const item = new vscode.TreeItem(s.name);
    const running = s.status === "running";
    item.id = s.name;
    item.contextValue = s.status;
    item.description = `${s.status} · ${s.cpus} CPUs · ${s.memory_mib} MiB`;
    item.iconPath = new vscode.ThemeIcon(running ? "vm-running" : "vm-outline", running ? new vscode.ThemeColor("testing.iconPassed") : undefined);
    item.tooltip = [s.image, ...s.mounts.map((m) => `${m.source} → ${m.target}${m.read_only ? " (read-only)" : ""}`),
      `Network: ${s.network.default === "allow" ? "open" : s.network.allow.join(", ") || "none"}`].join("\n");
    return item;
  }
}

/** Runs a longer command with a notification that can cancel it. */
function withProgress(title, args, cwd) {
  return vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title, cancellable: true }, async (progress, token) => {
    const abort = new AbortController();
    token.onCancellationRequested(() => abort.abort());
    output.appendLine(`> boxvm ${args.join(" ")}`);
    try {
      return await run(args, {
        cwd, signal: abort.signal,
        onOutput: (s) => {
          output.append(s);
          const line = s.trim().split("\n").pop();
          if (line.startsWith("boxvm: ")) progress.report({ message: line.slice(7) });
        },
      });
    } catch (e) {
      if (token.isCancellationRequested) return undefined;
      throw e;
    }
  });
}

/** The sandbox a command was called on, or the one the user picks. */
async function choose(item, status) {
  if (item) return item.name;
  const all = (await list()).filter((s) => !status || s.status === status);
  if (!all.length) throw new Error(status ? `no sandbox is ${status}` : "there are no sandboxes");
  return (await vscode.window.showQuickPick(all.map((s) => ({ label: s.name, description: s.status, detail: s.image })), { placeHolder: "Sandbox" }))?.label;
}

async function chooseFolder() {
  const folders = (vscode.workspace.workspaceFolders ?? []).filter((f) => f.uri.scheme === "file");
  if (!folders.length) throw new Error("open a folder on this machine first");
  if (folders.length === 1) return folders[0].uri.fsPath;
  return (await vscode.window.showWorkspaceFolderPick())?.uri.fsPath;
}

/** Starts the sandbox of a folder, creating it if there is none.
 *  Returns its name and address, or undefined if the user cancelled. */
async function sandboxFor(dir) {
  const all = await list();
  const existing = cli.sharing(all, dir);
  let name, profile;
  const trusted = vscode.workspace.isTrusted;
  if (existing.length) {
    name = existing.length === 1 ? existing[0].name
      : await vscode.window.showQuickPick(existing.map((s) => s.name), { placeHolder: "Several sandboxes share this folder" });
    if (!name) return undefined;
  } else {
    const file = trusted && cli.settingsFile(dir);
    const profiles = cli.parseProfiles(await run(["profile", "ls"]));
    const pick = await vscode.window.showQuickPick([
      { label: file ? "Settings of the project" : "Defaults", description: file || "no network", profile: undefined },
      ...profiles.map((p) => ({ label: p.name, description: p.kind, detail: p.description, profile: p.name })),
    ], { placeHolder: "Profile of the new sandbox", matchOnDetail: true });
    if (!pick) return undefined;
    profile = pick.profile;
    name = await vscode.window.showInputBox({
      prompt: "Name of the new sandbox", value: cli.nameFor(dir),
      validateInput: (n) => !cli.validName(n) ? "Use up to 40 letters, digits, - or _"
        : all.some((s) => s.name === n) ? "This sandbox exists and does not share the folder" : undefined,
    });
    if (!name) return undefined;
  }
  const text = await withProgress(existing.length ? `Starting ${name}` : `Creating ${name}`, cli.codeArgs(name, { profile, trusted }), dir);
  return text === undefined ? undefined : { name, ...cli.parseAddress(text) };
}

function openTerminal(context, name) {
  // From here, terminals of a remote window would open on the remote side.
  if (vscode.env.remoteName && context.extension.extensionKind === vscode.ExtensionKind.UI) {
    throw new Error("open the terminal from a window that is not connected to a remote machine");
  }
  vscode.window.createTerminal({ name: `boxvm: ${name}`, shellPath: program(), shellArgs: ["shell", name], iconPath: new vscode.ThemeIcon("vm") }).show();
}

/** Whether the editor can connect over SSH; offers the extension if not. */
async function canConnect() {
  if (REMOTE_SSH.some((id) => vscode.extensions.getExtension(id))) return true;
  const id = REMOTE_SSH[vscode.env.uriScheme.startsWith("vscode") && !vscode.env.uriScheme.startsWith("vscodium") ? 0 : 1];
  if (await vscode.window.showWarningMessage(`Opening a sandbox in a window needs the extension ${id}.`, "Install") !== "Install") return false;
  await vscode.commands.executeCommand("workbench.extensions.installExtension", id);
  return true;
}

async function openWindow({ host, folder }) {
  const uri = vscode.Uri.from({ scheme: "vscode-remote", authority: `ssh-remote+${host}`, path: folder });
  await vscode.commands.executeCommand("vscode.openFolder", uri, { forceNewWindow: true });
}

function activate(context) {
  output = vscode.window.createOutputChannel("boxvm");
  const tree = new Sandboxes();
  tree.view = vscode.window.createTreeView("boxvm.sandboxes", { treeDataProvider: tree });
  const refresh = () => tree.refresh();
  const timer = setInterval(() => tree.view.visible && refresh(), REFRESH_MS);
  context.subscriptions.push(output, tree.view, tree.changed, tree.view.onDidChangeVisibility((e) => e.visible && refresh()), { dispose: () => clearInterval(timer) });
  refresh();

  const commands = {
    refresh,
    async startFolder() {
      const dir = await chooseFolder();
      const s = dir && await sandboxFor(dir);
      if (s) openTerminal(context, s.name);
    },
    async openFolder() {
      const dir = await chooseFolder();
      const s = dir && await canConnect() && await sandboxFor(dir);
      if (s) await openWindow(s);
    },
    async start(item) {
      const name = await choose(item, "stopped");
      if (name) await withProgress(`Starting ${name}`, ["start", name]);
    },
    async stop(item) {
      const name = await choose(item, "running");
      if (name) await withProgress(`Stopping ${name}`, ["stop", name]);
    },
    async terminal(item) {
      const name = await choose(item);
      if (name) openTerminal(context, name);
    },
    async window(item) {
      const name = await canConnect() && await choose(item);
      const text = name && await withProgress(`Opening ${name}`, cli.codeArgs(name));
      if (text) await openWindow(cli.parseAddress(text));
    },
    async delete(item) {
      const name = await choose(item);
      if (!name) return;
      const answer = await vscode.window.showWarningMessage(`Delete sandbox ${name} and its disk?`, { modal: true, detail: "Shared folders stay as they are." }, "Delete");
      if (answer === "Delete") await withProgress(`Deleting ${name}`, ["rm", "--force", name]);
    },
  };
  for (const [id, f] of Object.entries(commands)) {
    context.subscriptions.push(vscode.commands.registerCommand(`boxvm.${id}`, async (item) => {
      try {
        await f(item);
      } catch (e) {
        output.appendLine(e.message);
        // Not awaited: the command is over, whatever the user does with the message.
        vscode.window.showErrorMessage(`boxvm: ${e.message}`, "Show Output").then((b) => b && output.show());
      }
      if (id !== "refresh") refresh();
    }));
  }
}

module.exports = { activate };
