/**
 * Tools for a model that works in one sandbox. The sandbox is fixed by the
 * developer: a model can use it, but cannot create others, mount directories or
 * change network rules.
 */
import { BoxvmError, type Sandbox } from './client.js';

/** A tool in the shape most model APIs use. `run` does not throw for tool errors. */
export interface Tool {
  name: string;
  description: string;
  inputSchema: {
    type: 'object';
    properties: Record<string, { type: 'string'; description: string }>;
    required: string[];
    additionalProperties: false;
  };
  run(args: Record<string, string>, signal?: AbortSignal): Promise<string>;
}

export interface ToolOptions {
  /** Seconds allowed for each command. Default: 120. */
  timeout?: number;
}

const SHOWN = 40_000;

function clip(text: string): string {
  if (text.length <= SHOWN) return text;
  const half = SHOWN / 2; // errors tend to be at the end, so keep both ends
  return `${text.slice(0, half)}\n[... ${text.length - SHOWN} characters omitted ...]\n${text.slice(-half)}`;
}

/** Framework-neutral tools for `sandbox`. */
export function sandboxTools(sandbox: Sandbox, options: ToolOptions = {}): Tool[] {
  const tool = (name: string, description: string, params: Record<string, string>, run: Tool['run']): Tool => ({
    name,
    description,
    inputSchema: {
      type: 'object',
      properties: Object.fromEntries(Object.entries(params).map(([k, d]) => [k, { type: 'string', description: d }])),
      required: Object.keys(params),
      additionalProperties: false,
    },
    async run(args, signal) {
      const missing = Object.keys(params).filter((p) => args?.[p] === undefined);
      if (missing.length) return `error: missing ${missing.join(', ')}`;
      try {
        return await run(args, signal);
      } catch (e) {
        if (e instanceof BoxvmError) return `error: ${e.message}`;
        throw e;
      }
    },
  });
  return [
    tool('run_command', 'Run a shell command in an isolated Linux sandbox and return its output and exit code.', { command: 'Shell command, run with sh -c' }, async (a, signal) => {
      const r = await sandbox.run(a.command!, { timeout: options.timeout, signal });
      const out = [['stdout', r.stdout], ['stderr', r.stderr]].filter(([, v]) => v).map(([k, v]) => `--- ${k} ---\n${clip(v!)}`);
      return [`exit code: ${r.code}`, ...out].join('\n');
    }),
    tool('write_file', 'Write a text file in the sandbox, creating parent directories.', { path: 'Absolute path', content: 'File content' }, async (a) => {
      await sandbox.writeFile(a.path!, a.content!);
      return `wrote ${a.path}`;
    }),
    tool('read_file', 'Read a text file from the sandbox.', { path: 'Absolute path' }, async (a) => clip((await sandbox.readFile(a.path!)).toString())),
    tool('network_log', 'Show recent connection attempts of the sandbox and why any were denied. Check this when a download fails.', {}, async () =>
      clip((await sandbox.networkLog()).map((e) => JSON.stringify(e)).join('\n')) || 'no connection attempts'),
  ];
}
