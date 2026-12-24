import { spawn, type ChildProcess } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { createReadStream, createWriteStream } from 'node:fs';
import { mkdir, mkdtemp, realpath, rm } from 'node:fs/promises';
import * as http from 'node:http';
import * as https from 'node:https';
import { tmpdir } from 'node:os';
import { basename, dirname, join } from 'node:path';
import { createInterface } from 'node:readline';
import { Readable } from 'node:stream';
import { pipeline } from 'node:stream/promises';

/** boxvm could not do what was asked. */
export class BoxvmError extends Error {
  override name = 'BoxvmError';
}

/** Outcome of a command. A failing command is a result, not an exception. */
export interface Result {
  stdout: string;
  stderr: string;
  code: number;
  /** More than 1 MiB of output; the rest was dropped. */
  truncated: boolean;
  timedOut: boolean;
}

/** A command run with `check: true` failed. */
export class CommandError extends BoxvmError {
  override name = 'CommandError';
  constructor(readonly result: Result) {
    super(`command exited with code ${result.code}: ${result.stderr.trim().slice(-2000)}`);
  }
}

export interface BoxvmOptions {
  /** Server to use. Default: `BOXVM_URL`, or a private server on this machine. */
  url?: string;
  /** Default: `BOXVM_TOKEN`. */
  token?: string;
  /** Program that starts the private server. */
  binary?: string;
  /** Remote machine to use, as named by `boxvm host`. */
  host?: string;
}

/** Same meaning as the options of `boxvm create`. */
export interface CreateOptions {
  image?: string;
  name?: string;
  /** Set of permissions to start from, such as `python`. */
  profile?: string;
  /** Network rules such as `@pypi` or `api.example.com:443`. Default: no network. */
  allow?: string[];
  deny?: string[];
  /** `host-dir[:guest-dir][:ro]` */
  mounts?: string[];
  hide?: string[];
  protect?: string[];
  ports?: string[];
  env?: Record<string, string>;
  cpus?: number;
  memory?: string;
  disk?: string;
  user?: string;
  workdir?: string;
  /** Stop after this long without activity, such as `2h` or `never`. Default: `15m`. It starts again when used. */
  idleTimeout?: string;
  /** Start with a git repository in `/work`: `owner/repo` on GitHub or `https://…`. Allows its host. */
  clone?: string;
  /** Branch or tag to clone. */
  branch?: string;
  /** Clone only the last commits. */
  depth?: number;
  /** Clone to this path instead. */
  cloneDir?: string;
  /** Text of a `boxvm.toml`, for example from `sandbox.export()`. Other options are added to it or win. */
  config?: string;
  /** MCP plugins of yours whose tools the sandbox may use. */
  mcp?: string[];
}

export interface RunOptions {
  stdin?: string;
  env?: Record<string, string>;
  workdir?: string;
  user?: string;
  /** Seconds until the command is killed. Default: 120. */
  timeout?: number;
  /** Throw `CommandError` if the command fails. */
  check?: boolean;
  /** Aborting kills the command. */
  signal?: AbortSignal;
  /** Called with the output while the command runs. If it throws, the command is killed. */
  onOutput?: (stream: 'stdout' | 'stderr', text: string) => void;
}

export type JobOptions = Pick<RunOptions, 'env' | 'workdir' | 'user'>;

export interface JobInfo {
  id: number;
  command: string[];
  state: 'running' | 'exited' | 'stopped' | 'failed';
  /** Set for `exited`. */
  code: number | null;
  started: string;
  ended: string | null;
  error: string | null;
}

/** What `sandbox.update()` adds and removes. */
export interface Changes {
  ports?: string[];
  /** Host ports. */
  unpublish?: number[];
  mounts?: string[];
  /** Paths in the sandbox. */
  unmount?: string[];
  /** Paths in the new `mounts`. */
  hide?: string[];
  protect?: string[];
  env?: Record<string, string>;
  unsetEnv?: string[];
  /** Apply it all now, which ends its programs. */
  restart?: boolean;
}

export interface SnapshotInfo {
  name: string;
  created: string;
  disk_bytes: number;
}

/** A warning about unusual behavior. */
export interface Alert {
  sandbox: string;
  time: string;
  kind: string;
  /** Unlikely in ordinary work. */
  serious: boolean;
  message: string;
}

export interface PluginInfo {
  name: string;
  url?: string;
  tools?: string[];
  /** Why it cannot be used. */
  error?: string;
}

