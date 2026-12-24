'use strict';
const $ = (id) => document.getElementById(id);
let info = {}, boxes = [], current = null, splitting = false, watching = false, alerts = [], term = null, busy = new Set();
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

// ---- Usage ----
function bytes(n) {
  let i = 0;
  while (n >= 1000 && i < 4) { n /= 1024; i++; }
  return `${i && n < 100 ? n.toFixed(1) : Math.round(n)} ${['B', 'KiB', 'MiB', 'GiB', 'TiB'][i]}`;
}
const uptime = (s) => (s < 3600 ? `${Math.floor(s / 60)} min` : s < 86400 ? `${Math.floor(s / 3600)} h ${Math.floor(s / 60) % 60} min` : `${Math.floor(s / 86400)} d ${Math.floor(s / 3600) % 24} h`);

const POINTS = 120, EVERY = 5; // as the daemon samples
function chart(title, format) {
  const H = 44, svg = (tag, attrs) => {
    const e = document.createElementNS('http://www.w3.org/2000/svg', tag);
    for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
    return e;
  };
  const value = el('b'), note = el('small'), plot = svg('svg', { height: H, role: 'img' });
  const area = svg('path', { class: 'area' }), line = svg('path', { class: 'line' }), cross = svg('line', { class: 'cross', y1: 0, y2: H }), dot = svg('circle', { class: 'dot', r: 4 });
  plot.append(svg('line', { class: 'base', x1: 0, x2: '100%', y1: H - 1, y2: H - 1 }), area, line, cross, dot);
  $('usage').append(el('div', { className: 'chart' }, el('header', {}, el('span', { textContent: title }), value), plot, note));
  let data = [], top = 1, now = '', pointer = null;
  const draw = () => {
    const w = plot.clientWidth - 6, x = (i) => w - ((data.length - 1 - i) * w) / (POINTS - 1), y = (v) => H - 1 - (Math.min(v, top) / top) * (H - 7);
    const path = data.map((v, i) => `${i ? 'L' : 'M'}${x(i).toFixed(1)} ${y(v).toFixed(1)}`).join('');
    line.setAttribute('d', path);
    area.setAttribute('d', data.length > 1 ? `${path}L${x(data.length - 1)} ${H - 1}L${x(0)} ${H - 1}Z` : '');
    const last = data.length - 1, at = pointer === null ? last : Math.max(0, Math.min(last, Math.round(last - ((w - pointer) * (POINTS - 1)) / w)));
    cross.style.display = pointer === null || last < 0 ? 'none' : '';
    dot.style.display = last < 0 ? 'none' : '';
    if (last >= 0) {
      for (const k of ['x1', 'x2']) cross.setAttribute(k, x(at));
      dot.setAttribute('cx', x(at));
      dot.setAttribute('cy', y(data[at]));
    }
    const ago = (last - at) * EVERY;
    value.textContent = last < 0 ? '…' : pointer === null ? now : `${format(data[at])}, ${ago ? (ago < 60 ? `${ago} s ago` : `${Math.floor(ago / 60)} min ${ago % 60} s ago`) : 'now'}`;
    plot.setAttribute('aria-label', `${title}: ${now}`);
  };
  plot.onpointermove = (e) => { pointer = e.clientX - plot.getBoundingClientRect().left; draw(); };
  plot.onpointerleave = () => { pointer = null; draw(); };
  return (d, max, text) => { [data, top, note.textContent] = [d, max, text]; now = d.length ? format(d.at(-1)) : ''; draw(); };
}
const charts = {
  cpu: chart('CPU', (v) => `${v}%`),
  memory: chart('Memory', bytes),
  network: chart('Network', (v) => `${bytes(v)}/s`),
};
let started = {}; // the size that a running sandbox was started with
const disk = el('p', { id: 'disk' });
$('usage').append(disk);

