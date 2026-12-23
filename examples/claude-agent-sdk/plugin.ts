// Claude Agent SDK with the boxvm plugin. Same as plugin.py, in TypeScript.
//
//   cd examples/claude-agent-sdk && npm install && npm start
import { query } from '@anthropic-ai/claude-agent-sdk';
import { mkdtempSync, readdirSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const project = mkdtempSync(join(tmpdir(), 'boxvm-plugin-'));
const messages = query({
  prompt: 'Which Python versions can run `print(f"{"a"}")`? Try 3.11 and 3.13, each in its own boxvm sandbox. Answer in one sentence.',
  options: {
    plugins: [{ type: 'local', path: join(import.meta.dirname, '../../plugins/boxvm') }],
    cwd: project, // the only directory the agent may share with a sandbox
    tools: ['Skill'], // no shell or file tools on this machine
    allowedTools: ['Skill', 'mcp__plugin_boxvm_boxvm'],
    settingSources: [],
  },
});
for await (const message of messages) {
  if (message.type === 'system' && message.subtype === 'init') {
    console.log('tools:', message.tools.map((t) => t.split('__').at(-1)).join(', '));
  } else if (message.type === 'assistant') {
    for (const block of message.message.content) {
      if (block.type === 'tool_use') console.log('>', block.name.split('__').at(-1), JSON.stringify(block.input));
    }
  } else if (message.type === 'result') {
    console.log(message.subtype === 'success' ? message.result : message.subtype);
  }
}
console.log('files:', readdirSync(project));
