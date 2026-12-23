// Runs against real sandboxes. `boxvm` must be in PATH; build first.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { after, before, test } from 'node:test';
import { Boxvm, BoxvmError, CommandError, sandboxTools } from 'boxvm';

const image = 'docker.io/library/alpine:3.22';
let boxvm, sandbox;
before(async () => {
  boxvm = await Boxvm.connect();
  sandbox = await boxvm.create({ image, memory: '512M', env: { FOO: 'bar' } });
});
after(async () => {
  await sandbox?.delete();
  await boxvm?.close();
});

test('run', async () => {
  const r = await sandbox.run('echo $FOO $X; cat; echo oops >&2; exit 3', { stdin: 'in', env: { X: 'a b' }, workdir: '/tmp' });
  assert.deepEqual(r, { stdout: 'bar a b\nin', stderr: 'oops\n', code: 3, truncated: false, timedOut: false });
  assert.equal((await sandbox.run(['echo', '$FOO'])).stdout, '$FOO\n');
  await assert.rejects(sandbox.run('exit 9', { check: true }), (e) => e instanceof CommandError && e.result.code === 9);
});

test('timeout and abort kill the command', async () => {
  assert.equal((await sandbox.run('sleep 31', { timeout: 1 })).timedOut, true);
  await assert.rejects(sandbox.run('sleep 32', { signal: AbortSignal.timeout(500) }), { name: 'TimeoutError' });
  await new Promise((r) => setTimeout(r, 1000));
  assert.equal((await sandbox.run("pgrep -f 'sleep 3[12]'")).stdout, '');
});

test('binary files', async () => {
  const data = Buffer.alloc(5_000_000, Uint8Array.from({ length: 256 }, (_, i) => i));
  await sandbox.writeFile('/a b/ü&?.bin', data);
  assert.ok((await sandbox.readFile('/a b/ü&?.bin')).equals(data));
  await assert.rejects(sandbox.readFile('/missing'), /no such file/i);
});

test('network rules', async () => {
  const s = await boxvm.create({ image, memory: '512M' });
  try {
    const get = async () => (await s.run("wget -T8 -qO- http://example.com | grep -c '<title>'")).stdout === '1\n';
    assert.equal(await get(), false);
    assert.equal((await s.networkLog()).at(-1).verdict, 'deny');
    await s.allow('example.com:80');
    assert.equal(await get(), true);
  } finally {
    await s[Symbol.asyncDispose]();
  }
  await assert.rejects(boxvm.get(s.name), BoxvmError);
});

test('clone and export', async () => {
  const s = await boxvm.create({ image: 'docker.io/alpine/git:latest', memory: '256M', clone: 'octocat/Hello-World', branch: 'test', depth: 1, cloneDir: '/src' });
  let again;
  try {
    assert.equal((await s.run('pwd; git branch --show-current')).stdout, '/src\ntest\n');
    again = await boxvm.create({ config: await s.export(), allow: ['example.com'] });
    assert.equal((await again.run('pwd; git branch --show-current')).stdout, '/src\ntest\n');
  } finally {
    await s.delete();
    await again?.delete();
  }
});

test('errors', async () => {
  await assert.rejects(boxvm.create({ image, allow: ['@nope'] }), /unknown preset/);
  await assert.rejects(Boxvm.connect({ binary: 'does-not-exist' }), /installed/);
});

test('a program that forgets to close still exits', () => {
  execFileSync(process.execPath, ['--input-type=module', '-e', "import { Boxvm } from 'boxvm'; await (await Boxvm.connect()).list();"], { timeout: 8000, cwd: import.meta.dirname });
});

test('neutral tools', async () => {
  const t = Object.fromEntries(sandboxTools(sandbox).map((t) => [t.name, t]));
  await t.write_file.run({ path: '/n/x', content: 'hey' });
  assert.equal(await t.read_file.run({ path: '/n/x' }), 'hey');
  assert.match(await t.read_file.run({ path: '/missing' }), /^error:/);
  assert.match(await t.run_command.run({}), /missing command/);
});

test('AI SDK', async () => {
  const { tools } = await import('boxvm/ai-sdk');
  assert.match(await tools(sandbox).run_command.execute({ command: 'echo ai' }, { toolCallId: '1', messages: [] }), /ai/);
});
test('LangChain', async () => {
  const { tools } = await import('boxvm/langchain');
  assert.match(await tools(sandbox)[0].invoke({ command: 'echo lc' }), /lc/);
});
test('OpenAI Agents SDK', async () => {
  const { tools } = await import('boxvm/openai-agents');
  const { RunContext } = await import('@openai/agents');
  assert.match(await tools(sandbox)[0].invoke(new RunContext(), JSON.stringify({ command: 'echo oa' })), /oa/);
});
test('Claude Agent SDK', async () => {
  const { server } = await import('boxvm/claude-agent-sdk');
  assert.equal(server(sandbox).type, 'sdk');
});
