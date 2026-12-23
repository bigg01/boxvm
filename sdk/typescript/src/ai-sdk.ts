/** Tools for the Vercel AI SDK. Needs `ai`. */
import { jsonSchema, tool, type ToolSet } from 'ai';
import type { Sandbox } from './client.js';
import { sandboxTools, type ToolOptions } from './tools.js';

export function tools(sandbox: Sandbox, options?: ToolOptions): ToolSet {
  return Object.fromEntries(
    sandboxTools(sandbox, options).map((t) => [
      t.name,
      tool({
        description: t.description,
        inputSchema: jsonSchema<Record<string, string>>(t.inputSchema),
        execute: (args, { abortSignal }) => t.run(args, abortSignal),
      }),
    ]),
  );
}
