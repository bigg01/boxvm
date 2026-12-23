'use strict';
const $ = (id) => document.getElementById(id);
let info = {}, boxes = [], current = null, term = null, busy = new Set();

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

async function api(path, method = 'GET', body) {
  const r = await fetch('/api' + path, {
    method,
    headers: { Authorization: 'Bearer ' + (sessionStorage.token || ''), ...(body && { 'Content-Type': 'application/json' }) },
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
  boxes = await api('/sandboxes');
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
  const ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/ws/${encodeURIComponent(name)}`);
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
  const name = current, b = box();
  if (!b || (info.backend === 'kubernetes' && b.status !== 'running')) return;
  const log = await api(`/sandboxes/${name}/net/log`);
  if (name !== current) return;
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
$('default').onchange = (e) => net('default', [e.target.value]);
$('add-rule').onsubmit = async (e) => {
  e.preventDefault();
  const f = e.target;
  if (await net(f.action.value, [f.rule.value.trim()])) f.rule.value = '';
};
$('new').onclick = () => { $('create-error').textContent = ''; $('create').showModal(); };
$('cancel').onclick = () => $('create').close();
$('create').querySelector('form').onsubmit = async (e) => {
  e.preventDefault();
  const f = new FormData(e.target);
  const text = (k) => f.get(k).trim();
  const lines = (k) => text(k).split(k === 'mounts' ? '\n' : /\s+/).map((s) => s.trim()).filter(Boolean);
  const req = { name: text('name'), allow: lines('allow'), mounts: lines('mounts'), ports: lines('ports') };
  for (const k of ['image', 'memory', 'disk']) if (text(k)) req[k] = text(k);
  if (text('cpus')) req.cpus = +text('cpus');
  $('submit').disabled = true;
  $('submit').textContent = 'Creating…';
  $('create-error').textContent = '';
  try {
    await api('/sandboxes', 'POST', req);
    $('create').close();
    e.target.reset();
    await refresh();
    select(req.name);
  } catch (err) { $('create-error').textContent = err.message; }
  $('submit').disabled = false;
  $('submit').textContent = 'Create sandbox';
};
$('login').querySelector('form').onsubmit = (e) => { sessionStorage.token = new FormData(e.target).get('token').trim(); e.target.reset(); boot(); };
$('login').oncancel = (e) => e.preventDefault();

async function boot() {
  try {
    info = await api('/info');
    $('backend').textContent = info.backend === 'kubernetes' ? 'Kubernetes' : 'This machine';
    $('image-hint').textContent = `Any container image. Default: ${info.default_image.split('/').pop()}`;
    $('presets').replaceChildren(...info.presets.map((p) => el('option', { value: p.name, label: p.hosts.join(', ') })));
    for (const e of document.querySelectorAll('.local')) e.hidden = info.backend === 'kubernetes';
    await refresh();
    if (!current && boxes.length) select((boxes.find((b) => b.status === 'running') || boxes[0]).name);
  } catch (e) { if (!$('login').open) toast(e); }
}
boot();
setInterval(() => { if (!document.hidden && !$('login').open && info.backend) refresh().then(loadLog).catch(() => {}); }, 3000);
