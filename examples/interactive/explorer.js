{
const $ = (s) => document.querySelector(s);
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const short = (id) => { const m = /^pkg:[^/]+\/([^?#]*)/.exec(String(id)); return m ? decodeURIComponent(m[1]) : String(id); };
const eco = (id) => /^pkg:([^/]+)\//.exec(String(id))?.[1] ?? '';
const ms = (v) => (v == null ? '–' : v < 10 ? v.toFixed(2) : v < 100 ? v.toFixed(1) : Math.round(v).toString());
const bytes = (n) => (n == null ? '…' : Math.abs(n) < 1e3 ? `${n} B` : Math.abs(n) < 1e6 ? `${(n / 1e3).toFixed(1)} kB` : `${(n / 1e6).toFixed(1)} MB`);
const signed = (n) => `${n >= 0 ? '+' : '−'}${bytes(Math.abs(n))}`;
const num = (n) => Math.round(Number(n)).toLocaleString();
const big = (s) => BigInt(s).toLocaleString();
const sum = (xs, f) => xs.reduce((s, x) => s + f(x), 0);
const head = (xs, n, f) => xs.slice(0, n).map(f).join(' ') + (xs.length > n ? ` <span class="note">+${num(xs.length - n)} more</span>` : '');
const clip = (s, n) => (s.length > n ? `${s.slice(0, Math.ceil(n / 2) - 1)}…${s.slice(-Math.floor(n / 2))}` : s);
const plural = (n, one, many = `${one}s`) => `${num(n)} ${n === 1 ? one : many}`;

let S = null, O = null, G = null, TEXT = {}, BYID = new Map();
let hovered = -1, focused = -1, up = new Set(), down = new Set(), drop = new Set();
const recent = [];
const ctl = {};

function status(text, bad) {
  const el = $('#status');
  el.textContent = text ?? '';
  el.classList.toggle('on', !!text);
  el.classList.toggle('bad', !!bad);
}

async function ask(kind, path) {
  ctl[kind]?.abort();
  const c = (ctl[kind] = new AbortController());
  const t0 = performance.now();
  try {
    const res = await fetch(`${path}&g=${G}`, { signal: c.signal });
    if (res.status === 409) { await refresh(); return null; }
    if (!res.ok) throw new Error(await res.text());
    const body = await res.json();
    meter(body, performance.now() - t0, kind);
    return body;
  } catch (e) {
    if (e.name !== 'AbortError') console.error(e);
    return null;
  }
}

function meter(body, trip, kind) {
  const t = body.timings ?? [];
  if (t.length) {
    $('#engine').innerHTML = `${ms(sum(t, (x) => x.stats.ms))}<small>ms</small>`;
    const peak = t.reduce((a, x) => (x.stats.held > a.stats.held ? x : a));
    $('#engine-detail').innerHTML = `${esc(kind)}: ${plural(t.length, 'query', 'queries')} · round trip <em>${ms(trip)} ms</em>`;
    $('#engine-detail').title = t.map((x) => `${x.query} ${ms(x.stats.ms)} ms, held ${bytes(x.stats.held)} of ${bytes(x.memoryLimit)}`).join('\n');
    recent.push(sum(t, (x) => x.stats.ms));
    if (recent.length > 120) recent.shift();
    const sorted = [...recent].sort((a, b) => a - b), q = (p) => sorted[Math.min(sorted.length - 1, Math.floor(p * sorted.length))];
    $('#pct').innerHTML = `p50 <em>${ms(q(0.5))}</em> · p95 <em>${ms(q(0.95))}</em> ms · held ≤ <em>${bytes(peak.stats.held)}</em>`;
  }
  if (body.server) $('#mem').innerHTML = `server RSS <em>${bytes(body.server.rss)}</em>`;
}

function strip() {
  const w = S.written, a = S.adds.at(-1);
  $('#inputs').innerHTML = `${S.inputs.length}<small>${S.inputs.length === 1 ? 'file' : 'files'} · ${bytes(sum(S.inputs, (i) => i.bytes))}</small>`;
  $('#last').innerHTML = a
    ? `${esc(clip(a.name, 30))} ${bytes(a.bytes)}: compose <em>${ms(a.composeMs)} ms</em> · read ${ms(a.readMs)} · write ${ms(a.writeMs)} · view ${ms(a.viewMs)} ms · RSS ${signed(a.rssAfter - a.rssBefore)}${a.changed ? '' : ' · <em>no change</em>'}`
    : 'nothing composed yet';
  $('#raw').innerHTML = w ? `${bytes(w.bytes)}<small>micrograph</small>` : '–';
  $('#brotli').innerHTML = w ? `brotli <em>${bytes(w.brotli)}</em> · inputs ${bytes(sum(S.inputs, (i) => i.bytes))}` : '&nbsp;';
  $('#digest').innerHTML = w ? `sha256 <em title="${w.digest}">${w.digest.slice(0, 16)}</em>` : '&nbsp;';
  $('#digest').title = 'Same files in any order, or a file added twice, give the same document and digest (§6)';
  $('#mem').innerHTML = `server RSS <em>${bytes(S.rss)}</em>`;
  $('#mem').title = 'The engine does not report its model size; this is the whole server process';
  $('#src').textContent = S.inputs.length ? (S.inputs.length === 1 ? S.inputs[0].name : `${S.inputs.length} files composed`) : 'nothing loaded';
  $('#clear').disabled = !S.inputs.length;
  const rows = S.adds.map((x, i) => `<tr><td>${i + 1}</td><td title="${esc(x.name)}">${esc(clip(x.name, 44))}</td><td>${bytes(x.bytes)}</td><td>${ms(x.readMs)}</td><td>${ms(x.composeMs)}</td><td>${ms(x.writeMs)}</td><td>${x.viewMs ? ms(x.viewMs) : '–'}</td><td>${bytes(x.rssAfter)}</td><td>${signed(x.rssAfter - x.rssBefore)}</td><td>${bytes(x.rssPeak)}</td><td class="${x.changed ? '' : 'same'}">${x.digest.slice(0, 12)}${x.changed ? '' : ' (same)'}</td></tr>`).join('');
  $('#adds').innerHTML = `<table><thead><tr><th>#</th><th>file</th><th>size</th><th>read ms</th><th>compose ms</th><th>write ms</th><th>view ms</th><th>RSS</th><th>Δ RSS</th><th>peak RSS</th><th>document sha256</th></tr></thead><tbody>${rows}<tr class="note-row"><td colspan="11">Read: parse the file into its own model. Compose: union it into what is loaded (§6). Write: the composed micrograph text and its digest. View: index it, build the engine over it and run the startup queries; a batch builds the view once, at its last file.</td></tr></tbody></table>`;
}

async function refresh() {
  S = await (await fetch('api/scan')).json();
  strip();
  if (S.generation === null) {
    G = null; O = null; focused = hovered = -1;
    for (const [id, text] of [['#pkgs', '–'], ['#shape', '&nbsp;'], ['#ecos', '&nbsp;'], ['#engine', '–'], ['#engine-detail', '&nbsp;'], ['#pct', '&nbsp;']]) $(id).innerHTML = text;
    recent.length = 0;
    $('#main').replaceChildren($('#nothing').content.cloneNode(true));
    return;
  }
  if (S.generation === G) return;
  G = S.generation;
  const keep = O && focused >= 0 ? O.packages[focused].id : decodeURIComponent(location.hash.replace(/^#p=/, ''));
  for (const kind of ['focus', 'hover', 'search']) ctl[kind]?.abort();
  focused = hovered = -1;
  O = await (await fetch(`api/overview?g=${G}`)).json();
  TEXT = Object.fromEntries(O.focus.map((f) => [f.query, f.text]));
  BYID = new Map(O.packages.map((p, i) => [p.id, i]));
  $('#main').replaceChildren($('#views').content.cloneNode(true));
  mount();
  const d = O.document;
  $('#pkgs').innerHTML = `${num(d.packages)}<small>packages</small>`;
  $('#shape').innerHTML = `<em>${num(O.projects.length)}</em> projects · <em>${num(d.members)}</em> members · ${num(d.nodes)} nodes · ${num(d.edges)} edges`;
  $('#ecos').innerHTML = O.ecosystems.map(([e, n]) => `${esc(e)} <em>${num(n)}</em>`).join(' · ');
  meter({ timings: O.startup, server: O.server }, null, 'startup');
  const target = keep ? BYID.get(keep) : undefined;
  if (target != null) focus(target, false);
}

// The map, the projects and the focus panel, mounted once per view.
let cv, g, dots = [], W = 0, H = 0, C = null;
const probe = document.body.appendChild(document.createElement('i'));
const css = (v) => { probe.style.color = `var(${v})`; return getComputedStyle(probe).color; };
const colors = () => (C ??= Object.fromEntries(['dot', 'up', 'down', 'drop', 'dev', 'twice', 'ink', 'accent', 'surface'].map((k) => [k, css(`--${k}`)])));

function mount() {
  cv = $('#cv'); g = cv.getContext('2d');
  const devCount = O.packages.filter((p) => p.devOnly).length, twice = O.packages.filter((p) => p.reads > 1).length;
  $('#legend').innerHTML = [
    ['--up', 'depends on the hovered package'], ['--down', 'brought in by it'], ['--drop', 'of those, drops out without it'],
    O.development && ['--dev', `development only (${num(devCount)})`], ['--twice', `read two or more ways in a workspace (${num(twice)})`],
  ].filter(Boolean).map(([c, t]) => `<span><i style="--c:var(${c})"></i>${esc(t)}</span>`).join('');
  const projects = [...O.projects].sort((a, b) => b.members - a.members);
  $('#proj-hint').textContent = `${plural(projects.length, 'producer')}, each named by its input; ${plural(O.document.members, 'member')}`;
  $('#projects').innerHTML = projects.map((p) => `<div class="proj" title="${esc(p.tool)}: ${p.workspaces} workspace(s)"><span>${esc(p.name)}</span><em>${plural(p.members, 'member')}</em></div>`).join('');
  $('#foot').innerHTML = `View built in ${ms(d0().loadMs + d0().engineMs)} ms (index and overlays ${ms(d0().loadMs)}, engine ${ms(d0().engineMs)}). Startup queries: ${O.startup.map((t) => `<code>${esc(t.text)}</code> ${ms(t.stats.ms)} ms`).join(', ')}.`;
  cv.addEventListener('mousemove', (e) => {
    const r = cv.getBoundingClientRect();
    const p = nearest(e.clientX - r.left, e.clientY - r.top);
    if (p === pending) return;
    pending = p;
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(() => hover(p));
  });
  cv.addEventListener('mouseleave', () => { pending = -1; cancelAnimationFrame(frame); hover(-1); });
  cv.addEventListener('click', () => { if (hovered >= 0) focus(hovered); });
  layout();
}
const d0 = () => O.document;

function layout() {
  if (!O || !cv) return;
  const r = cv.getBoundingClientRect(), dpr = devicePixelRatio || 1;
  W = r.width; H = r.height;
  cv.width = W * dpr; cv.height = H * dpr;
  g.setTransform(dpr, 0, 0, dpr, 0, 0);
  const bands = [];
  O.packages.forEach((p, i) => (bands[p.band] ??= []).push(i));
  for (const band of bands) band?.sort((a, b) => O.packages[a].rank - O.packages[b].rank);
  const pad = 14, n = O.packages.length;
  let s = Math.max(2, Math.sqrt(((W - 2 * pad) * (H - 2 * pad)) / Math.max(1, n)) * 0.9);
  for (let tries = 0; tries < 16; tries++) {
    const rows = Math.max(1, Math.floor((H - 2 * pad) / s)), gap = Math.min(18, s * 2);
    let x = pad;
    dots = new Array(n);
    for (const band of bands) {
      if (!band) continue;
      const cols = Math.ceil(band.length / rows), here = Math.ceil(band.length / cols);
      const top = pad + (H - 2 * pad - here * s) / 2;
      band.forEach((p, k) => { dots[p] = { x: x + Math.floor(k / here) * s + s / 2, y: top + (k % here) * s + s / 2 }; });
      x += cols * s + gap;
    }
    if (x - gap <= W - pad || s <= 2) break;
    s = Math.max(2, s * 0.95);
  }
  draw();
}

function draw() {
  if (!O || !g) return;
  const k = colors();
  g.clearRect(0, 0, W, H);
  const r = Math.max(1, Math.min(3.2, Math.sqrt((W * H) / Math.max(1, O.packages.length)) * 0.22));
  const lit = hovered >= 0 && (up.size || down.size);
  const paint = (i, color, rad) => { const d = dots[i]; g.fillStyle = color; g.fillRect(d.x - rad, d.y - rad, rad * 2, rad * 2); };
  O.packages.forEach((p, i) => paint(i, p.reads > 1 ? k.twice : p.devOnly ? k.dev : k.dot, r));
  if (lit) {
    g.globalAlpha = 0.6; g.fillStyle = k.surface; g.fillRect(0, 0, W, H); g.globalAlpha = 1;
    for (const i of down) paint(i, k.down, r + 0.4);
    for (const i of up) paint(i, k.up, r + 0.4);
    for (const i of drop) paint(i, k.drop, r + 1);
  }
  for (const [i, color] of [[focused, k.ink], [hovered, k.accent]]) {
    if (i < 0) continue;
    const d = dots[i];
    g.strokeStyle = color; g.lineWidth = 2; g.beginPath(); g.arc(d.x, d.y, r + 4, 0, 7); g.stroke();
    paint(i, color, r + 1);
  }
}

function nearest(x, y) {
  let best = -1, bd = 196;
  for (let i = 0; i < dots.length; i++) {
    const dx = dots[i].x - x, dy = dots[i].y - y, d = dx * dx + dy * dy;
    if (d < bd) { bd = d; best = i; }
  }
  return best;
}

let pending = -1, frame = 0;

async function hover(p) {
  hovered = p;
  up = new Set(); down = new Set(); drop = new Set();
  if (p < 0 || !O) { ctl.hover?.abort(); $('#tip')?.classList.remove('on'); draw(); return; }
  tip(p, '<div class="q">asking…</div>');
  draw();
  const body = await ask('hover', `api/hover?p=${p}`);
  if (hovered !== p) return;
  const t = Object.fromEntries((body?.timings ?? []).map((x) => [x.query, x]));
  const bad = [t.dependents, t.bringsIn].find((x) => !x?.ok), dropT = t.dropped;
  if (!body || bad) { tip(p, bad ? failed(bad) : '<div class="caveat">The request failed.</div>'); return; }
  up = new Set(body.dependents); down = new Set(body.bringsIn); drop = new Set(body.dropped ?? []);
  const dropped = dropT.ok ? ` · <span style="color:var(--drop)">●</span> ${num(drop.size)} drop out without it` : ' · drop-outs not answered';
  tip(p, `<div><span style="color:var(--up)">●</span> ${num(body.dependents.length)} dependents · <span style="color:var(--down)">●</span> ${num(body.bringsIn.length)} brought in${dropped}</div>${failed(dropT)}<div class="q">engine ${body.timings.map((t) => ms(t.stats.ms)).join(' + ')} ms</div>`);
  draw();
}

function tip(p, html) {
  const el = $('#tip'), pk = O.packages[p], d = dots[p];
  if (!el || !d) return;
  const flags = [eco(pk.id), pk.devOnly && 'development only', pk.reads > 1 && `read ${pk.reads} ways`].filter(Boolean).join(' · ');
  el.innerHTML = `<b>${esc(short(pk.id))}</b>${flags ? `<div>${esc(flags)}</div>` : ''}${html}`;
  el.style.left = `${Math.min(d.x + 14, W - 260)}px`;
  el.style.top = `${d.y + 14 > H - 70 ? d.y - 70 : d.y + 14}px`;
  el.classList.add('on');
}

const lat = (t) => `<span class="lat" title="engine stats.ms · steps · held bytes"><b>${ms(t.stats.ms)} ms</b> · ${num(t.stats.steps)} steps · ${bytes(t.stats.held)}</span>`;
const caveat = (t) => (t.caveat ? `<div class="caveat">Exact as the documents state it; ${plural(t.caveat, 'unresolved node')} read could change it.</div>` : '');
const failed = (t) => (!t || t.ok ? '' : `<div class="caveat">${['steps', 'time', 'memory'].includes(t.error.kind) ? `The engine stopped at its ${esc(t.error.kind)} limit.` : `The engine could not answer (${esc(t.error.kind)}): ${esc(t.error.message)}`}</div>`);
const pkBtn = (i) => `<button class="pk" data-p="${i}" title="${esc(O.packages[i].id)}">${esc(short(O.packages[i].id))}</button>`;
const groupChip = (u, dev) => `<span class="chip ${dev === undefined ? '' : dev ? 'dev' : 'prod'}" title="${dev === undefined ? '' : dev ? 'development group' : 'production group'}">${esc(u.group)}</span>`;

// Rows by project, then member: what a project-wide answer lists.
function byProject(rows, render, open = 3) {
  const projects = new Map();
  for (const r of rows) {
    const members = projects.get(r.project) ?? projects.set(r.project, new Map()).get(r.project);
    (members.get(r.member) ?? members.set(r.member, []).get(r.member)).push(r);
  }
  const sorted = [...projects].sort((a, b) => b[1].size - a[1].size);
  return `<div class="tbl">${sorted.map(([project, members], i) => `<details${i < open && (i === 0 || members.size <= 20) ? ' open' : ''}><summary><span>${esc(project)}</span><em>${plural(members.size, 'member')}</em></summary><div class="rows">${[...members].map(([member, rs]) => `<div class="row"><span>${esc(member)}</span>${render(rs)}</div>`).join('')}</div></details>`).join('')}</div>`;
}

function dag(why) {
  if (!why.chains.length) return '<p class="note">No group reaches it: it is listed only as unreached, or as a member\'s own package.</p>';
  const ch = why.chains, sink = `p${focused}`, nodes = new Map(), edges = new Map();
  const node = (key, label, pkg, group) => (nodes.get(key) ?? nodes.set(key, { key, label, pkg, group, next: new Set() }).get(key)).key;
  const link = (a, b, read, cross) => {
    if (a === b) return;
    nodes.get(a).next.add(b);
    const id = `${a}>${b}`;
    const e = edges.get(id) ?? edges.set(id, { a, b, reads: new Set(), cross: false, paths: 0 }).get(id);
    e.reads.add(read); e.cross ||= cross; e.paths++;
  };
  const groupText = (gr) => `${gr.users.map((u) => `${u.project} › ${u.member}`).join(', ')} · ${gr.group}`;
  for (const p of why.paths) {
    let prev = node(`g${ch[p].read}`, ch[p].group, -1, true), read = ch[p].read;
    for (let c = p; c >= 0; c = ch[c].next) {
      const s = ch[c], k = node(s.pkg >= 0 ? `p${s.pkg}` : `m${s.label}`, s.label, s.pkg, false);
      link(prev, k, groupText(s.group), s.read !== read);
      prev = k; read = s.read;
    }
  }
  const layer = new Map([[sink, 0]]), visiting = new Set();
  const depth = (k) => {
    if (layer.has(k)) return layer.get(k);
    if (visiting.has(k)) return 0;
    visiting.add(k);
    let d = 0;
    for (const n of nodes.get(k).next) d = Math.max(d, depth(n) + 1);
    visiting.delete(k);
    layer.set(k, d);
    return d;
  };
  const inner = [...nodes.values()].filter((n) => !n.group).map((n) => n.key);
  const outer = Math.max(...inner.map(depth)) + 1;
  for (const n of nodes.values()) if (n.group) layer.set(n.key, outer);
  const layers = [];
  for (const k of nodes.keys()) (layers[layer.get(k)] ??= []).push(k);
  const rowH = 26, colW = 150, y = new Map(), GW = 46;
  for (const keys of layers) {
    if (!keys) continue;
    const bary = new Map(keys.map((k) => {
      const ys = [...nodes.get(k).next].filter((n) => y.has(n)).map((n) => y.get(n));
      return [k, ys.length ? sum(ys, (v) => v) / ys.length : 0];
    }));
    keys.sort((a, b) => bary.get(a) - bary.get(b));
    let last = -Infinity;
    for (const k of keys) { last = Math.max(bary.get(k), last + rowH); y.set(k, last); }
  }
  const ys = [...y.values()], top = Math.min(...ys) - 22 - rowH / 2;
  const left = 16 + 6.7 * GW;
  const height = Math.max(...ys) - top + 16 + rowH / 2, width = left + (layers.length - 1) * colW + 220;
  const X = (k) => width - 220 - layer.get(k) * colW, Y = (k) => y.get(k) - top;
  let svg = '', backs = 0;
  for (const e of edges.values()) {
    const x1 = X(e.a), y1 = Y(e.a), x2 = X(e.b), y2 = Y(e.b), reads = [...e.reads].join('; ');
    const back = layer.get(e.a) <= layer.get(e.b);
    if (back) backs++;
    svg += `<path class="${back ? 'back' : e.cross ? 'cross' : ''}" style="stroke-width:${1.2 + Math.log2(e.paths)}" d="M${x1} ${y1} C${x1 + colW / 2} ${y1} ${x2 - colW / 2} ${y2} ${x2} ${y2}"><title>${e.paths} of the drawn paths, ${e.cross ? 'crossing into' : 'in'} ${esc(reads)}</title></path>`;
  }
  for (const n of nodes.values()) {
    const x = X(n.key), yy = Y(n.key), lab = n.group ? '' : n.pkg >= 0 ? short(n.label) : n.label;
    if (n.key === sink) {
      svg += `<circle class="x" cx="${x}" cy="${yy}" r="6"/><text x="${x + 10}" y="${yy + 4}">${esc(short(n.label))}</text>`;
    } else if (n.group) {
      const u = n.label.users[0] ?? { project: '', member: '' }, more = n.label.users.length - 1;
      svg += `<g class="grp"><rect x="${x - 4}" y="${yy - 4}" width="8" height="8" rx="1.5"/><text x="${x - 8}" y="${yy}" text-anchor="end">${esc(clip(`${u.member}${more ? ` +${more}` : ''} · ${n.label.group}`, GW))}</text><text class="proj" x="${x - 8}" y="${yy + 11}" text-anchor="end">${esc(clip(u.project, GW))}</text><title>${esc(groupText(n.label))}: the paths start in this group</title></g>`;
    } else {
      svg += `<g class="lbl" data-p="${n.pkg}"><circle cx="${x}" cy="${yy}" r="4"/><text x="${x}" y="${yy - 8}" text-anchor="middle">${esc(clip(lab, 21))}</text><title>${esc(n.label)}</title></g>`;
    }
  }
  return `<div class="tree" id="tree"><svg width="${width}" height="${height}" viewBox="0 0 ${width} ${height}">${svg}</svg></div>${backs ? `<p class="note">Dotted: ${plural(backs, 'edge')} closing a cycle among packages.</p>` : ''}`;
}

// Each card answers one question; its query text shows below its title.
const CARDS = {
  used: ['Where is it used?', 'Every group whose tree reaches it, by project and member', (a) => {
    const prod = (a.prodGroups ?? []).map((u) => ({ ...u, dev: false })), dev = (a.devGroups ?? []).map((u) => ({ ...u, dev: true }));
    const rows = O.development ? [...prod, ...dev] : (a.introducedBy ?? []).map((u) => ({ ...u, dev: undefined }));
    if (!rows.length) return '<p class="note">No group of any member reaches it.</p>';
    const projects = new Set(rows.map((r) => r.project)).size, members = new Set(rows.map((r) => `${r.project}\0${r.member}`)).size;
    return `<div class="num">${num(projects)} <span class="note">${projects === 1 ? 'project' : 'projects'} · ${plural(members, 'member')}</span></div>`
      + byProject(rows, (rs) => [...new Map(rs.map((r) => [`${r.group}\0${r.dev}`, r])).values()].map((r) => groupChip(r, r.dev)).join(' '));
  }],
  introducedBy: ['Which direct dependency brings it in?', 'Change one of these to drop or move it', (v) => {
    const by = new Map();
    for (const u of v) (by.get(u.label) ?? by.set(u.label, { pkg: u.pkg, uses: [] }).get(u.label)).uses.push(u);
    if (!by.size) return '<p class="note">No direct dependency brings it in.</p>';
    return `<ul class="list">${[...by].sort((a, b) => b[1].uses.length - a[1].uses.length).map(([label, d]) => {
      const projects = [...new Set(d.uses.map((u) => u.project))];
      return `<li><span class="n">${plural(d.uses.length, 'group')}</span><span>${d.pkg >= 0 ? pkBtn(d.pkg) : esc(label)}${d.pkg === focused ? ' <span class="badge" style="--c:var(--accent)">itself, declared directly</span>' : ''} <span class="path">in ${head(projects, 4, esc)}</span></span></li>`;
    }).join('')}</ul>`;
  }],
  declared: ['Where is it declared?', 'Members that declare it, and the files that do', (v) => (v.length
    ? byProject(v, (rs) => rs.flatMap((r) => r.files).map((f) => `<span class="path">${esc(f)}</span>`).join(' '))
    : '<p class="note">No member declares it: it comes in only through other packages.</p>')],
  why: ['Why is it here?', 'The shortest paths from groups to it, drawn as one graph', (v) => `<div class="num">${big(v.total)} <span class="note">paths in all, counted exactly; the ${v.paths.length} shortest drawn</span></div>${dag(v)}<p class="note">Squares: the groups the paths start in (project › member · group). Thicker: shared by more drawn paths. Dashed: crosses a module dependency into another member's group.</p>`],
  dropped: ['What drops out without it?', 'Packages no group reaches but through it', (v, a) => {
    const all = a.bringsIn?.length;
    return `<div class="num" style="color:var(--drop)">${num(v.length)}${all == null ? '' : ` <span class="note">of the ${num(all)} it brings in</span>`}</div>`
      + (all ? `<div class="share" title="${num(v.length)} of ${num(all)}">${v.length ? `<i style="width:${(100 * v.length) / all}%"></i>` : ''}</div>` : '')
      + `<div class="chips">${v.length ? head(v, 60, pkBtn) : `<span class="note">${all === 0 ? 'It brings in nothing.' : 'Everything it brings in is also reached another way.'}</span>`}</div>`;
  }],
  bringsIn: ['What does it bring in?', 'Every package reachable from it', (v) => `<div class="num">${num(v.length)}</div><div class="chips">${head(v, 40, pkBtn)}</div>`],
  members: ['How many paths reach it, per member', 'Exact path counts from each member, crossing module dependencies', (v) => (v.length
    ? `<ul class="list">${v.map((m) => `<li><span class="n">${big(m.total)}</span><span><b>${esc(m.member)}</b> <span class="path">${esc(m.projects.join(', '))}${m.targets > 1 ? ` · to ${m.targets} of its dependency records` : ''}</span></span></li>`).join('')}</ul>`
    : '<p class="note">No member reaches it.</p>')],
  directDependents: ['Who depends on it directly?', 'Packages with an edge to it', (v) => `<div class="num">${num(v.length)}</div><div class="chips">${head(v, 60, pkBtn)}</div>`],
  explain: ['Size of its why-graph', 'Every state and edge on some path to it', (v) => (v ? `<div class="num">${num(v.states)} <span class="note">states · ${num(v.edges)} edges · ${plural(v.reads, 'group')} read</span></div>` : '')],
};
// Cards fed by one query each, but "used", which waits for its group queries.
const SOURCES = { used: ['prodGroups', 'devGroups', 'introducedBy'] };
const ORDER = ['used', 'introducedBy', 'declared', 'why', 'dropped', 'bringsIn', 'members', 'directDependents', 'explain'];

function verdict(prod, dev) {
  if (prod.length + dev.length === 0) return '';
  const [t, c] = prod.length === 0 ? ['development only', '--dev'] : dev.length ? ['production and development', '--down'] : ['production only', '--down'];
  return `<span class="badge" style="--c:var(${c})">${t}</span>`;
}

async function focus(p, push = true) {
  if (!O) return;
  focused = p;
  draw();
  const pk = O.packages[p];
  if (push) { history.pushState(null, '', `#p=${encodeURIComponent(pk.id)}`); }
  if (matchMedia('(max-width:1100px)').matches) $('#focus').scrollIntoView({ behavior: 'smooth' });
  ctl.focus?.abort();
  const c = (ctl.focus = new AbortController());
  const t0 = performance.now(), answers = {}, timings = [];
  const shown = ORDER.filter((q) => (SOURCES[q] ?? [q]).some((s) => s in TEXT));
  const sourcesOf = (q) => (SOURCES[q] ?? [q]).filter((s) => s in TEXT);
  $('#focus').innerHTML = `<div class="fh"><div class="k"><span class="eco">${esc(eco(pk.id) || 'id')}</span><span>${esc(pk.id)}</span><span class="nav"><button id="back" title="Back (browser history)">←</button><button id="fwd" title="Forward">→</button></span></div><h2>${esc(short(pk.id))}</h2><div class="badges" id="badges">${pk.reads > 1 ? `<span class="badge" style="--c:var(--twice)">read ${pk.reads} ways in a workspace</span>` : ''}</div><div class="toc">${shown.map((q) => `<a href="#card-${q}" data-jump="${q}">${CARDS[q][0]}</a>`).join('')}</div></div>`
    + shown.map((q) => `<div class="card" id="card-${q}"><div class="ch"><h3>${CARDS[q][0]}</h3><span class="lat">asking…</span></div><div class="q">${esc(CARDS[q][1])}</div></div>`).join('')
    + '<div class="card" id="card-dependsOn"><div class="ch"><h3>What it depends on directly</h3></div></div>';
  $('#back').onclick = () => history.back();
  $('#fwd').onclick = () => history.forward();
  const fail = (message) => {
    const pending = [...document.querySelectorAll('#focus .lat')].filter((el) => el.textContent === 'asking…');
    for (const el of pending) el.textContent = 'failed';
    if (pending.length) $('#badges').insertAdjacentHTML('beforeend', `<span class="caveat">${esc(message)}</span>`);
  };
  const render = (q) => {
    const ts = sourcesOf(q).map((s) => timings.find((t) => t.query === s));
    if (ts.some((t) => !t)) return;
    const t = ts.length === 1 ? ts[0] : { ...ts[0], stats: { ms: sum(ts, (x) => x.stats.ms), steps: sum(ts, (x) => x.stats.steps), held: Math.max(...ts.map((x) => x.stats.held)) }, caveat: Math.max(...ts.map((x) => x.caveat)), ok: ts.every((x) => x.ok), error: ts.find((x) => !x.ok)?.error };
    const value = SOURCES[q] ? answers : answers[q];
    $(`#card-${q}`).innerHTML = `<div class="ch"><h3>${CARDS[q][0]}</h3>${lat(t)}</div><div class="q" title="${esc(sourcesOf(q).map((s) => TEXT[s]).join('\n'))}">${esc(CARDS[q][1])} · <code>${esc(sourcesOf(q).join(', '))}</code></div>${ts.map(failed).join('')}${t.ok && value !== undefined ? CARDS[q][2](value, answers) : ''}${caveat(t)}`;
    if (q === 'why') { const tr = $('#tree'); if (tr) tr.scrollLeft = tr.scrollWidth; }
  };
  let reader;
  try {
    const res = await fetch(`api/focus?p=${p}&g=${G}`, { signal: c.signal });
    if (res.status === 409) { await refresh(); return; }
    if (!res.ok) throw new Error(await res.text());
    reader = res.body.pipeThrough(new TextDecoderStream()).getReader();
  } catch (e) { if (!c.signal.aborted) fail(e.message); return; }
  let buf = '';
  for (;;) {
    let chunk;
    try { chunk = await reader.read(); } catch (e) { if (!c.signal.aborted) fail(e.message); return; }
    if (c.signal.aborted) return;
    if (chunk.done) { fail('The answer stream ended early.'); return; }
    buf += chunk.value;
    let nl;
    while ((nl = buf.indexOf('\n')) >= 0) {
      if (c.signal.aborted) return;
      const line = JSON.parse(buf.slice(0, nl));
      buf = buf.slice(nl + 1);
      if (line.error) {
        fail(line.error);
      } else if (line.dependsOn) {
        $('#card-dependsOn').insertAdjacentHTML('beforeend', `<div class="chips">${line.dependsOn.length ? line.dependsOn.map(pkBtn).join(' ') : '<span class="note">Nothing: a leaf.</span>'}</div>`);
      } else {
        const t = line.timings[0];
        if (t.ok) answers[line.query] = line.value;
        timings.push(t);
        meter({ timings, server: line.server }, performance.now() - t0, 'focus');
        for (const q of shown) if (sourcesOf(q).includes(line.query)) render(q);
        if ((line.query === 'prodGroups' || line.query === 'devGroups') && answers.prodGroups && answers.devGroups) $('#badges').insertAdjacentHTML('afterbegin', verdict(answers.prodGroups, answers.devGroups));
      }
    }
  }
}

addEventListener('popstate', () => {
  const id = decodeURIComponent(location.hash.replace(/^#p=/, ''));
  const p = BYID.get(id);
  if (p != null && p !== focused) focus(p, false);
});

document.addEventListener('click', (e) => {
  const act = e.target.closest('[data-act]')?.dataset.act;
  if (act === 'load') return $('#files').click();
  if (act === 'demo') return addDemo();
  const jump = e.target.closest('[data-jump]');
  if (jump) { e.preventDefault(); $(`#card-${jump.dataset.jump}`)?.scrollIntoView({ behavior: 'smooth' }); return; }
  const el = e.target.closest('[data-p]');
  if (el && Number(el.dataset.p) >= 0) { focus(Number(el.dataset.p)); $('#results').classList.remove('on'); }
});
document.addEventListener('mouseover', (e) => {
  const el = e.target.closest('[data-p]');
  if (el && Number(el.dataset.p) >= 0 && Number(el.dataset.p) !== hovered && !el.closest('.results')) hover(Number(el.dataset.p));
});
document.addEventListener('mouseout', (e) => {
  const el = e.target.closest('[data-p]');
  if (el && !el.contains(e.relatedTarget) && Number(el.dataset.p) === hovered) hover(-1);
});

let st, sel = -1;
const pick = () => [...document.querySelectorAll('#results button')];
$('#q').addEventListener('input', () => {
  clearTimeout(st);
  st = setTimeout(async () => {
    const v = $('#q').value.trim();
    if (!v || !O) { ctl.search?.abort(); $('#results').classList.remove('on'); return; }
    const body = await ask('search', `api/search?q=${encodeURIComponent(v)}`);
    if (!body) return;
    const t = body.timings[0];
    $('#qms').textContent = `${ms(t.stats.ms)} ms`;
    sel = 0;
    $('#results').innerHTML = !t.ok ? failed(t) : body.packages.map((i, k) => `<button data-p="${i}" class="${k === 0 ? 'sel' : ''}"><span class="eco">${esc(eco(O.packages[i].id))}</span><span>${esc(short(O.packages[i].id))}</span></button>`).join('') + `<p>${num(body.total)} match <code>*${esc(v)}*</code>${body.total > body.packages.length ? `, first ${body.packages.length} shown` : ''} · ↑↓ Enter</p>`;
    $('#results').classList.add('on');
  }, 40);
});
$('#q').addEventListener('keydown', (e) => {
  const bs = pick();
  if (!bs.length) return;
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    e.preventDefault();
    sel = (sel + (e.key === 'ArrowDown' ? 1 : bs.length - 1)) % bs.length;
    bs.forEach((b, k) => b.classList.toggle('sel', k === sel));
    bs[sel].scrollIntoView({ block: 'nearest' });
  } else if (e.key === 'Enter' && bs[sel]) {
    e.preventDefault();
    focus(Number(bs[sel].dataset.p));
    $('#results').classList.remove('on');
  }
});
document.addEventListener('keydown', (e) => {
  if (e.key === '/' && document.activeElement !== $('#q')) { e.preventDefault(); $('#q').focus(); }
  if (e.key === 'Escape') { if ($('#results').classList.contains('on')) e.preventDefault(); ctl.search?.abort(); $('#results').classList.remove('on'); }
});

function busy(on) { for (const id of ['#load', '#demo', '#clear']) $(id).disabled = on; }

async function post(path, body) {
  const res = await fetch(path, { method: 'POST', body });
  const answer = await res.json().catch(() => ({ error: `${res.status} ${res.statusText}` }));
  return res.ok ? answer : { error: answer.error ?? `${res.status}` };
}

async function addFiles(files) {
  if (!files.length) return;
  busy(true);
  const refused = [];
  let lastOk = true;
  for (const [i, file] of files.entries()) {
    const last = i === files.length - 1;
    status(`Composing ${i + 1} of ${files.length}: ${file.name} (${bytes(file.size)})`);
    lastOk = false;
    if (file.size > S.maxUpload) { refused.push(`${file.name}: ${bytes(file.size)} is over the ${bytes(S.maxUpload)} limit`); continue; }
    const answer = await post(`api/add?name=${encodeURIComponent(file.name)}&view=${last ? 1 : 0}`, file);
    if (answer.error) refused.push(`${file.name}: ${answer.error}`); else lastOk = true;
  }
  if (!lastOk) await post('api/refresh');
  status(refused.length ? `Refused ${refused.length} of ${files.length}: ${refused.join(' · ')}` : '', refused.length > 0);
  busy(false);
  await refresh();
}

async function addDemo() {
  busy(true);
  status('Composing the synthetic monorepo');
  const answer = await post('api/demo');
  status(answer.error ?? '', !!answer.error);
  busy(false);
  await refresh();
}

$('#load').addEventListener('click', () => $('#files').click());
$('#files').addEventListener('change', (e) => { const files = [...e.target.files]; e.target.value = ''; addFiles(files); });
$('#demo').addEventListener('click', addDemo);
$('#clear').addEventListener('click', async () => { busy(true); await post('api/clear'); busy(false); status(''); await refresh(); });
$('#show-adds').addEventListener('click', () => $('#adds').classList.toggle('on'));
addEventListener('dragover', (e) => { e.preventDefault(); document.body.classList.add('drop-on'); });
addEventListener('dragleave', (e) => { if (!e.relatedTarget) document.body.classList.remove('drop-on'); });
addEventListener('drop', (e) => { e.preventDefault(); document.body.classList.remove('drop-on'); addFiles([...e.dataTransfer.files]); });

const recolor = () => { C = null; draw(); };
const modes = ['system', 'light', 'dark'];
$('#theme').addEventListener('click', () => {
  const now = document.documentElement.dataset.theme ?? 'system';
  const next = modes[(modes.indexOf(now) + 1) % 3];
  if (next === 'system') delete document.documentElement.dataset.theme; else document.documentElement.dataset.theme = next;
  recolor();
});
matchMedia('(prefers-color-scheme: dark)').addEventListener('change', recolor);
addEventListener('resize', layout);

setInterval(async () => { const s = await fetch('api/scan').then((r) => r.json()).catch(() => null); if (s) { const changed = s.generation !== G; S = s; strip(); if (changed) refresh(); } }, 3000);

refresh();
}