async function loadUsage() {
  const name = current, at = place, b = box();
  if (!b) {
    if (!boxes.length) return;
    const all = new Map((await api('/stats')).map((s) => [s.name, s]));
    if (current || at !== place) return;
    const on = [...all.values()], sum = (k) => on.reduce((n, s) => n + s[k], 0);
    $('totals').textContent = on.length ? `${on.length} of ${boxes.length} running · ${bytes(sum('memory_bytes'))} memory · ${bytes(sum('disk_bytes'))} disk` : `None of ${boxes.length} running`;
    const focused = document.activeElement?.dataset?.box;
    $('usage-rows').replaceChildren(...boxes.map((b) => {
      const s = all.get(b.name), n = (textContent) => el('td', { className: 'n', textContent });
      const link = el('button', { textContent: b.name, onclick: () => select(b.name) });
      link.dataset.box = b.name;
      return el('tr', {}, el('td', {}, link), el('td', { textContent: b.status }),
        ...(s ? [`${s.cpu_percent}% of ${s.cpus}`, `${bytes(s.memory_bytes)} of ${bytes(s.memory_limit_bytes)}`, bytes(s.disk_bytes), bytes(s.received_bytes), bytes(s.sent_bytes), uptime(s.uptime_seconds)] : ['', '', '', '', '', '']).map(n));
    }));
    if (focused) $('usage-rows').querySelector(`[data-box="${focused}"]`)?.focus();
    return;
  }
  if (b.status !== 'running' || busy.has(name)) return;
  let s;
  try { s = await api(`/sandboxes/${name}/stats`); } catch (e) {
    if (name === current && at === place) $('usage').hidden = true; // for example started by an older version
    return;
  }
  if (name !== current || at !== place) return;
  $('usage').hidden = false; // first, because the charts measure themselves
  const h = (k) => s.history.map((x) => x[k]);
  started = { name, cpus: s.cpus, memory: s.memory_limit_bytes };
  showSize();
  const traffic = h('network_bytes_per_second'), peak = Math.max(0, ...traffic);
  charts.cpu(h('cpu_percent'), 100, `100% is all ${s.cpus} CPU${s.cpus > 1 ? 's' : ''}`);
  charts.memory(h('memory_bytes'), s.memory_limit_bytes, `Limit ${bytes(s.memory_limit_bytes)}. Memory the sandbox once used stays taken until it stops.`);
  charts.network(traffic, Math.max(peak, 10240), `Peak ${bytes(peak)}/s. Since the start: ${bytes(s.received_bytes)} received, ${bytes(s.sent_bytes)} sent`);
  disk.textContent = `Disk: ${bytes(s.disk_bytes)} changed since the image · Up ${uptime(s.uptime_seconds)}`;
}

const short = (mib) => (mib % 1024 ? `${mib}M` : `${mib / 1024}G`);
// Fields that somebody changed keep their text until it is saved or another sandbox is chosen.
function showSize() {
  const b = box(), f = $('size');
  if (!b) return;
  const now = { cpus: String(b.cpus), memory: short(b.memory_mib), disk: short(b.disk_mib) };
  for (const k of Object.keys(now)) {
    const i = f.elements[k];
    if (f.dataset.name !== b.name || i.value === i.dataset.saved) i.value = now[k];
    i.dataset.saved = now[k];
  }
  f.dataset.name = b.name;
  const working = busy.has(b.name), on = b.status === 'running';
  const waits = on && started.name === b.name && (started.cpus !== b.cpus || started.memory !== b.memory_mib * 1048576);
  $('size-save').disabled = working || !Object.keys(now).some((k) => f.elements[k].value.trim() !== now[k]);
  $('size-restart').hidden = !waits;
  $('size-restart').disabled = working;
  $('size-note').textContent = waits ? `Still running with ${started.cpus} CPU and ${bytes(started.memory)}. A restart applies the new size and ends its programs.` : on ? 'A new size applies when the sandbox starts again.' : '';
}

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
    const warned = alerts.filter((a) => a.sandbox === b.name).length;
    if (warned) e.append(el('b', { className: 'count', textContent: warned, title: `${warned} warning${warned === 1 ? '' : 's'}` }));
    if (b.name === current) e.setAttribute('aria-current', 'true');
    return e;
  }));
  const b = box();
  $('empty').hidden = !!b || boxes.length > 0;
  $('all').hidden = !!b || !boxes.length || splitting || watching;
  $('watching').hidden = !watching || !boxes.length;
  $('watch').hidden = !boxes.length;
  $('watch').setAttribute('aria-current', String(watching));
  renderAlerts();
  $('split').hidden = !splitting || !boxes.length;
  $('splits').hidden = !boxes.length;
  $('splits').setAttribute('aria-current', String(splitting));
  renderSplit();
  $('overview').hidden = !boxes.length;
  $('stop-all').disabled = !boxes.some((b) => b.status !== 'stopped' && !busy.has(b.name));
  $('delete-all').disabled = boxes.every((b) => busy.has(b.name));
  $('overview').setAttribute('aria-current', String(!b && !splitting && !watching));
  if (b?.status !== 'running') $('usage').hidden = true;
  $('detail').hidden = !b;
  if (!b) return;
  $('name').textContent = b.name;
  const ports = b.ports.map((p) => `port ${p.host} → ${p.guest}`);
  $('facts').textContent = [b.status, b.image, `${b.cpus} CPU`, size(b.memory_mib), ...ports].join(' · ');
  const on = b.status === 'running';
  $('toggle').textContent = busy.has(b.name) ? 'Working…' : on ? 'Stop' : 'Start';
  $('toggle').disabled = $('delete').disabled = busy.has(b.name);
  $('rename').hidden = $('fork').hidden = $('size-disk').hidden = document.querySelector('.keeps').hidden = info.backend === 'kubernetes';
  $('rename').disabled = on || busy.has(b.name);
  $('rename').title = on ? 'Stop the sandbox first' : '';
  $('fork').disabled = busy.has(b.name);
  // Directories and plugins belong to the computer that runs this page's server.
  for (const e of document.querySelectorAll('.here')) e.hidden = info.backend !== 'local' || !!place;
  if ($('add-setting').kind.selectedOptions[0].hidden) $('add-setting').kind.value = 'ports';
  showGiven(b);
  $('default').value = b.network.default;
  // Its value may be one that only the command line offers. An open menu stays as it is.
  if (document.activeElement !== $('idle')) {
    $('idle').replaceChildren(...[...new Set([b.idle_timeout, '15m', '1h', '4h', '1d', 'never'])].map((t) => el('option', { textContent: t })));
    $('idle').value = b.idle_timeout;
  }
  showSize();
  const rule = (action) => (r) => el('li', {},
    el('span', { className: 'verdict ' + action, textContent: action === 'allow' ? 'Allow' : 'Deny' }), el('code', { textContent: r }),
    el('button', { textContent: 'Remove', onclick: () => net('remove', [r]) }));
  const rules = [...b.network.deny.map(rule('deny')), ...b.network.allow.map(rule('allow'))];
  $('rules').replaceChildren(...(rules.length ? rules : [el('li', { className: 'none', textContent: 'No rules' })]));
  $('mounts').replaceChildren(...(b.mounts.length ? [el('h3', { textContent: 'Shared directories' })] : []), ...b.mounts.map((m) => {
    const notes = [m.read_only && 'read-only', m.hide.length && `${m.hide.length} hidden`, m.protect.length && `${m.protect.length} protected`].filter(Boolean);
    return el('div', {}, el('code', { textContent: m.source + (m.target === m.source ? '' : ' → ' + m.target) }), notes.length ? ' ' : '', el('small', { textContent: notes.join(', ') }));
  }));
  const seen = view(b);
  $('views').hidden = !on;
  for (const v of ['term', 'screen']) $(v).hidden = seen !== v;
  for (const v of $('views').querySelectorAll('[data-view]')) v.setAttribute('aria-pressed', String(v.dataset.view === seen)), v.hidden = !b.screen;
  $('tmux').hidden = seen !== 'term';
  $('tmux').setAttribute('aria-pressed', String(usesTmux(b.name)));
  $('screen-paste').hidden = $('screen-copy').hidden = seen !== 'screen';
  if (on && !busy.has(b.name)) {
    if (seen === 'screen') { if (!screenOf) openScreen(b.name); }
    else if (!term) openTerminal(b.name);
  }
  if (!on) {
    closeTerminal();
    $('term-note').textContent = b.status === 'stopped' ? `Start the sandbox to open ${b.screen ? 'its browser' : 'a terminal'}` : `Sandbox is ${b.status}…`;
  }
}

