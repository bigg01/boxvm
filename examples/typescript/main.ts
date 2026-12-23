// (cd sdk/typescript && npm install) && cd examples/typescript && npm install && npm start
// Node 22.18 or later runs TypeScript directly.
import { Boxvm } from 'boxvm';

const boxvm = await Boxvm.connect();
const sandbox = await boxvm.create({ image: 'docker.io/library/alpine:3.22', allow: ['example.com:443'], memory: '512M' });
try {
  await sandbox.writeFile('/work/hello.sh', 'echo Hello from $(uname -sr)\n');
  const hello = await sandbox.run('sh /work/hello.sh', { check: true });
  console.log(hello.stdout.trim());

  await sandbox.run('wget -T5 -qO- https://example.com; wget -T5 -qO- https://example.org');
  for (const entry of await sandbox.networkLog()) console.log(entry.verdict, entry.host);
} finally {
  await sandbox.delete();
  await boxvm.close();
}
