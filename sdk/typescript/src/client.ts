import { spawn, type ChildProcess } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import * as http from 'node:http';
import * as https from 'node:https';
import { createInterface } from 'node:readline';
import type { Readable } from 'node:stream';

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
}

export interface SandboxInfo {
  name: string;
  status: string;
  image: string;
  cpus: number;
  memory_mib: number;
  disk_mib: number;
  network: { default: 'allow' | 'deny'; allow: string[]; deny: string[] };
}

export interface NetworkLogEntry {
  time: string;
  verdict: 'allow' | 'deny';
  host: string;
  port: number;
  ip: string | null;
  reason: string | null;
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
  request(method: string, path: string, body?: unknown, signal?: AbortSignal): Promise<Buffer> {
    const raw = body instanceof Uint8Array;
    const data = body === undefined ? undefined : raw ? body : Buffer.from(JSON.stringify(body));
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
          const chunks: Buffer[] = [];
          res.on('data', (c: Buffer) => chunks.push(c));
          res.on('error', fail);
          res.on('end', () => {
            const out = Buffer.concat(chunks);
            if (res.statusCode! < 300) return resolve(out);
            let message = out.toString() || res.statusMessage!;
            try {
              message = JSON.parse(message).error ?? message;
            } catch {}
            reject(new BoxvmError(message));
          });
        },
      );
      req.on('error', fail);
      req.end(data);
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
}

/** One microVM. Get it from `Boxvm.create()` or `Boxvm.get()`. */
export class Sandbox {
  /** @internal */
  constructor(
    private readonly client: Boxvm,
    readonly name: string,
  ) {}

  private call(method: string, path = '', body?: unknown, signal?: AbortSignal): Promise<Buffer> {
    return this.client.request(method, `/sandboxes/${encodeURIComponent(this.name)}${path}`, body, signal);
  }

  /** Run a command and wait for it. A string runs in `sh`, an array runs as is. */
  async run(command: string | string[], options: RunOptions = {}): Promise<Result> {
    const { timeout = 120, check, signal, ...rest } = options;
    const argv = typeof command === 'string' ? ['sh', '-c', command] : command;
    const r = JSON.parse((await this.call('POST', '/exec', { ...rest, command: argv, timeout_seconds: timeout }, signal)).toString());
    const result: Result = { stdout: r.stdout, stderr: r.stderr, code: r.code, truncated: r.truncated, timedOut: r.timed_out };
    if (check && result.code !== 0) throw new CommandError(result);
    return result;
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