function select(name, split = false, watch = false) {
  if (name === current && split === splitting && watch === watching) return;
  closeTerminal();
  splitting = split;
  watching = watch;
  current = name;
  $('log').replaceChildren();
  for (const k of ['jobs', 'snapshots', 'plugins', 'console']) $(k).replaceChildren();
  $('usage').hidden = true;
  render();
  loadLog();
  loadUsage().catch(toast);
  loadMore().catch(toast);
}

const views = new Map(); // the view chosen for a sandbox with a screen
const view = (b) => (b.screen ? views.get(b.name) || 'screen' : 'term');
let screenOf = null; // the connection to the screen of the chosen sandbox

function closeScreen() {
  const s = screenOf;
  screenOf = null;
  s?.rfb?.disconnect();
  s?.ws?.close();
  $('screen').replaceChildren();
  $('screen-copy').disabled = true;
}

async function openScreen(name) {
  const me = (screenOf = {}), note = $('term-note');
  note.textContent = 'Starting the browser…';
  const { default: RFB } = await import('/novnc.js');
  if (screenOf !== me) return;
  const ws = (me.ws = new WebSocket(socket('screen', name)));
  ws.binaryType = 'arraybuffer';
  ws.addEventListener('close', (e) => {
    if (screenOf !== me) return;
    closeScreen();
    screenOf = me; // so that it does not start again by itself
    const again = el('button', { textContent: 'Open again', onclick: () => { screenOf = null; render(); } });
    if (view(box()) === 'screen') note.replaceChildren(el('span', { textContent: e.reason || 'The connection to the screen ended' }), again);
  });
  ws.onopen = () => {
    ws.send(sessionStorage.token || '');
    const rfb = (me.rfb = new RFB($('screen'), ws));
    rfb.scaleViewport = rfb.resizeSession = true;
    rfb.background = '#101413';
    rfb.addEventListener('connect', () => { if (screenOf === me) { note.textContent = ''; rfb.focus(); } });
    // The sandbox may not touch the clipboard by itself, so this waits for the button.
    rfb.addEventListener('clipboard', (e) => { me.copied = e.detail.text; $('screen-copy').disabled = !me.copied; });
  };
}