export interface Stats {
  uptime_seconds: number;
  cpu_percent: number;
  cpus: number;
  memory_limit_bytes: number;
  memory_bytes: number;
  disk_bytes: number;
  received_bytes: number;
  sent_bytes: number;
  /** The last ten minutes, one entry every five seconds. */
  history: { cpu_percent: number; memory_bytes: number; network_bytes_per_second: number }[];
}

export interface SandboxInfo {
  name: string;
  status: string;
  image: string;
  cpus: number;
  memory_mib: number;
  disk_mib: number;
  network: { default: 'allow' | 'deny'; allow: string[]; deny: string[] };
  idle_timeout: string;
  /** MCP plugins it may use. */
  mcp: string[];
}

export interface NetworkLogEntry {
  time: string;
  verdict: 'allow' | 'deny';
  host: string;
  port: number;
  ip: string | null;
  reason: string | null;
}

async function collect(res: http.IncomingMessage, signal?: AbortSignal): Promise<Buffer> {
  try {
    const chunks: Buffer[] = [];
    for await (const c of res) chunks.push(c as Buffer);
    return Buffer.concat(chunks);
  } catch (e) {
    throw signal?.aborted ? signal.reason : new BoxvmError(`the boxvm server ended the connection: ${(e as Error).message}`);
  }
}

/** The program, because it refuses to write outside of the directory. */
function tar(args: string[]): Promise<void> {
  return new Promise((resolve, reject) => {
    const p = spawn('tar', args, { stdio: ['ignore', 'ignore', 'pipe'] });
    let message = '';
    p.stderr.on('data', (d) => (message += d));
    p.on('error', (e) => reject(new BoxvmError(`cannot run tar: ${e.message}`)));
    p.on('close', (code) => (code === 0 ? resolve() : reject(new BoxvmError(`tar failed: ${message.trim()}`))));
  });
}

