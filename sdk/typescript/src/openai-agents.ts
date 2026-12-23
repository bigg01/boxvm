/** Tools for the OpenAI Agents SDK. Needs `@openai/agents`. */
import { tool, type FunctionTool } from '@openai/agents';
import type { Sandbox } from './client.js';
import { sandboxTools, type ToolOptions } from './tools.js';

export function tools(sandbox: Sandbox, options?: ToolOptions): FunctionTool<any, any, any>[] {
  return sandboxTools(sandbox, options).map((t) =>
    tool({ name: t.name, description: t.description, parameters: t.inputSchema, strict: true, execute: (args) => t.run(args as Record<string, string>) }),
  );
}
