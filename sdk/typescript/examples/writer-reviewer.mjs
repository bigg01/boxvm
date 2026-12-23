// Two Claude agents share one microVM: one writes code, the other tries to break it.
//
//   cd sdk/typescript && npm install && node examples/writer-reviewer.mjs
import { query } from '@anthropic-ai/claude-agent-sdk';
import { Boxvm } from 'boxvm';
import { server } from 'boxvm/claude-agent-sdk';

async function agent(sandbox, prompt) {
  const options = {
    mcpServers: { sandbox: server(sandbox) },
    allowedTools: ['mcp__sandbox'],
    tools: [], // none of the built-in tools, which act on this machine
    strictMcpConfig: true,
    settingSources: [],
  };
  for await (const m of query({ prompt, options })) {
    if (m.type === 'result') return m.subtype === 'success' ? m.result : m.subtype;
  }
}

const boxvm = await Boxvm.connect();
const sandbox = await boxvm.create({ image: 'docker.io/library/node:24-slim', memory: '1G' });
try {
  console.log('writer:  ', await agent(sandbox, 'Write /work/duration.mjs exporting parse(text), which turns "1h 30m" or "45s" into seconds and throws on bad input. Add node:test tests in /work/duration.test.mjs and make them pass. Answer in one sentence.'));
  console.log('reviewer:', await agent(sandbox, 'Review /work/duration.mjs. Try at most eight unusual inputs, fix any real bug and add a test for it. Run the tests. Answer in at most two sentences.'));
  // Do not take the agents' word for it.
  const check = await sandbox.run('node --test duration.test.mjs', { workdir: '/work' });
  console.log('verified:', check.code === 0);
} finally {
  await sandbox.delete();
  await boxvm.close();
}