for (const v of $('views').querySelectorAll('[data-view]')) v.onclick = () => {
  views.set(current, v.dataset.view);
  $('term-note').textContent = '';
  if (screenOf && !screenOf.rfb) screenOf = null;
  render();
  (v.dataset.view === 'screen' ? screenOf?.rfb : term?.x)?.focus();
};
$('screen-copy').onclick = () => navigator.clipboard?.writeText(screenOf.copied).catch(toast);
$('screen-paste').onclick = async () => {
  try {
    if (!navigator.clipboard?.readText) throw new Error('Your browser gives the clipboard only to pages on localhost or with https');
    const text = await navigator.clipboard.readText(), rfb = screenOf?.rfb;
    if (!rfb || !text) return;
    rfb.clipboardPasteFrom(text);
    rfb.focus();
    rfb.sendKey(0xffe3, 'ControlLeft', true);
    rfb.sendKey(0x76, 'KeyV');
    rfb.sendKey(0xffe3, 'ControlLeft', false);
  } catch (e) { toast(e); }
};
const socket = (kind, name, options = {}) => `${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/${kind}/${encodeURIComponent(name)}?${new URLSearchParams({ ...(place && { host: place }), ...options })}`;

// Kept in the browser, so that a new visit comes back to the session.
const tmuxKey = (name) => `tmux ${place} ${name}`;
const usesTmux = (name) => localStorage.getItem(tmuxKey(name)) === 'on';
$('tmux').onclick = () => {
  if (!switchTmux(current, term)) return;
  endTerminal();
  render();
};
function switchTmux(name, t) {
  const on = !usesTmux(name);
  // A shell cannot move into tmux, so it ends. A tmux session goes on.
  if (on && t?.used && t.ws.readyState === 1 && !confirm('This opens a new session in tmux. The shell that is open now ends, with what runs in it. Continue?')) return false;
  if (on) localStorage.setItem(tmuxKey(name), 'on');
  else localStorage.removeItem(tmuxKey(name));
  return true;
}

function closeTerminal() {
  closeScreen();
  endTerminal();
}

function endTerminal() {
  if (!term) return;
  const t = term;
  term = null;
  disconnect(t);
}

function disconnect(t) {
  t.closed = true;
  t.watch.disconnect();
  t.ws.close();
  t.x.dispose();
}

function openTerminal(name) {
  $('term-note').textContent = '';
  term = connect($('term'), name, () => { endTerminal(); render(); });
}

/** A terminal of a sandbox in this element. `again` is called for a new session after its end. */
function connect(parent, name, again) {
  const x = new Terminal({ fontSize: 13, fontFamily: getComputedStyle(document.documentElement).getPropertyValue('--mono'), theme: { background: '#101413', foreground: '#dfe6e3' }, cursorBlink: true });
  const fit = new FitAddon.FitAddon();
  x.loadAddon(fit);
  x.open(parent);
  fit.fit();
  const ws = new WebSocket(socket('ws', name, usesTmux(name) ? { tmux: 'true' } : {}));
  ws.binaryType = 'arraybuffer';
  const enc = new TextEncoder();
  const resize = () => ws.readyState === 1 && ws.send(`${x.rows},${x.cols}`);
  ws.onopen = () => { ws.send(sessionStorage.token || ''); resize(); x.focus(); };
  ws.onmessage = (m) => x.write(typeof m.data === 'string' ? m.data : new Uint8Array(m.data));
  x.onData((d) => { me.used = true; if (ws.readyState === 1) ws.send(enc.encode(d)); });
  x.onResize(resize);
  const watch = new ResizeObserver(() => fit.fit());
  watch.observe(parent);
  const me = { x, ws, watch };
  ws.onclose = () => {
    if (me.closed) return;
    x.write('\r\n\x1b[2mSession ended. Press Enter for a new one.\x1b[0m');
    x.onData((d) => { if (d === '\r' && !me.closed) again(); });
  };
  return me;
}

// ---- Split view: terminals of several sandboxes ----
const panes = new Map(); // name -> { node, screen, tmux, t }
const splitKey = () => `split ${place}`;
const splitNames = () => JSON.parse(sessionStorage.getItem(splitKey()) || '[]');

function choose(name, on) {
  sessionStorage.setItem(splitKey(), JSON.stringify([...splitNames().filter((n) => n !== name), ...(on ? [name] : [])]));
  render();
}

function closePane(name) {
  const p = panes.get(name);
  panes.delete(name);
  disconnect(p.t);
  p.node.remove();
}

function openPane(name) {
  const p = { screen: el('div', { className: 'screen' }) };
  const start = () => { if (p.t) disconnect(p.t); p.t = connect(p.screen, name, start); };
  p.tmux = el('button', { textContent: 'tmux', title: $('tmux').title, onclick: () => { if (switchTmux(name, p.t)) { start(); render(); } } });
  p.node = el('div', { className: 'split-pane' }, el('header', {}, el('b', { textContent: name }), p.tmux,
    el('button', { textContent: '×', title: `Close ${name}`, ariaLabel: `Close ${name}`, onclick: () => choose(name, false) })), p.screen);
  panes.set(name, p);
  $('split-panes').append(p.node); // before the terminal, which measures itself
  start();
}

