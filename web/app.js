'use strict';
const $ = (id) => document.getElementById(id);
let info = {}, boxes = [], current = null, term = null, busy = new Set();
// The remote machine whose sandboxes are shown; empty is where the server runs them.
let place = sessionStorage.place || '', providers = [];

// The token arrives in the URL fragment, which browsers never send to servers.
const given = new URLSearchParams(location.hash.slice(1)).get('token');
if (given) {
  sessionStorage.token = given;
  history.replaceState(null, '', location.pathname);
}

function el(tag, props = {}, ...kids) {
  const e = Object.assign(document.createElement(tag), props);
  e.append(...kids);
  return e;
}

async function api(path, method = 'GET', body, host = place) {
  const r = await fetch('/api' + path, {
    method,
    headers: { Authorization: 'Bearer ' + (sessionStorage.token || ''), ...(host && { 'X-Boxvm-Host': host }), ...(body && { 'Content-Type': 'application/json' }) },
    body: body && JSON.stringify(body),
  });
  if (r.status === 401) {
    if (!$('login').open) $('login').showModal();
    throw new Error('Not connected');
  }
  const text = await r.text();
  let data;
  try { data = JSON.parse(text); } catch { data = { error: text }; }
  if (!r.ok) throw new Error(data.error || r.statusText);
  return data;
}

let toastTimer;
function toast(e) {
  $('toast').textContent = e.message || e;
  $('toast').hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { $('toast').hidden = true; }, 8000);
}

const box = () => boxes.find((b) => b.name === current);
const size = (m) => (m % 1024 ? `${m} MiB` : `${m / 1024} GiB`);

async function refresh() {
  const at = place, list = await api('/sandboxes');
  if (at !== place) return;
  boxes = list;
  if (current && !box()) select(null);
  render();
}

function render() {
  $('list').replaceChildren(...boxes.map((b) => {
    const e = el('button', { onclick: () => select(b.name) },
      el('i', { className: b.status, title: b.status }), el('span', { textContent: b.name }), el('small', { textContent: b.image.replace('docker.io/library/', '') }));
    if (b.name === current) e.setAttribute('aria-current', 'true');
    return e;
  }));
  const b = box();
  $('empty').hidden = !!b;
  $('detail').hidden = !b;
  if (!b) return;
  $('name').textContent = b.name;
  const ports = b.ports.map((p) => `port ${p.host} → ${p.guest}`);
  $('facts').textContent = [b.status, b.image, `${b.cpus} CPU`, size(b.memory_mib), ...ports].join(' · ');
  const on = b.status === 'running';
  $('toggle').textContent = busy.has(b.name) ? 'Working…' : on ? 'Stop' : 'Start';
  $('toggle').disabled = $('delete').disabled = busy.has(b.name);
  $('default').value = b.network.default;
  // Its value may be one that only the command line offers. An open menu stays as it is.
  if (document.activeElement !== $('idle')) {
    $('idle').replaceChildren(...[...new Set([b.idle_timeout, '15m', '1h', '4h', '1d', 'never'])].map((t) => el('option', { textContent: t })));
    $('idle').value = b.idle_timeout;
  }
  const rule = (action) => (r) => el('li', {},
    el('span', { className: 'verdict ' + action, textContent: action === 'allow' ? 'Allow' : 'Deny' }), el('code', { textContent: r }),
    el('button', { textContent: 'Remove', onclick: () => net('remove', [r]) }));
  const rules = [...b.network.deny.map(rule('deny')), ...b.network.allow.map(rule('allow'))];
  $('rules').replaceChildren(...(rules.length ? rules : [el('li', { className: 'none', textContent: 'No rules' })]));
  $('mounts').replaceChildren(...(b.mounts.length ? [el('h3', { textContent: 'Shared directories' })] : []), ...b.mounts.map((m) => {
    const notes = [m.read_only && 'read-only', m.hide.length && `${m.hide.length} hidden`, m.protect.length && `${m.protect.length} protected`].filter(Boolean);
    return el('div', {}, el('code', { textContent: m.source + (m.target === m.source ? '' : ' → ' + m.target) }), notes.length ? ' ' : '', el('small', { textContent: notes.join(', ') }));
  }));
  if (on && !term && !busy.has(b.name)) openTerminal(b.name);
  if (!on) {
    closeTerminal();
    $('term-note').textContent = b.status === 'stopped' ? 'Start the sandbox to open a terminal' : `Sandbox is ${b.status}…`;
  }
}

