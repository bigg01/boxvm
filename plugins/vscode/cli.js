// Everything here goes through the boxvm program. No vscode in this file, so
// that plain Node can test it.
"use strict";
const { spawn } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");

/** The configured program, or the one in PATH or ~/.local/bin. Editors started
 *  from the desktop often lack the latter in PATH. */
function find(configured, env = process.env) {
  if (configured) return configured;
  const dirs = [...(env.PATH || "").split(path.delimiter), path.join(env.HOME || os.homedir(), ".local/bin")];
  // Relative entries would search the project directory.
  return dirs.filter(path.isAbsolute).map((d) => path.join(d, "boxvm")).find((p) => {
    try {
      fs.accessSync(p, fs.constants.X_OK);
      return fs.statSync(p).isFile();
    } catch {
      return false;
    }
  });
}

/** Runs boxvm and resolves to its output, or rejects with its last message. */
function run(program, args, { cwd, onOutput, signal } = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(program, args, { cwd, stdio: ["ignore", "pipe", "pipe"] });
    let out = "", err = "";
    child.stdout.setEncoding("utf8").on("data", (s) => { out += s; onOutput?.(s); });
    child.stderr.setEncoding("utf8").on("data", (s) => { err += s; onOutput?.(s); });
    // SIGTERM lets boxvm remove what it created halfway.
    const stop = () => child.kill("SIGTERM");
    if (signal?.aborted) stop();
    signal?.addEventListener("abort", stop);
    child.on("error", (e) => reject(new Error(e.code === "ENOENT" ? `cannot run ${program}` : e.message)));
    child.on("close", (code) => {
      signal?.removeEventListener("abort", stop);
      if (code === 0) return resolve(out);
      const last = err.trim().split("\n").pop().replace(/^boxvm: /, "");
      reject(new Error(last || `boxvm ended with code ${code}`));
    });
  });
}

/** Same as `name_for` in src/code.rs. */
function nameFor(dir) {
  return [...path.basename(dir).toLowerCase()].map((c) => (/[a-z0-9]/.test(c) ? c : "-")).slice(0, 40).join("").replace(/^-+|-+$/g, "");
}

/** Same as `valid_name` in src/config.rs. */
const validName = (n) => /^[A-Za-z0-9][A-Za-z0-9_-]{0,39}$/.test(n);

/** Lines of `boxvm profile`: name, built-in or yours, description. */
function parseProfiles(text) {
  return text.split("\n").map((l) => /^(\S+)\s+(built-in|yours)\s*(.*)$/.exec(l)).filter(Boolean)
    .map(([, name, kind, description]) => ({ name, kind, description }));
}

/** The end of `boxvm code --editor none`. Only the last two lines count: output
 *  of the project's own commands comes before them. */
function parseAddress(text) {
  const [a = "", b = ""] = text.trimEnd().split("\n").slice(-2);
  const host = /^ssh ([A-Za-z0-9._-]+@[A-Za-z0-9._-]+)$/.exec(a)?.[1];
  const folder = /^folder: (\/.*)$/.exec(b)?.[1];
  if (!host || !folder) throw new Error("unexpected output of boxvm code");
  return { host, folder: unescape(folder) };
}

/** Undoes Rust's escape_debug. */
function unescape(s) {
  const simple = { n: "\n", r: "\r", t: "\t", 0: "\0" };
  return s.replace(/\\(?:u\{([0-9a-f]+)\}|(.))/g, (_, hex, c) => (hex ? String.fromCodePoint(parseInt(hex, 16)) : simple[c] ?? c));
}

/** Sandboxes that share exactly this directory. */
function sharing(sandboxes, dir) {
  let real = dir;
  try { real = fs.realpathSync(dir); } catch { /* compare as given */ }
  return sandboxes.filter((s) => s.mounts.some((m) => m.source === real));
}

/** The settings file of a project that boxvm would use, if any. */
function settingsFile(dir) {
  return ["boxvm.toml", ".devcontainer/devcontainer.json", ".devcontainer.json"].find((f) => fs.existsSync(path.join(dir, f)));
}

/** Creates the sandbox if needed, starts it and sets up SSH. */
function codeArgs(name, { profile, trusted = true } = {}) {
  const args = ["code", name, "--editor=none"];
  if (profile) args.push(`--profile=${profile}`);
  if (!trusted) args.push("--no-config");
  return args;
}

module.exports = { find, run, nameFor, validName, parseProfiles, parseAddress, sharing, settingsFile, codeArgs };