function renderSplit() {
  const on = splitting ? boxes.filter((b) => b.status === 'running' && !busy.has(b.name)).map((b) => b.name) : [];
  const show = splitNames().filter((n) => on.includes(n));
  for (const n of [...panes.keys()]) if (!show.includes(n)) closePane(n);
  if (!splitting) return;
  // All at once, so that the terminals start with their final size.
  $('split-panes').style.setProperty('--columns', Math.ceil(Math.sqrt(show.length)) || 1);
  for (const n of show) if (!panes.has(n)) openPane(n);
  for (const [n, p] of panes) p.tmux.setAttribute('aria-pressed', String(usesTmux(n)));
  const focused = document.activeElement?.dataset?.split;
  $('split-names').replaceChildren(...on.map((n) => {
    const b = el('button', { textContent: n, onclick: () => choose(n, !show.includes(n)) });
    b.setAttribute('aria-pressed', String(show.includes(n)));
    b.dataset.split = n;
    return b;
  }));
  if (focused) $('split-names').querySelector(`[data-split="${focused}"]`)?.focus();
  $('split-note').textContent = !on.length ? 'No sandbox is running. Start one first.' : show.length ? '' : 'Choose the running sandboxes to show side by side.';
  $('split-note').hidden = !$('split-note').textContent;
}

// ---- Warnings ----
let alertsOf = null, alertsShown = ''; // the place they are from
const alertKey = (a) => [a.sandbox, a.time, a.kind].join(' ');
async function loadAlerts() {
  const at = place, list = await api('/alerts');
  if (at !== place) return;
  const known = new Set(alerts.map(alertKey)), fresh = list.filter((a) => !known.has(alertKey(a)));
  // Not for those that were there when the page was opened.
  if (alertsOf === at && fresh.length) toast(`Warning: ${fresh.map((a) => `${a.sandbox} ${a.message}`).join('\n')}`);
  [alerts, alertsOf] = [list, at];
  render();
}
async function clearAlerts(names) {
  try { await Promise.all(names.map((n) => api(`/sandboxes/${n}/alerts`, 'DELETE'))); } catch (e) { toast(e); }
  await loadAlerts().catch(toast);
}
function renderAlerts() {
  $('watch-count').textContent = alerts.length;
  $('watch-count').hidden = !alerts.length;
  document.title = alerts.length ? `(${alerts.length}) boxvm` : 'boxvm';
  const now = JSON.stringify([alerts, current, watching, place, [...busy], boxes.map((b) => [b.name, b.status, b.stop_on_alert])]);
  if (now === alertsShown) return; // or a button would vanish while it is pressed
  alertsShown = now;
  const row = (a, link) => {
    const b = boxes.find((x) => x.name === a.sandbox);
    return el('li', {}, el('span', { className: 'level' + (a.serious ? ' serious' : ''), textContent: a.serious ? 'Serious' : 'Note' }),
      el('span', { className: 'what' }, (link ? a.sandbox + ' ' : '') + a.message, el('small', { textContent: new Date(a.time).toLocaleString() })),
      ...(link && b ? [el('button', { textContent: 'Open', ariaLabel: `Open ${b.name}`, onclick: () => select(b.name) })] : []),
      ...(link && b?.status === 'running' ? [el('button', { textContent: 'Stop', ariaLabel: `Stop ${b.name}`, className: 'danger', disabled: busy.has(b.name), onclick: () => act(b.name, () => api(`/sandboxes/${b.name}/stop`, 'POST')) })] : []));
  };
  const mine = alerts.filter((a) => a.sandbox === current);
  $('alerts').hidden = !mine.length;
  $('alert-rows').replaceChildren(...mine.slice(-20).reverse().map((a) => row(a, false)));
  if (!watching) return;
  const on = boxes.filter((b) => b.status === 'running').length;
  $('watch-note').textContent = `${on} of ${boxes.length} running and watched. ` + (alerts.length ? '' : 'Nothing unusual so far.');
  $('watch-clear').hidden = !alerts.length;
  $('watch-rows').replaceChildren(...alerts.slice(-200).reverse().map((a) => row(a, true)));
  $('watch-boxes').replaceChildren(...boxes.map((b) => el('tr', {}, el('td', {}, el('button', { textContent: b.name, onclick: () => select(b.name) })), el('td', { textContent: b.status }),
    el('td', { textContent: alerts.filter((a) => a.sandbox === b.name).length || '' }),
    el('td', {}, el('input', { type: 'checkbox', checked: b.stop_on_alert, ariaLabel: `Stop ${b.name} on a serious warning`, disabled: busy.has(b.name), onchange: (e) => act(b.name, () => api(`/sandboxes/${b.name}/watch`, 'POST', { stop: e.target.checked })) })))));
}
$('alerts-clear').onclick = () => clearAlerts([current]);
$('watch-clear').onclick = () => clearAlerts([...new Set(alerts.map((a) => a.sandbox))].filter((n) => boxes.some((b) => b.name === n)));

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
  loadMore().catch(toast);
}