function select(name) {
  if (name === current) return;
  closeTerminal();
  current = name;
  $('log').replaceChildren();
  render();
  loadLog();
}

function closeTerminal() {
  if (!term) return;
  const t = term;
  term = null;
  t.watch.disconnect();
  t.ws.close();
  t.x.dispose();
}

function openTerminal(name) {
  $('term-note').textContent = '';
  const x = new Terminal({ fontSize: 13, fontFamily: getComputedStyle(document.documentElement).getPropertyValue('--mono'), theme: { background: '#101413', foreground: '#dfe6e3' }, cursorBlink: true });
  const fit = new FitAddon.FitAddon();
  x.loadAddon(fit);
  x.open($('term'));
  fit.fit();
  const ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/ws/${encodeURIComponent(name)}${place && '?host=' + encodeURIComponent(place)}`);
  ws.binaryType = 'arraybuffer';
  const enc = new TextEncoder();
  const resize = () => ws.readyState === 1 && ws.send(`${x.rows},${x.cols}`);
  ws.onopen = () => { ws.send(sessionStorage.token || ''); resize(); x.focus(); };
  ws.onmessage = (m) => x.write(typeof m.data === 'string' ? m.data : new Uint8Array(m.data));
  x.onData((d) => ws.readyState === 1 && ws.send(enc.encode(d)));
  x.onResize(resize);
  const watch = new ResizeObserver(() => fit.fit());
  watch.observe($('term'));
  const me = (term = { x, ws, watch });
  ws.onclose = () => {
    if (term !== me) return;
    x.write('\r\n\x1b[2mSession ended. Press Enter for a new one.\x1b[0m');
    x.onData((d) => { if (d === '\r' && term === me) { closeTerminal(); render(); } });
  };
}

async function loadLog() {
  const name = current, at = place, b = box();
  if (!b || (info.backend === 'kubernetes' && b.status !== 'running')) return;
  const log = await api(`/sandboxes/${name}/net/log`);
  if (name !== current || at !== place) return;
  // Repeats are common; show each destination once, newest first.
  const seen = new Map();
  for (const l of log.reverse()) {
    const k = `${l.verdict} ${l.host}:${l.port} ${l.reason || ''}`;
    if (seen.has(k)) seen.get(k).n++;
    else seen.set(k, { ...l, n: 1 });
  }
  const rows = [...seen.values()].slice(0, 60).map((l) => {
    const dest = `${l.host.includes(':') ? `[${l.host}]` : l.host}:${l.port}`;
    const time = new Date(l.time).toLocaleTimeString();
    const policy = l.verdict === 'deny' && /no allow rule|explicit/.test(l.reason || '') && !/TLS/.test(l.reason);
    return el('li', {},
      el('span', { className: 'verdict ' + l.verdict, textContent: l.verdict === 'deny' ? 'Denied' : 'OK' }),
      el('code', { textContent: dest }, el('small', { textContent: [time, l.n > 1 && `${l.n} times`, l.reason].filter(Boolean).join(' · ') })),
      ...(policy && !b.network.allow.includes(dest) ? [el('button', { textContent: 'Allow', onclick: () => net('allow', [dest]) })] : []));
  });
  $('log').replaceChildren(...(rows.length ? rows : [el('li', { className: 'none', textContent: 'No connection attempts yet' })]));
}

async function net(action, rules) {
  try {
    await api(`/sandboxes/${current}/net`, 'POST', { action, rules });
    await refresh();
    await loadLog();
    return true;
  } catch (e) { toast(e); render(); return false; }
}

async function act(name, fn) {
  busy.add(name);
  render();
  try { await fn(); } catch (e) { toast(e); }
  busy.delete(name);
  await refresh().catch(toast);
}

$('toggle').onclick = () => {
  const b = box();
  act(b.name, () => api(`/sandboxes/${b.name}/${b.status === 'running' ? 'stop' : 'start'}`, 'POST'));
};
$('delete').onclick = () => {
  const name = current;
  if (confirm(`Delete ${name} and everything on its disk?`)) act(name, () => { closeTerminal(); return api(`/sandboxes/${name}`, 'DELETE'); });
};
// Ways to reach a sandbox from outside this page: [title, note, text].
function snippets(b) {
  const k8s = info.backend === 'kubernetes', n = b.name;
  const cli = 'boxvm' + (k8s ? ' --k8s' : place && ` --host=${place}`);
  const list = (a) => a.join(', ') || 'none';
  const env = k8s ? 'Run it with BOXVM_K8S=true. ' : '';
  return [
    ['Terminal', 'Opens a shell, and starts the sandbox if needed.', `${cli} shell ${n}`],
    ['Run one command', '', `${cli} exec ${n} -- uname -a`],
    ['VS Code or VSCodium', 'Needs the Remote - SSH extension. The first time, this installs an SSH server in the sandbox.', `${cli} code ${n}`],
    ['SSH', 'Prints an address for ssh, scp and other editors.', `${cli} code --editor none ${n}`],
    ['Python SDK', env, `from boxvm import Boxvm

with Boxvm(${place && `host="${place}"`}) as boxvm:
    sandbox = boxvm.get("${n}")
    print(sandbox.run("uname -a").stdout)`],
    ['TypeScript SDK', env, `import { Boxvm } from 'boxvm';

const boxvm = await Boxvm.connect(${place && `{ host: '${place}' }`});
const sandbox = await boxvm.get('${n}');
console.log((await sandbox.run('uname -a')).stdout);
await boxvm.close();`],
    ['Description', 'For a ticket, a chat or a prompt.', [
      `boxvm sandbox "${n}"${k8s ? ' on Kubernetes' : place && ` on ${place}`}`,
      `- Image: ${b.image}`,
      `- Size: ${b.cpus} CPU, ${size(b.memory_mib)} memory`,
      `- Network: ${b.network.default} by default; allowed: ${list(b.network.allow)}; denied: ${list(b.network.deny)}`,
      `- Shared directories: ${list(b.mounts.map((m) => `${m.source} as ${m.target}${m.read_only ? ' (read-only)' : ''}`))}`,
      `- Published ports: ${list(b.ports.map((p) => `${p.host} to ${p.guest}`))}`,
      `- Open a shell: ${cli} shell ${n}`,
    ].join('\n')],
  ];
}

async function copy(text, button) {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    // Browsers offer the clipboard API only on HTTPS and localhost.
    const t = el('textarea', { value: text });
    button.after(t);
    t.select();
    const ok = document.execCommand('copy');
    t.remove();
    if (!ok) return toast('Could not copy. Select the text instead.');
  }
  button.textContent = 'Copied';
  setTimeout(() => { button.textContent = 'Copy'; }, 1500);
}

$('connect').onclick = () => {
  const b = box();
  $('connect-name').textContent = b.name;
  $('connect-where').textContent = 'Run these on a computer where boxvm is installed' + (info.backend === 'kubernetes' ? ' and kubectl uses this cluster.' : place ? ` and knows the machine ${place}.` : ': the one that runs this web UI.');
  $('snippets').replaceChildren(...snippets(b).map(([title, note, text]) => el('section', {},
    el('header', {}, el('h3', { textContent: title }), el('button', { textContent: 'Copy', ariaLabel: `Copy: ${title}`, onclick: (e) => copy(text, e.target) })),
    ...(note ? [el('p', { textContent: note })] : []), el('pre', { textContent: text }))));
  $('connections').showModal();
};
$('connect-close').onclick = () => $('connections').close();
$('idle').onchange = (e) => {
  const timeout = e.target.value;
  e.target.blur();
  act(current, () => api(`/sandboxes/${current}/idle`, 'POST', { timeout }));
};
$('default').onchange = (e) => net('default', [e.target.value]);
$('add-rule').onsubmit = async (e) => {
  e.preventDefault();
  const f = e.target;
  if (await net(f.action.value, [f.rule.value.trim()])) f.rule.value = '';
};
$('new').onclick = () => { $('create-error').textContent = ''; $('create').showModal(); };
// What a template sets stays in force; the fields below add to it or replace it.
function showTemplate() {
  const p = info.profiles.find((p) => p.name === $('template').value);
  $('template-hint').textContent = p ? `${p.description}. Network: ${p.allow.join(' ') || 'none'}` : 'Image and permissions to start from';
  $('image-hint').textContent = `Any container image. Default: ${(p?.image || info.default_image).split('/').pop()}`;
}
$('template').onchange = showTemplate;
$('cancel').onclick = () => $('create').close();
$('create').querySelector('form').onsubmit = async (e) => {
  e.preventDefault();
  const f = new FormData(e.target);
  const text = (k) => f.get(k).trim();
  const lines = (k) => text(k).split(k === 'mounts' ? '\n' : /\s+/).map((s) => s.trim()).filter(Boolean);
  const req = { name: text('name'), allow: lines('allow'), mounts: lines('mounts'), ports: lines('ports') };
  for (const k of ['profile', 'image', 'memory', 'disk', 'idle_timeout']) if (text(k)) req[k] = text(k);
  if (text('cpus')) req.cpus = +text('cpus');
  $('submit').disabled = true;
  $('submit').textContent = 'Creating…';
  $('create-error').textContent = '';
  try {
    await api('/sandboxes', 'POST', req);
    $('create').close();
    e.target.reset();
    showTemplate();
    await refresh();
    select(req.name);
  } catch (err) { $('create-error').textContent = err.message; }
  $('submit').disabled = false;
  $('submit').textContent = 'Create sandbox';
};
// ---- Remote machines ----
let hostTimer;
async function loadHosts() {
  const hosts = await api('/hosts', 'GET', undefined, '');
  if (place && !hosts.some((h) => h.name === place)) return usePlace('');
  $('place').replaceChildren(el('option', { value: '', textContent: 'This machine' }), ...hosts.filter((h) => h.state === 'ready').map((h) => el('option', { value: h.name, textContent: h.name })));
  $('place').value = place;
  $('hosts').replaceChildren(...(hosts.length ? hosts.map(hostRow) : [el('li', { className: 'none', textContent: 'None yet. Sandboxes run on this machine.' })]));
}
function hostRow(h) {
  const on = h.status === 'running', working = busy.has('host ' + h.name);
  const button = (textContent, onclick, className = '') => el('button', { textContent, onclick, className, disabled: working });
  const run = (path, method) => async () => {
    busy.add('host ' + h.name);
    for (const b of row.querySelectorAll('button')) b.disabled = true;
    try { await api('/hosts/' + h.name + path, method, undefined, ''); } catch (e) { $('host-error').textContent = e.message; }
    busy.delete('host ' + h.name);
    loadHosts().catch(toast);
  };
  const ask = h.provider ? `Delete ${h.name} (${h.address}) at the provider, with all its sandboxes?` : `Forget ${h.name}? The machine and its sandboxes stay.`;
  const row = el('li', {},
    el('span', {}, el('b', { textContent: h.name }), el('small', { textContent: [working ? 'working…' : h.status, h.provider, h.address, h.message].filter(Boolean).join(' · ') })),
    ...(h.state === 'ready' ? [
      ...(on && h.name !== place ? [button('Use', () => { $('machines').close(); usePlace(h.name); })] : []),
      ...(h.provider ? [button(on ? 'Stop' : 'Start', run(on ? '/stop' : '/start', 'POST'))] : [])] : []),
    ...(h.state === 'failed' ? [button('Try again', run('/setup', 'POST'))] : []),
    ...(h.state === 'creating' ? [] : [button(h.provider ? 'Delete' : 'Forget', () => { if (confirm(ask)) run('', 'DELETE')(); }, 'danger')]));
  return row;
}
function usePlace(name) {
  select(null);
  place = sessionStorage.place = name;
  boxes = [];
  render();
  boot();
}
function showProvider() {
  const p = providers.find((p) => p.name === $('provider').value);
  $('provider-note').textContent = p ? p.note.replaceAll('`', '') : 'A Linux machine with KVM that you reach with your SSH key, as root or with sudo without a password. boxvm installs what it needs there. Connect to it once with ssh first, so that its host key is known.';
  $('host-options').replaceChildren(...(p ? p.options.map((o) => el('label', {}, o.name.replace('_', ' '), el('input', { name: 'option ' + o.name, placeholder: o.default, autocomplete: 'off', spellcheck: false }), el('small', { textContent: o.help })))
    : [el('label', {}, 'Address', el('input', { name: 'address', required: true, placeholder: 'root@203.0.113.7', autocomplete: 'off', spellcheck: false }))]));
  $('host-error').textContent = p?.missing ? `Not usable yet: ${p.missing}` : '';
  $('add-host-submit').disabled = !!p?.missing;
  $('add-host-submit').textContent = p ? 'Create machine' : 'Add machine';
}
$('provider').onchange = showProvider;
$('place').onchange = (e) => usePlace(e.target.value);
$('manage').onclick = async () => {
  $('machines').showModal();
  hostTimer = setInterval(() => loadHosts().catch(() => {}), 5000);
  try {
    providers = await api('/providers', 'GET', undefined, '');
    $('provider').replaceChildren(el('option', { value: '', textContent: 'A machine I already have' }), ...providers.map((p) => el('option', { value: p.name, textContent: p.title })));
    showProvider();
    await loadHosts();
  } catch (e) { $('host-error').textContent = e.message; }
};
$('machines-close').onclick = () => $('machines').close();
$('machines').onclose = () => clearInterval(hostTimer);
$('add-host').onsubmit = async (e) => {
  e.preventDefault();
  const f = new FormData(e.target), req = { name: f.get('name') };
  if (f.get('provider')) {
    req.provider = f.get('provider');
    req.options = {};
    for (const [k, v] of f) if (k.startsWith('option ') && v.trim()) req.options[k.slice(7)] = v.trim();
  } else req.address = f.get('address').trim();
  $('host-error').textContent = '';
  $('add-host-submit').disabled = true;
  try {
    await api('/hosts', 'POST', req, '');
    e.target.elements.name.value = '';
  } catch (err) { $('host-error').textContent = err.message; }
  $('add-host-submit').disabled = false;
  loadHosts().catch(toast);
};

