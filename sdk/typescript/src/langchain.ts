/** Tools for LangChain and LangGraph. Needs `@langchain/core`. */
import { tool, type StructuredToolInterface } from '@langchain/core/tools';
import type { Sandbox } from './client.js';
import { sandboxTools, type ToolOptions } from './tools.js';

export function tools(sandbox: Sandbox, options?: ToolOptions): StructuredToolInterface[] {
  return sandboxTools(sandbox, options).map((t) =>
    tool((args, config) => t.run(args as Record<string, string>, config?.signal), { name: t.name, description: t.description, schema: t.inputSchema }),
  );
}