async function withTemp<T>(f: (file: string) => Promise<T>): Promise<T> {
  const dir = await mkdtemp(join(tmpdir(), 'boxvm-'));
  try {
    return await f(join(dir, 'archive.tar'));
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
}

/** Connection to a boxvm server. Get one with `Boxvm.connect()`. */
export class Boxvm {
  private constructor(
    private readonly url: URL,
    private readonly token: string,
    private readonly host?: string,
    private server?: ChildProcess,
  ) {}

  /**
   * Use the given server, or start a private one that ends with this object or
   * process.
   */
  static async connect(options: BoxvmOptions = {}): Promise<Boxvm> {
    const url = options.url ?? process.env.BOXVM_URL;
    if (url) {
      const token = options.token ?? process.env.BOXVM_TOKEN;
      if (!token) throw new BoxvmError('a token is required to connect to a boxvm server');
      return new Boxvm(new URL(url), token, options.host);
    }
    const token = randomBytes(24).toString('hex');
    const binary = options.binary ?? 'boxvm';
    const server = spawn(binary, ['serve', '--listen', '127.0.0.1:0', '--until-stdin-closes'], {
      stdio: ['pipe', 'pipe', 'inherit'],
      env: { ...process.env, BOXVM_TOKEN: token },
    });
    const line = await new Promise<string>((resolve, reject) => {
      server.once('error', (e) => reject(new BoxvmError(`cannot start '${binary}'; is boxvm installed? (${e.message})`)));
      server.once('exit', () => reject(new BoxvmError('the boxvm server did not start')));
      createInterface({ input: server.stdout! }).once('line', resolve);
    });
    // The server must not keep a finished program alive.
    server.unref();
    (server.stdin as unknown as { unref(): void }).unref();
    (server.stdout as Readable & { unref(): void }).unref();
    return new Boxvm(new URL(line.slice(line.indexOf('http://')).trim()), token, options.host, server);
  }

  /** Stop the private server, if any. Sandboxes keep running. */
  async close(): Promise<void> {
    const server = this.server;
    this.server = undefined;
    if (!server || server.exitCode !== null) return;
    server.ref();
    const gone = new Promise((resolve) => server.once('exit', resolve));
    server.stdin!.end();
    await gone;
  }

  async [Symbol.asyncDispose](): Promise<void> {
    await this.close();
  }

  /** @internal */
  async request(method: string, path: string, body?: unknown, signal?: AbortSignal): Promise<Buffer> {
    return collect(await this.open(method, path, body, signal), signal);
  }

  /** @internal The answer as it comes. A `Readable` body is sent the same way. */
  open(method: string, path: string, body?: unknown, signal?: AbortSignal): Promise<http.IncomingMessage> {
    const flow = body instanceof Readable ? body : undefined;
    const raw = body instanceof Uint8Array;
    const data = body === undefined || flow ? undefined : raw ? body : Buffer.from(JSON.stringify(body));
    // Not fetch(): it gives up on commands that take longer than five minutes.
    return new Promise((resolve, reject) => {
      const fail = (e: Error) => reject(signal?.aborted ? signal.reason : new BoxvmError(`cannot reach the boxvm server: ${e.message}`));
      const req = (this.url.protocol === 'https:' ? https : http).request(
        new URL(this.url.pathname.replace(/\/$/, '') + '/api' + path, this.url),
        {
          method,
          signal,
          agent: false,
          headers: {
            Authorization: `Bearer ${this.token}`,
            ...(this.host && { 'X-Boxvm-Host': this.host }),
            ...(data && { 'Content-Length': data.byteLength, ...(!raw && { 'Content-Type': 'application/json' }) }),
          },
        },
        (res) => {
          if (res.statusCode! < 300) return resolve(res);
          collect(res, signal).then((out) => {
            let message = out.toString() || res.statusMessage!;
            try {
              message = JSON.parse(message).error ?? message;
            } catch {}
            reject(new BoxvmError(message));
          }, reject);
        },
      );
      req.on('error', fail);
      if (flow) pipeline(flow, req).catch(fail);
      else req.end(data);
    });
  }

  /** Create and start a sandbox. With `await using`, it deletes itself. */
  async create(options: CreateOptions = {}): Promise<Sandbox> {
    const name = options.name ?? `sdk-${randomBytes(6).toString('hex')}`;
    const { idleTimeout: idle_timeout, cloneDir: clone_dir, ...rest } = options;
    await this.request('POST', '/sandboxes', { ...rest, idle_timeout, clone_dir, name });
    return new Sandbox(this, name);
  }

  /** An existing sandbox. */
  async get(name: string): Promise<Sandbox> {
    if (!(await this.list()).some((s) => s.name === name)) throw new BoxvmError(`no sandbox named '${name}'`);
    return new Sandbox(this, name);
  }

  /** All sandboxes with their status and configuration. */
  async list(): Promise<SandboxInfo[]> {
    return JSON.parse((await this.request('GET', '/sandboxes')).toString());
  }

  /** Your MCP plugins, with the tools that each one allows. */
  async plugins(): Promise<PluginInfo[]> {
    return JSON.parse((await this.request('GET', '/plugins')).toString());
  }

  /** Warnings about unusual behavior of all sandboxes, oldest first. */
  async alerts(): Promise<Alert[]> {
    return JSON.parse((await this.request('GET', '/alerts')).toString());
  }

  /** Delete the image disks that no sandbox uses. Returns their paths. */
  async prune(): Promise<string[]> {
    return JSON.parse((await this.request('POST', '/prune')).toString()).removed;
  }
}

/** A command in the background. Get it from `sandbox.startJob()`. */
export class Job {
  /** @internal */
  constructor(
    private readonly sandbox: Sandbox,
    readonly id: number,
  ) {}

  async info(): Promise<JobInfo> {
    const job = (await this.sandbox.jobs()).find((j) => j.id === this.id);
    if (!job) throw new BoxvmError(`sandbox '${this.sandbox.name}' has no job ${this.id}`);
    return job;
  }

  /** What it wrote so far, at least the last 8 MiB. */
  async logs(): Promise<string> {
    return JSON.parse((await this.sandbox.call('GET', `/jobs/${this.id}/log`)).toString()).log;
  }

  /** Wait until it ends. Aborting only ends the waiting. */
  async wait(options: { signal?: AbortSignal } = {}): Promise<JobInfo> {
    for (;;) {
      options.signal?.throwIfAborted();
      const info = await this.info();
      if (info.state !== 'running') return info;
      await new Promise((resolve) => setTimeout(resolve, 500));
    }
  }

  async stop(): Promise<void> {
    await this.sandbox.call('DELETE', `/jobs/${this.id}`);
  }
}

/** One microVM. Get it from `Boxvm.create()` or `Boxvm.get()`. */
export class Sandbox {
  /** @internal */
  constructor(
    private readonly client: Boxvm,
    private current: string,
  ) {}

  get name(): string {
    return this.current;
  }

  private path(path: string): string {
    return `/sandboxes/${encodeURIComponent(this.name)}${path}`;
  }

  /** @internal */
  call(method: string, path = '', body?: unknown, signal?: AbortSignal): Promise<Buffer> {
    return this.client.request(method, this.path(path), body, signal);
  }

  /** Run a command and wait for it. A string runs in `sh`, an array runs as is. */
  async run(command: string | string[], options: RunOptions = {}): Promise<Result> {
    const { timeout = 120, check, signal, onOutput, ...rest } = options;
    const argv = typeof command === 'string' ? ['sh', '-c', command] : command;
    const body = { ...rest, command: argv, timeout_seconds: timeout };
    let result: Result;
    if (onOutput) {
      result = await this.stream(body, onOutput, signal);
    } else {
      const r = JSON.parse((await this.call('POST', '/exec', body, signal)).toString());
      result = { stdout: r.stdout, stderr: r.stderr, code: r.code, truncated: r.truncated, timedOut: r.timed_out };
    }
    if (check && result.code !== 0) throw new CommandError(result);
    return result;
  }

  private async stream(body: unknown, onOutput: NonNullable<RunOptions['onOutput']>, signal?: AbortSignal): Promise<Result> {
    const res = await this.client.open('POST', this.path('/exec/stream'), body, signal);
    const kept = { stdout: '', stderr: '' };
    let truncated = false;
    const take = (line: string): Result | undefined => {
      const e = JSON.parse(line);
      if (e.end) return { ...kept, code: e.end.code, truncated, timedOut: e.end.timed_out };
      const kind = 'stdout' in e ? 'stdout' : 'stderr';
      const room = (1 << 20) - kept[kind].length;
      kept[kind] += e[kind].slice(0, room);
      truncated ||= e[kind].length > room;
      onOutput(kind, e[kind]);
      return undefined;
    };
    const lost = (why: string) => (signal?.aborted ? signal.reason : new BoxvmError(`the boxvm server ended the connection${why}`));
    res.setEncoding('utf8');
    const chunks = res[Symbol.asyncIterator]();
    let rest = '';
    try {
      for (;;) {
        const next = await chunks.next().catch((e: Error) => {
          throw lost(`: ${e.message}`);
        });
        if (next.done) throw lost('');
        const lines = (rest + next.value).split('\n');
        rest = lines.pop()!;
        for (const line of lines) {
          const end = take(line);
          if (end) return end;
        }
      }
    } finally {
      res.destroy(); // which also ends a command that still runs
    }
  }

  /** Run a command in the background, without a time limit. While it runs, the sandbox does not count as idle. */
  async startJob(command: string | string[], options: JobOptions = {}): Promise<Job> {
    const argv = typeof command === 'string' ? ['sh', '-c', command] : command;
    return new Job(this, JSON.parse((await this.call('POST', '/jobs', { ...options, command: argv })).toString()).id);
  }

  /** All jobs, oldest first, also those that have ended. */
  async jobs(): Promise<JobInfo[]> {
    return JSON.parse((await this.call('GET', '/jobs')).toString());
  }

  job(id: number): Job {
    return new Job(this, id);
  }

  /** Copy a file or directory of this machine into `directory` of the sandbox. Needs `tar` on both sides. */
  async upload(source: string, directory: string): Promise<void> {
    const path = await realpath(source).catch((e: Error) => {
      throw new BoxvmError(e.message);
    });
    await withTemp(async (file) => {
      await tar(['-c', '-f', file, '-C', dirname(path), '--', basename(path)]);
      await this.call('PUT', `/archive?path=${encodeURIComponent(directory)}`, createReadStream(file));
    });
  }

  /** Copy a file or directory of the sandbox into `directory` of this machine. Needs `tar` on both sides. */
  async download(source: string, directory: string): Promise<void> {
    await withTemp(async (file) => {
      // Complete before anything is unpacked.
      const res = await this.client.open('GET', this.path(`/archive?path=${encodeURIComponent(source)}`));
      await pipeline(res, createWriteStream(file)).catch((e: Error) => {
        throw new BoxvmError(`the boxvm server ended the connection: ${e.message}`);
      });
      await mkdir(directory, { recursive: true });
      await tar(['-x', '--no-same-owner', '--no-same-permissions', '-f', file, '-C', directory]);
    });
  }

  /** Write a file, creating parent directories. `path` is absolute. */
  async writeFile(path: string, content: string | Uint8Array): Promise<void> {
    await this.call('PUT', `/files?path=${encodeURIComponent(path)}`, typeof content === 'string' ? Buffer.from(content) : content);
  }

  /** Read a file of up to 64 MiB. `path` is absolute. */
  readFile(path: string): Promise<Buffer> {
    return this.call('GET', `/files?path=${encodeURIComponent(path)}`);
  }

  /** Allow more connections, effective at once. */
  async allow(...rules: string[]): Promise<void> {
    await this.call('POST', '/net', { action: 'allow', rules });
  }

  /** Deny connections; wins over allow rules. */
  async deny(...rules: string[]): Promise<void> {
    await this.call('POST', '/net', { action: 'deny', rules });
  }

  async removeRules(...rules: string[]): Promise<void> {
    await this.call('POST', '/net', { action: 'remove', rules });
  }

  /** Recent connection attempts, oldest first. */
  async networkLog(): Promise<NetworkLogEntry[]> {
    return JSON.parse((await this.call('GET', '/net/log')).toString());
  }

  /** The settings as a `boxvm.toml`, for `create({ config })`. Has no values of variables. */
  async export(): Promise<string> {
    return JSON.parse((await this.call('GET', '/export')).toString()).config;
  }

  /** What happens when no rule matches. */
  async setNetworkDefault(action: 'allow' | 'deny'): Promise<void> {
    await this.call('POST', '/net', { action: 'default', rules: [action] });
  }

  /** Stop after this long without activity, such as `2h` or `never`. Applies at once. */
  async setIdleTimeout(timeout: string): Promise<void> {
    await this.call('POST', '/idle', { timeout });
  }

  /** Applies when it starts again; `restart` does that at once and ends its programs. A disk can only grow. */
  async resize(size: { cpus?: number; memory?: string; disk?: string; restart?: boolean }): Promise<void> {
    await this.call('POST', '/resize', size);
  }

  /** Add and remove ports, shared directories and variables. Variables apply to new commands, the rest when it starts again. */
  async update(changes: Changes): Promise<void> {
    const { unsetEnv: unset_env, ...rest } = changes;
    await this.call('POST', '/settings', { ...rest, unset_env });
  }

  /** Let it use the tools of these MCP plugins of yours, effective at once. */
  async allowPlugins(...plugins: string[]): Promise<void> {
    await this.call('POST', '/mcps', { action: 'allow', plugins });
  }

  async removePlugins(...plugins: string[]): Promise<void> {
    await this.call('POST', '/mcps', { action: 'remove', plugins });
  }

  /** CPU, memory, disk and network use. It must be running. */
  async stats(): Promise<Stats> {
    return JSON.parse((await this.call('GET', '/stats')).toString());
  }

  /** Warnings about unusual behavior, oldest first. */
  async alerts(): Promise<Alert[]> {
    return (await this.client.alerts()).filter((a) => a.sandbox === this.name);
  }

  async clearAlerts(): Promise<void> {
    await this.call('DELETE', '/alerts');
  }

  /** Whether a serious warning stops the sandbox. Applies at once. */
  async stopOnAlert(stop = true): Promise<void> {
    await this.call('POST', '/watch', { stop });
  }

  /** Kernel messages. */
  async console(): Promise<string> {
    return JSON.parse((await this.call('GET', '/console')).toString()).log;
  }

  /** Save the disk. The sandbox must be stopped, or is stopped and started again with `restart`. */
  async snapshot(name: string, options: { restart?: boolean } = {}): Promise<void> {
    await this.call('POST', '/snapshots', { ...options, name });
  }

  async snapshots(): Promise<SnapshotInfo[]> {
    return JSON.parse((await this.call('GET', '/snapshots')).toString());
  }

  /** Go back to a saved disk. What it has now is lost; settings stay as they are. */
  async restore(name: string, options: { restart?: boolean } = {}): Promise<void> {
    await this.call('POST', `/snapshots/${encodeURIComponent(name)}/restore`, options);
  }

  async deleteSnapshot(name: string): Promise<void> {
    await this.call('DELETE', `/snapshots/${encodeURIComponent(name)}`);
  }

  /**
   * A new sandbox with the same disk and settings, but no published ports. This one
   * must be stopped, unless you copy a `snapshot`, or is stopped and started again
   * with `restart`.
   */
  async fork(options: { name?: string; snapshot?: string; restart?: boolean } = {}): Promise<Sandbox> {
    const name = options.name ?? `sdk-${randomBytes(6).toString('hex')}`;
    await this.call('POST', '/fork', { ...options, name });
    return new Sandbox(this.client, name);
  }

  /** It must be stopped. */
  async rename(name: string): Promise<void> {
    await this.call('POST', '/rename', { name });
    this.current = name;
  }

  async start(): Promise<void> {
    await this.call('POST', '/start');
  }

  /** Shut down, keeping the disk. */
  async stop(): Promise<void> {
    await this.call('POST', '/stop');
  }

  /** Stop the sandbox and delete it with its disk. */
  async delete(): Promise<void> {
    await this.call('DELETE');
  }

  async [Symbol.asyncDispose](): Promise<void> {
    await this.delete();
  }
}