// Only what the dialog lists is changed, not what somebody creates in the meantime.
let chosen = null;
function askAll(remove) {
  const list = boxes.filter((b) => !busy.has(b.name) && (remove || b.status !== 'stopped')).map((b) => b.name), n = `${list.length} sandbox${list.length === 1 ? '' : 'es'}`;
  if (!list.length) return;
  chosen = { list, remove, at: place };
  $('all-title').textContent = `${remove ? 'Delete' : 'Stop'} ${n}?`;
  $('all-text').textContent = (place ? `On ${place}. ` : '') + (remove ? 'This also deletes everything on their disks, and cannot be undone. Shared directories stay.' : 'This ends their programs. The disks are kept.');
  $('all-names').replaceChildren(...list.map((textContent) => el('li', { textContent })));
  $('all-word').hidden = !remove;
  $('all-go').textContent = `${remove ? 'Delete' : 'Stop'} ${n}`;
  $('all-go').className = remove ? 'danger' : 'primary';
  $('all-go').disabled = remove;
  $('all-dialog').querySelector('form').reset();
  $('all-dialog').showModal();
}
$('stop-all').onclick = () => askAll(false);
$('delete-all').onclick = () => askAll(true);
$('all-cancel').onclick = () => $('all-dialog').close();
$('all-word').oninput = (e) => { $('all-go').disabled = e.target.value.trim().toLowerCase() !== 'delete'; };
$('all-dialog').querySelector('form').onsubmit = async (e) => {
  const { list, remove, at } = chosen;
  if (remove && e.target.elements.word.value.trim().toLowerCase() !== 'delete') return e.preventDefault();
  list.forEach((n) => busy.add(n));
  render();
  const done = await Promise.allSettled(list.map((n) => (remove ? api(`/sandboxes/${n}`, 'DELETE', undefined, at) : api(`/sandboxes/${n}/stop`, 'POST', undefined, at))));
  list.forEach((n) => busy.delete(n));
  const failed = done.flatMap((d, i) => (d.status === 'rejected' ? [`${list[i]}: ${d.reason.message}`] : []));
  if (failed.length) toast(failed.join('\n'));
  await refresh().catch(toast);
  loadUsage().catch(toast);
};

function download(name, type, text) {
  const a = el('a', { href: URL.createObjectURL(new Blob([text], { type })), download: name });
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 10000);
}
// The sandbox chooses the names it connects to. A spreadsheet must not take one for a formula.
const cell = (v) => `"${String(v ?? '').replace(/^[=+\-@\t\r]/, "'$&").replaceAll('"', '""')}"`;
async function exportLog(kind) {
  const name = current, log = await api(`/sandboxes/${name}/net/log?all=true`), keys = ['time', 'verdict', 'host', 'port', 'ip', 'reason'];
  if (kind === 'json') download(`${name}-connections.json`, 'application/json', JSON.stringify(log, null, 2) + '\n');
  else download(`${name}-connections.csv`, 'text/csv', [keys, ...log.map((l) => keys.map((k) => l[k]))].map((r) => r.map(cell).join(',') + '\r\n').join(''));
}
$('log-csv').onclick = () => exportLog('csv').catch(toast);
$('log-json').onclick = () => exportLog('json').catch(toast);
$('export').onclick = async () => {
  const name = current;
  try { download(`${name}.toml`, 'application/toml', (await api(`/sandboxes/${name}/export`)).config); } catch (e) { toast(e); }
};
$('overview').onclick = () => select(null);
$('watch').onclick = () => select(null, false, true);
$('splits').onclick = () => select(null, true);
$('toggle').onclick = () => {
  const b = box();
  act(b.name, () => api(`/sandboxes/${b.name}/${b.status === 'running' ? 'stop' : 'start'}`, 'POST'));
};
$('delete').onclick = () => {
  const name = current;
  if (confirm(`Delete ${name} and everything on its disk?`)) act(name, () => { closeTerminal(); return api(`/sandboxes/${name}`, 'DELETE'); });
};

// ---- Sections that are loaded while they are open ----
const none = (textContent) => el('li', { className: 'none', textContent });
const item = (text, note, ...buttons) => el('li', {}, el('code', { textContent: text }, el('small', { textContent: note })), ...buttons.filter(Boolean));
const button = (textContent, onclick, label) => el('button', { type: 'button', textContent, onclick, ariaLabel: `${textContent}: ${label}` });
// Both need the sandbox to stand still. True if it may be stopped for that, undefined to give up.
const mayRestart = (what) => box().status === 'stopped' ? false : confirm(`${what} stops ${current}, which ends its programs, and starts it again. Go on?`) || undefined;

