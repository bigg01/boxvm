// Runs against real sandboxes. `boxvm` must be in PATH; build first.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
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

test('output while it runs', async () => {
  const seen = [];
  const r = await sandbox.run('echo a; sleep 2; echo é >&2; exit 4', { onOutput: (kind, text) => seen.push([kind, text, Date.now()]) });
  assert.deepEqual(r, { stdout: 'a\n', stderr: 'é\n', code: 4, truncated: false, timedOut: false });
  assert.deepEqual(seen.map((s) => s.slice(0, 2)), [['stdout', 'a\n'], ['stderr', 'é\n']]);
  assert.ok(seen[1][2] - seen[0][2] > 1000);
  assert.ok((await sandbox.run('sleep 30', { timeout: 1, onOutput() {} })).timedOut);
  await assert.rejects(sandbox.run('echo x; exec sleep 5432', { onOutput() { throw new Error('mine'); } }), /mine/);
  await assert.rejects(sandbox.run('exec sleep 5432', { onOutput() {}, signal: AbortSignal.timeout(1000) }), { name: 'TimeoutError' });
  await new Promise((r) => setTimeout(r, 2000));
  assert.equal((await sandbox.run("pgrep -f 'sleep 543[2]'")).stdout, '');
});

test('alerts', async () => {
  const s = await boxvm.create({ image, memory: '256M' });
  try {
    await s.run('for i in 1 2 3 4 5; do wget -T2 -qO- http://10.9.8.$i; done');
    assert.deepEqual((await s.alerts()).map((a) => [a.kind, a.serious]), [['private-network', true]]);
    await s.clearAlerts();
    assert.deepEqual(await s.alerts(), []);
    await s.stopOnAlert();
  } finally {
    await s.delete();
  }
});

test('jobs', async () => {
  const job = await sandbox.startJob('echo $J; sleep 1; echo done; exit 5', { env: { J: 'hey' } });
  assert.equal((await job.info()).state, 'running');
  assert.equal((await job.wait()).code, 5);
  assert.equal(await job.logs(), 'hey\ndone\n');
  const other = await sandbox.startJob(['sleep', '1000']);
  await other.stop();
  assert.equal((await sandbox.job(other.id).info()).state, 'stopped');
});

test('directories', async () => {
  const d = mkdtempSync(join(tmpdir(), 'boxvm-test-'));
  try {
    mkdirSync(join(d, 'in/sub'), { recursive: true });
    const data = Buffer.alloc(70 << 20, 'abcdefg');
    writeFileSync(join(d, 'in/sub/f'), data);
    await sandbox.upload(join(d, 'in'), '/up/here');
    await sandbox.download('/up/here/in', join(d, 'out'));
    assert.ok(readFileSync(join(d, 'out/in/sub/f')).equals(data));
    await assert.rejects(sandbox.download('/missing', d), /no such file/i);
    await assert.rejects(sandbox.upload(join(d, 'missing'), '/up'), /no such file/i);
  } finally {
    rmSync(d, { recursive: true });
  }
});

test('change and copy', async () => {
  const s = await boxvm.create({ image, memory: '256M', disk: '1G' });
  try {
    await s.run('echo one > /root/f; sync');
    await s.setIdleTimeout('2h');
    await s.setNetworkDefault('allow');
    await s.update({ env: { NEW: 'v' }, ports: ['18112:80'] });
    await s.resize({ cpus: 1, memory: '300M', disk: '2G', restart: true });
    const info = (await boxvm.list()).find((x) => x.name === s.name);
    assert.deepEqual([info.idle_timeout, info.network.default, info.memory_mib, info.disk_mib], ['2h', 'allow', 300, 2048]);
    assert.equal((await s.run('echo $NEW')).stdout, 'v\n');
    assert.equal((await s.stats()).memory_limit_bytes, 300 * 1048576);
    assert.equal(typeof (await s.console()), 'string');
    await assert.rejects(s.snapshot('a'), /running/);
    await s.snapshot('a', { restart: true });
    await s.run('echo two > /root/f; sync');
    await s.update({ unsetEnv: ['NEW'], unpublish: [18112] });
    await s.stop();
    const copies = [await s.fork(), await s.fork({ snapshot: 'a' })];
    assert.deepEqual(await Promise.all(copies.map(async (c) => (await c.run('cat /root/f')).stdout)), ['two\n', 'one\n']);
    await Promise.all(copies.map((c) => c.delete()));
    await s.restore('a');
    assert.equal((await s.run('cat /root/f; echo $NEW')).stdout, 'one\n\n');
    assert.deepEqual((await s.snapshots()).map((x) => x.name), ['a']);
    await s.deleteSnapshot('a');
    await s.stop();
    await s.rename(s.name + '-b');
    assert.equal((await s.run('hostname')).stdout, s.name + '\n');
  } finally {
    await s.delete();
  }
  assert.ok(Array.isArray(await boxvm.plugins()));
  await assert.rejects(sandbox.allowPlugins('does-not-exist'));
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