$('login').querySelector('form').onsubmit = (e) => { sessionStorage.token = new FormData(e.target).get('token').trim(); e.target.reset(); boot(); };
$('login').oncancel = (e) => e.preventDefault();

async function boot() {
  try {
    info = await api('/info');
    $('backend').textContent = info.backend === 'kubernetes' ? 'Kubernetes' : '';
    $('place-row').hidden = info.backend === 'kubernetes';
    if (info.backend !== 'kubernetes') loadHosts().catch(toast);
    $('version').textContent = `boxvm ${info.version}`;
    $('author').textContent = info.author;
    $('presets').replaceChildren(...info.presets.map((p) => el('option', { value: p.name, label: p.hosts.join(', ') })));
    $('template').replaceChildren(el('option', { value: '', textContent: 'None' }), ...info.profiles.map((p) => el('option', { value: p.name, textContent: p.name })));
    showTemplate();
    for (const e of document.querySelectorAll('.local')) e.hidden = info.backend !== 'local';
    await refresh();
    if (!current && boxes.length) select((boxes.find((b) => b.status === 'running') || boxes[0]).name);
  } catch (e) {
    if ($('login').open) return;
    toast(e);
    // A machine that is off or gone must not lock the page.
    if (place) usePlace('');
  }
}
boot();
setInterval(() => { if (!document.hidden && !$('login').open && info.backend) refresh().then(loadLog).catch(() => {}); }, 3000);
