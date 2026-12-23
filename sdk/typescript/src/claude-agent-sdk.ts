/** In-process MCP server for the Claude Agent SDK. Needs `@anthropic-ai/claude-agent-sdk` and `zod`. */
import { createSdkMcpServer, tool, type McpSdkServerConfigWithInstance } from '@anthropic-ai/claude-agent-sdk';
import { z } from 'zod';
import type { Sandbox } from './client.js';
import { sandboxTools, type ToolOptions } from './tools.js';

/** For `query({ options: { mcpServers: { sandbox: server(sandbox) } } })`. */
export function server(sandbox: Sandbox, options?: ToolOptions): McpSdkServerConfigWithInstance {
  return createSdkMcpServer({
    name: 'sandbox',
    tools: sandboxTools(sandbox, options).map((t) =>
      tool(
        t.name,
        t.description,
        Object.fromEntries(Object.entries(t.inputSchema.properties).map(([k, p]) => [k, z.string().describe(p.description)])),
        async (args) => ({ content: [{ type: 'text' as const, text: await t.run(args as Record<string, string>) }] }),
      ),
    ),
  });
}