const more = {
  async jobs(b, path) {
    if (info.backend === 'kubernetes' && b.status !== 'running') return () => $('jobs').replaceChildren(none('Start the sandbox to see its jobs'));
    const all = await api(path + '/jobs');
    return () => $('jobs').replaceChildren(...(all.length ? all.reverse().map((j) => item(j.command[0] === 'sh' && j.command[1] === '-c' ? j.command[2] : j.command.join(' '),
      [j.state === 'exited' ? `exited with ${j.code}` : j.state, new Date(j.started).toLocaleString()].join(' · '),
      button('Output', () => showJob(b.name, j.id).catch(toast), `job ${j.id}`),
      j.state === 'running' && button('Stop', () => api(`${path}/jobs/${j.id}`, 'DELETE').then(loadMore).catch(toast), `job ${j.id}`))) : [none('None')]));
  },
  async snapshots(b, path) {
    if (info.backend === 'kubernetes') return () => {};
    const all = await api(path + '/snapshots');
    return () => $('snapshots').replaceChildren(...(all.length ? all.map((s) => item(s.name, `${new Date(s.created).toLocaleString()} · ${bytes(s.disk_bytes)}`,
      button('Restore', () => {
        if (!confirm(`Replace the disk of ${b.name} with ${s.name}? What it has now is lost.`)) return;
        const restart = mayRestart('Restoring');
        if (restart !== undefined) act(b.name, () => api(`${path}/snapshots/${s.name}/restore`, 'POST', { restart }));
      }, s.name),
      button('Delete', () => { if (confirm(`Delete the snapshot ${s.name}?`)) api(`${path}/snapshots/${s.name}`, 'DELETE').then(loadMore).catch(toast); }, s.name))) : [none('None')]));
  },
  async plugins(b, path) {
    if (info.backend !== 'local' || place) return () => {};
    const all = await api('/plugins');
    return () => $('plugins').replaceChildren(...(all.length ? all.map((p) => el('label', {},
      el('input', { type: 'checkbox', checked: b.mcp.includes(p.name), disabled: !!p.error && !b.mcp.includes(p.name), onchange: (e) => act(b.name, () => api(path + '/mcps', 'POST', { action: e.target.checked ? 'allow' : 'remove', plugins: [p.name] })) }),
      el('code', { textContent: p.name }, el('small', { textContent: ' ' + (p.error || p.tools.join(', ') || 'no tools allowed') })))) : [el('span', { className: 'none', textContent: 'You have none. The manual says how to add one.' })]));
  },
  async console(b, path) {
    if (info.backend === 'kubernetes' && b.status !== 'running') return () => {};
    const { log } = await api(path + '/console');
    return () => { $('console').textContent = log.slice(-20000) || 'None'; };
  },
};
async function loadMore() {
  const b = box(), at = place;
  if (!b) return;
  await Promise.all([...document.querySelectorAll('[data-more]')].filter((d) => d.open && !d.hidden && more[d.dataset.more]).map(async (d) => {
    const show = await more[d.dataset.more](b, `/sandboxes/${b.name}`);
    // Not under the pointer or the keyboard of somebody who is about to press a button.
    if (current === b.name && at === place && !(d.contains(document.activeElement) && document.activeElement.closest('.items, #plugins'))) show();
  }));
}
for (const d of document.querySelectorAll('[data-more]')) d.ontoggle = () => loadMore().catch(toast);

let givenShown = '';
function showGiven(b) {
  const now = JSON.stringify([b.name, b.ports, b.env, b.mounts, place]);
  if (now === givenShown) return; // or a button would vanish while it is pressed
  givenShown = now;
  const change = (body) => () => act(b.name, () => api(`/sandboxes/${b.name}/settings`, 'POST', body));
  const rows = [
    ...b.ports.map((p) => item(`${p.host} → ${p.guest}`, 'Port', button('Remove', change({ unpublish: [p.host] }), `port ${p.host}`))),
    ...(b.env || []).map((k) => item(k, 'Variable', button('Remove', change({ unset_env: [k] }), k))),
    ...b.mounts.map((m) => item(m.target, 'Directory', !place && info.backend === 'local' && button('Remove', change({ unmount: [m.target] }), m.target))),
  ];
  $('given').replaceChildren(...(rows.length ? rows : [none('None')]));
}
const HINTS = { ports: '8080:80', env: 'NAME=value', mounts: '/home/me/data:/data:ro' };
$('add-setting').kind.onchange = (e) => { $('add-setting').value.placeholder = HINTS[e.target.value]; };
$('add-setting').value.placeholder = HINTS.ports;
$('add-setting').onsubmit = (e) => {
  e.preventDefault();
  const f = e.target.elements, v = f.value.value.trim(), name = current, i = v.indexOf('=');
  if (f.kind.value === 'env' && i < 1) return toast('Write a variable as NAME=value');
  const body = f.kind.value === 'env' ? { env: { [v.slice(0, i)]: v.slice(i + 1) } } : { [f.kind.value]: [v] };
  act(name, async () => { await api(`/sandboxes/${name}/settings`, 'POST', body); f.value.value = ''; });
};

async function showJob(name, id) {
  const { log } = await api(`/sandboxes/${name}/jobs/${id}/log`);
  $('job-title').textContent = `Output of job ${id} in ${name}`;
  // Without the codes for colors and the like.
  $('job-text').textContent = log.replace(/\x1b\[[0-9;?]*[ -/]*[@-~]/g, '').slice(-200000) || 'Nothing yet';
  $('job-log').showModal();
  $('job-text').scrollTop = $('job-text').scrollHeight;
}
$('job-close').onclick = () => $('job-log').close();
$('add-job').onsubmit = (e) => {
  e.preventDefault();
  const f = e.target.elements, name = current;
  act(name, async () => { await api(`/sandboxes/${name}/jobs`, 'POST', { command: ['sh', '-c', f.command.value] }); f.command.value = ''; });
};
$('add-snapshot').onsubmit = (e) => {
  e.preventDefault();
  const f = e.target.elements, name = current, restart = mayRestart('Saving the disk');
  if (restart !== undefined) act(name, async () => { await api(`/sandboxes/${name}/snapshots`, 'POST', { name: f.name.value.trim(), restart }); f.name.value = ''; });
};
const raw = (path, options = {}) => fetch('/api' + path, { ...options, headers: { Authorization: 'Bearer ' + (sessionStorage.token || ''), ...(place && { 'X-Boxvm-Host': place }) } })
  .then(async (r) => { if (!r.ok) throw new Error(await r.json().then((j) => j.error, () => r.statusText)); return r; });
$('get-file').onsubmit = async (e) => {
  e.preventDefault();
  const path = e.target.elements.path.value.trim(), b = e.submitter;
  b.disabled = true;
  try {
    const r = await raw(`/sandboxes/${current}/archive?path=${encodeURIComponent(path)}`);
    download(`${path.split('/').filter(Boolean).pop() || 'root'}.tar`, 'application/x-tar', await r.blob());
  } catch (err) { toast(err); }
  b.disabled = false;
};
$('put-file').onsubmit = async (e) => {
  e.preventDefault();
  const f = e.target, name = current, dir = f.path.value.trim().replace(/\/+$/, ''), b = e.submitter;
  b.disabled = true;
  try {
    for (const file of f.file.files) await raw(`/sandboxes/${name}/files?path=${encodeURIComponent(`${dir}/${file.name}`)}`, { method: 'PUT', body: file });
    toast(`Uploaded to ${name}`);
    f.file.value = '';
  } catch (err) { toast(err); }
  b.disabled = false;
};
const askName = (question, given) => {
  const n = prompt(question, given)?.trim();
  if (n && !/^[a-zA-Z0-9][a-zA-Z0-9_-]{0,39}$/.test(n)) return toast('Use up to 40 letters, digits, - or _');
  return n;
};
$('fork').onclick = () => {
  const name = current, to = askName(`Copy ${name} with its disk and settings, but without its ports. Name of the copy:`, `${name}-copy`.slice(0, 40));
  if (!to) return;
  const restart = mayRestart('Copying');
  if (restart !== undefined) act(name, () => api(`/sandboxes/${name}/fork`, 'POST', { name: to, restart }));
};
$('rename').onclick = () => {
  const name = current, to = askName(`New name of ${name}:`, name);
  if (to && to !== name) act(name, async () => { await api(`/sandboxes/${name}/rename`, 'POST', { name: to }); await refresh(); if (!current) select(to); });
};
$('prune').onclick = async () => {
  if (!confirm('Delete the image disks that no sandbox uses? boxvm makes them again when it needs them.')) return;
  $('prune').disabled = true;
  try { const n = (await api('/prune', 'POST')).removed.length; toast(n ? `Deleted ${n} image disk${n === 1 ? '' : 's'}` : 'All image disks are in use'); } catch (e) { toast(e); }
  $('prune').disabled = false;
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
$('size').oninput = showSize;
$('size').onsubmit = (e) => {
  e.preventDefault();
  const f = e.target.elements;
  act(current, () => api(`/sandboxes/${current}/resize`, 'POST', { cpus: +f.cpus.value, memory: f.memory.value.trim(), ...(f.disk.value !== f.disk.dataset.saved && { disk: f.disk.value.trim() }) }));
};
$('size-restart').onclick = () => {
  const b = box();
  act(current, () => api(`/sandboxes/${current}/resize`, 'POST', { cpus: b.cpus, restart: true }));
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
  for (const k of ['profile', 'image', 'memory', 'disk', 'idle_timeout', 'clone', 'branch']) if (text(k)) req[k] = text(k);
  if (f.get('config').size) req.config = await f.get('config').text();
  if (text('cpus')) req.cpus = +text('cpus');
  if (req.branch && !req.clone && !req.config) { $('create-error').textContent = 'A branch needs a repository'; return; }
  $('submit').disabled = true;
  $('submit').textContent = req.clone ? 'Cloning…' : 'Creating…';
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
    $('prune').hidden = info.backend === 'kubernetes';
    for (const e of document.querySelectorAll('.local')) e.hidden = info.backend !== 'local';
    await refresh();
    loadAlerts().catch(toast);
    if (!current && boxes.length) select((boxes.find((b) => b.status === 'running') || boxes[0]).name);
  } catch (e) {
    if ($('login').open) return;
    toast(e);
    // A machine that is off or gone must not lock the page.
    if (place) usePlace('');
  }
}
boot();
setInterval(() => { if (!document.hidden && !$('login').open && info.backend) refresh().then(() => Promise.all([loadLog(), loadUsage(), loadMore(), loadAlerts()])).catch(() => {}); }, 3000);
