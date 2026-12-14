'use strict';
// Accord UI: configurations, analysis, decisions, export. Plain ES2020.
// The render* functions are pure (data in, HTML string out). Everything that touches the page lives in refresh()
// and in the browser-only boot at the bottom.
const esc = s => String(s ?? '').replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
const chip = (kind, t) => `<span class="chip-${kind}">${esc(t)}</span>`;
const ico = n => `<svg class="ico" aria-hidden="true"><use href="#i-${n}"/></svg>`;
const mono = k => `<span class="mono">${esc(k)}</span>`;
const pairTitle = (a, b) => `${mono(a)}<span class="arrow">↔</span>${mono(b)}`;
const num = n => (typeof n === 'number' ? String(n).replace(/\B(?=(\d{3})+(?!\d))/g, ',') : esc(n));
const card = (title, body, n) =>
  `<div class="card"><h3>${esc(title)}${n === undefined ? '' : ' ' + chip('info', n)}</h3>${body}</div>`;
const pairKey = c => `${c.a}|${c.b}`;
const CHOICES = [['sonar', 'keep Sonar'], ['tidy', 'keep clang-tidy'], ['option', 'apply the option'], ['both', 'keep both']];
// "sonar" keeps the first rule of the pair, "tidy" the second one: two rules of the same tool are told apart by name
const choiceLabel = (c, v) => {
  const same = String(c.a).includes(':') === String(c.b).includes(':');
  return same && v === 'sonar' ? 'keep ' + c.a : same && v === 'tidy' ? 'keep ' + c.b : (CHOICES.find(x => x[0] === v) || [0, v])[1];
};
const EXEC = { 'non testable': 'warn', "dépend d'un seuil": 'info' };
const LIMIT = 8;

// badge of a side that is not a loaded file: the default, or derived from the other side (derived_from: "tidy" for a
// Sonar profile, "sonar" for a .clang-tidy)
const DERIVED_BADGE = { tidy: 'derived from .clang-tidy', sonar: 'derived from the Sonar profile' };
const originBadge = c => (c.origin === 'derived' ? (DERIVED_BADGE[c.derived_from] || 'derived, default') : 'default');

// ---- grouped lists (iOS "inset grouped") ----
const row = (main, chips, note) =>
  `<div class="row"><div class="row-line"><div class="row-main">${main}</div>${chips ? `<div class="row-chips">${chips}</div>` : ''}</div>` +
  `${note ? `<div class="row-note">${esc(note)}</div>` : ''}</div>`;
function group(seg, title, rows) {
  let inner;
  if (!rows.length) inner = '<div class="row-empty">No items.</div>';
  else {
    inner = rows.slice(0, LIMIT).join('');
    if (rows.length > LIMIT) {
      const n = rows.length - LIMIT;
      inner += `<details class="more" data-total="${n}"><summary>Show ${n} more</summary>${rows.slice(LIMIT).join('')}</details>`;
    }
  }
  return `<section class="group" data-seg="${esc(seg)}"><h3 class="group-title"><span>${esc(title)}</span><span class="group-count">${rows.length}</span></h3>` +
    `<div class="inset">${inner}</div></section>`;
}

function cfgLine(label, c) {
  const def = c.origin === 'default' || c.origin === 'derived';
  const name = c.name ? `${esc(c.name)}${c.rules ? ' (' + esc(c.rules) + ' rules)' : ''}` : esc(label);
  const badge = def ? `<span class="badge-default">${originBadge(c)}</span>` : chip('ok', 'file loaded');
  return `<div class="card"><h3>${esc(label === 'sonar' ? 'Sonar profile' : 'clang-tidy configuration')}</h3><p>${name} ${badge}</p></div>`;
}
function renderConfig(st) {
  return cfgLine('sonar', st.sonar || { origin: 'default' }) + cfgLine('tidy', st.tidy || { origin: 'derived' });
}

// ---- analysis ----
function sections(a) {
  const u = a.unknown || {};
  const ov = x => row(pairTitle(x.a, x.b), chip('info', x.relation) + chip(EXEC[x.execution] || 'info', x.execution), x.note);
  const unknown = [...(u.sonar || []).map(k => row(mono(k), chip('warn', 'unknown Sonar rule'))),
    ...(u.sonar_params || []).map(k => row(mono(Array.isArray(k) ? k.join(' ') : k), chip('warn', 'unknown parameter')))];
  const only = k => row(mono(k));
  return [
    { seg: 'dup', title: 'Duplicates', tone: 'bad', find: true, rows: (a.duplicates || []).map(d => row(pairTitle(d.a, d.b), chip('bad', 'duplicate'))) },
    { seg: 'overlap', title: 'Overlaps', tone: 'info', find: true, rows: (a.overlaps || []).map(ov) },
    { seg: 'gated', title: 'Threshold-dependent', tone: 'info', find: true, rows: (a.gated || []).map(ov) },
    { seg: 'params', title: 'Parameters', tone: 'warn', find: true, rows: (a.params || []).map(p => row(
      `${mono(p.sonar + ' ' + p.param)}<span class="arrow">↔</span>${mono(p.tidy)}`,
      chip(p.same_values ? 'ok' : 'warn', p.same_values ? 'same values' : 'different values'),
      `Sonar: ${p.param} = ${p.sonar_value ?? ''}; clang-tidy: ${p.tidy_value ?? 'not set'} (equivalent ${p.equivalent_tidy ?? ''}). ${p.observation ?? ''}`.trim())) },
    { seg: 'unknown', title: 'Unknown', tone: 'warn', find: true, rows: unknown },
    { seg: 'alias', title: 'Duplicate aliases', tone: 'info', rows: (a.alias_duplicates || []).map(d => row(mono(d.check), '', (d.names || []).join(', '))) },
    { seg: 'only-sonar', title: 'Sonar only', tone: 'neutral', rows: (a.only_sonar || []).map(only) },
    { seg: 'only-tidy', title: 'clang-tidy only', tone: 'neutral', rows: (a.only_tidy || []).map(only) },
  ];
}
// findings: duplicates + overlaps + gated + unknown + params
const totalFindings = a => sections(a || {}).filter(s => s.find).reduce((n, s) => n + s.rows.length, 0);

function infoCard(a) {
  const m = a.meta || {}, c = a.coverage || {}, t = a.tidy || {};
  const item = (n, l) => `<div class="info-item"><div class="info-n">${n}</div><div class="info-l">${l}</div></div>`;
  return `<div class="card info-card" data-seg="info"><div class="info-grid">` +
    item(num((a.sonar || {}).enabled), 'active Sonar rules') +
    item(num(t.enabled), `active clang-tidy checks${t.primary !== undefined ? ' (' + esc(t.primary) + ' primary)' : ''}`) +
    item(`${num(c.cross_pairs_reviewed)}<span class="info-of"> / ${num(c.cross_pairs_possible)}</span>`, 'pairs reviewed') +
    `</div><p class="info-foot">The other pairs remain “not reviewed”.` +
    (m['clang-tidy'] ? ` clang-tidy ${esc(m['clang-tidy'])}.` : '') + `</p>` +
    (a.inherit ? `<p class="info-foot">${chip('warn', 'InheritParentConfig ignored')}</p>` : '') + `</div>`;
}
let seg = 'all';
function renderAnalysis(a) {
  const secs = sections(a);
  const tiles = secs.filter(s => s.seg !== 'alias').map(s =>
    `<button type="button" class="stat tone-${s.tone}${s.rows.length ? '' : ' is-zero'}${seg === s.seg ? ' selected' : ''}" data-seg="${s.seg}">` +
    `<span class="stat-n">${num(s.rows.length)}</span><span class="stat-l">${esc(s.title)}</span></button>`).join('');
  return `<div class="stats stats-7">${tiles}</div>` + infoCard(a) + secs.map(s => group(s.seg, s.title, s.rows)).join('') +
    '<div class="empty-state" data-none hidden>No results for this filter.</div>';
}
function renderTabs(a) {
  const seg1 = (id, t, n) => `<button type="button" role="tab" data-seg="${id}" aria-selected="${seg === id}">${esc(t)}${n === undefined ? '' : `<span class="seg-n">${num(n)}</span>`}</button>`;
  return seg1('all', 'All') + sections(a).map(s => seg1(s.seg, s.title, s.rows.length)).join('');
}

// ---- decisions ----
function renderDecisions(conflicts) {
  conflicts = conflicts || [];
  if (!conflicts.length) return `<div class="empty-state ok">${ico('check-circle')}<div class="empty-title">No conflicts. Nothing to decide.</div></div>`;
  const done = conflicts.filter(c => c.decision).length, total = conflicts.length;
  const head = `<div class="card decisions-head"><div class="dh-text"><div class="dh-title">${done} of ${total} decided</div>` +
    `<div class="muted">Without a decision, the default applies.</div></div>` +
    `<progress class="progress" max="${total}" value="${done}" aria-label="${done} of ${total} decided"></progress></div>`;
  const cards = conflicts.map(c => {
    const k = c.pair || pairKey(c), cur = c.choice;
    const opts = c.fix_options && Object.keys(c.fix_options).length;
    const btns = CHOICES.filter(([v]) => v !== 'option' || opts)
      .map(([v]) => `<button type="button" data-pair="${esc(k)}" data-choice="${v}" aria-pressed="${cur === v ? 'true' : 'false'}">${esc(choiceLabel(c, v))}</button>`).join('');
    const how = c.decision ? chip('ok', 'decided') : chip('info', 'default: ' + choiceLabel(c, c.default_choice));
    const fix = opts ? `<p class="decision-opts">Options: ${esc(Object.entries(c.fix_options).map(([x, y]) => x + ' = ' + y).join(', '))}</p>` : '';
    return `<article class="card decision"><div class="decision-head"><div class="decision-title">${pairTitle(c.a, c.b)}</div>` +
      `<div class="row-chips">${chip('info', c.kind)}${how}</div></div><p class="decision-reason">${esc(c.reason)}</p>${fix}` +
      `<div class="segmented" role="group" aria-label="Choice for ${esc(c.a)} and ${esc(c.b)}">${btns}</div></article>`;
  });
  return head + cards.join('');
}

// ---- resolution + export ----
function renderResolution(r) {
  r = r || {};
  const stat = (n, l, tone) => `<div class="stat tone-${tone}"><span class="stat-n">${num(n)}</span><span class="stat-l">${esc(l)}</span></div>`;
  const d = (r.dropped || []).map(x => row(`${esc(x.rule)}: ${esc(x.reason)}`));
  return `<div class="stats stats-2">${stat((r.sonar || []).length, 'Sonar rules kept', 'ok')}${stat((r.tidy_dropped || []).length, 'clang-tidy checks removed', 'warn')}</div>` +
    group('dropped', 'Removed by your decisions', d);
}
function renderExport() {
  return '<div class="tiles">' + [
    ['clang-tidy', '.clang-tidy', 'The resolved clang-tidy configuration file.', 'code', 'orange'],
    ['sonar', 'Sonar profile (XML)', 'The profile to import into SonarQube.', 'shield', 'blue'],
    ['xlsx', 'Excel', 'Your in-house rules (My linter) and their Sonar rules.', 'table', 'green'],
  ].map(([p, t, d, i, tone]) =>
    `<a class="tile link" href="/api/export/${p}" download><span class="tile-icon tone-${tone}" aria-hidden="true">${ico(i)}</span>` +
    `<div class="tile-text"><div class="tile-title"><h2>${esc(t)}</h2></div><p class="tile-hint">${esc(d)}</p></div>` +
    `<span class="tile-chev" aria-hidden="true">${ico('chevron')}</span></a>`).join('') +
    `<button type="button" class="tile link" data-complete><span class="tile-icon tone-blue" aria-hidden="true">${ico('links')}</span>` +
    `<span class="tile-text"><span class="tile-title"><strong>Complete my config…</strong></span><span class="tile-hint">Compare My linter with this config, choose the levels, export the result.</span></span>` +
    `<span class="tile-chev" aria-hidden="true">${ico('chevron')}</span></button></div>`;
}

// ---- page glue (kept defensive: tests run refresh() under a fake document) ----
async function call(url, opt) {
  const r = await fetch(url, opt);
  if (!r.ok) { let e = {}; try { e = await r.json(); } catch (_) {} throw new Error(e.erreur || 'Error ' + r.status); }
  return r;
}
const $ = id => document.getElementById(id);
const setHtml = (id, h) => { const e = $(id); if (e) e.innerHTML = h; };
const setCount = (id, n) => { const e = $(id); if (e) e.textContent = n ? String(n) : ''; };
let toastTimer;
function toast(text, kind) {
  const t = $('toast'); if (!t) return;
  t.textContent = text; t.className = 'show' + (kind === 'bad' ? ' bad' : '');
  clearTimeout(toastTimer); toastTimer = setTimeout(() => { t.className = ''; }, 2500);
}
function showError(e) {
  setHtml('analyse-body', card('Error', `<p>${chip('bad', e.message)}</p>`));
  toast(e.message, 'bad');
}

// segment + live filter on the analysis lists (DOM only; a no-op under the fake document)
function applyView() {
  const body = $('analyse-body');
  if (!body || !body.querySelectorAll) return;
  const f = $('analyse-filter'), q = ((f && f.value) || '').trim().toLowerCase();
  let shown = 0;
  for (const g of body.querySelectorAll('.group')) {
    let n = 0;
    for (const r of g.querySelectorAll('.row')) { const hit = !q || r.textContent.toLowerCase().includes(q); r.hidden = !hit; if (hit) n++; }
    for (const d of g.querySelectorAll('details.more')) {
      const vis = d.querySelectorAll('.row:not([hidden])').length, s = d.querySelector('summary');
      d.hidden = vis === 0;
      if (q && vis) { d.open = true; d.dataset.auto = '1'; } else if (!q && d.dataset.auto) { d.open = false; delete d.dataset.auto; }
      if (s) s.hidden = !!q; // while filtering, matches are listed flat
    }
    for (const e of g.querySelectorAll('.row-empty')) e.hidden = !!q;
    const vis = (seg === 'all' || g.dataset.seg === seg) && !(q && n === 0);
    g.hidden = !vis;
    if (vis) shown++;
  }
  for (const c of body.querySelectorAll('.info-card')) c.hidden = seg !== 'all' || !!q;
  for (const t of body.querySelectorAll('.stat[data-seg]')) t.classList.toggle('selected', t.dataset.seg === seg);
  for (const n of body.querySelectorAll('[data-none]')) n.hidden = shown > 0;
  const tabs = $('analyse-tabs');
  if (tabs && tabs.querySelectorAll) for (const b of tabs.querySelectorAll('[data-seg]')) b.setAttribute('aria-selected', String(b.dataset.seg === seg));
}
function setSeg(s) { seg = s; applyView(); }

async function refresh() {
  try {
    const st = await (await call('/api/state')).json();
    setHtml('config-state', renderConfig(st));
    for (const [k, c, dflt] of [['sonar', st.sonar || { origin: 'default' }, 'Sonar way core · 176 rules'], ['tidy', st.tidy || { origin: 'derived' }, 'Derived from the Sonar profile']]) {
      const loaded = c.origin === 'loaded';
      const b = $('badge-' + k), t = $('state-' + k), z = $('drop-' + k);
      if (b) { b.textContent = loaded ? 'file loaded' : originBadge(c); b.className = loaded ? 'chip-ok' : 'badge-default'; }
      const named = c.name && c.rules !== undefined ? `${c.name} · ${c.rules} rules` : null;
      if (t) { t.textContent = loaded ? (named || 'File loaded') : (c.derived_from === 'tidy' && named) || dflt; }
      if (z && z.classList) z.classList.toggle('loaded', loaded);
      setHtml('clear-' + k, loaded ? `<button type="button" class="btn-link" data-clear="${k}">Remove</button>` : '');
    }
    const a = await (await call('/api/analysis')).json();
    setHtml('analyse-body', renderAnalysis(a));
    setHtml('analyse-tabs', renderTabs(a));
    setCount('count-analyse', totalFindings(a));
    applyView();
    const r = await (await call('/api/resolution')).json();
    setHtml('decisions-body', renderDecisions(r.conflicts));
    setCount('count-decisions', (r.conflicts || []).filter(c => !c.decision).length);
    setHtml('export-body', renderResolution(r) + renderExport());
  } catch (e) { showError(e); }
}
async function upload(kind, text) {
  try { await call('/api/' + kind, { method: 'POST', body: text }); } catch (e) { showError(e); return; }
  toast((kind === 'sonar' ? 'Sonar profile' : '.clang-tidy') + (text ? ' loaded' : ' removed'));
  await refresh();
}

// ---- browser-only boot: tiles, delegated clicks, panels, hash, keyboard ----
const PANELS = ['configurations', 'analyse', 'decisions', 'linter', 'export', 'data'];
function pickFile(kind) {
  const i = document.createElement('input'); i.type = 'file'; if (kind === 'sonar') i.accept = '.xml,text/xml';
  i.onchange = async () => { if (i.files[0]) await upload(kind, await i.files[0].text()); };
  i.click();
}
function dropZone(id, kind) {
  const z = $(id); if (!z) return;
  const over = on => z.classList.toggle('dragover', on);
  z.addEventListener('dragover', e => { e.preventDefault(); over(true); });
  z.addEventListener('dragleave', () => over(false));
  z.addEventListener('drop', async e => { e.preventDefault(); over(false); const f = e.dataTransfer.files[0]; if (f) await upload(kind, await f.text()); });
  z.addEventListener('click', () => pickFile(kind));
  z.addEventListener('keydown', e => { if (e.target === z && (e.key === 'Enter' || e.key === ' ')) { e.preventDefault(); pickFile(kind); } });
  // "Remove" lives inside the tile: it must not open the file picker
  const slot = $('clear-' + kind);
  if (slot) slot.addEventListener('click', e => {
    e.stopPropagation(); // any click in the slot, even on its padding, must not open the picker
    const b = e.target.closest('[data-clear]'); if (!b) return;
    upload(b.dataset.clear, '');
  });
}
function showPanel(id) {
  if (!PANELS.includes(id)) id = 'configurations';
  for (const p of PANELS) { const s = $(p); if (s) s.hidden = p !== id; }
  for (const n of document.querySelectorAll('.nav-item')) {
    const on = n.dataset.nav === id;
    n.classList.toggle('active', on);
    if (on) n.setAttribute('aria-current', 'page'); else n.removeAttribute('aria-current');
  }
  window.scrollTo({ top: 0, left: 0, behavior: 'instant' });
}
function boot() {
  dropZone('drop-sonar', 'sonar'); dropZone('drop-tidy', 'tidy');
  const ba = $('btn-analyse'); if (ba) ba.addEventListener('click', () => { window.location.hash = '#analyse'; });
  const tabs = $('analyse-tabs');
  if (tabs) tabs.addEventListener('click', e => { const b = e.target.closest('[data-seg]'); if (b) setSeg(b.dataset.seg); });
  const body = $('analyse-body');
  if (body) body.addEventListener('click', e => { const b = e.target.closest('.stat[data-seg]'); if (b) setSeg(seg === b.dataset.seg ? 'all' : b.dataset.seg); });
  const f = $('analyse-filter'); if (f) f.addEventListener('input', applyView);
  // Excel: send the My linter rows (kept in this browser) before downloading, or the sheet is empty
  const ex = $('export-body');
  if (ex) ex.addEventListener('click', e => {
    if (e.target.closest('[data-complete]') && window.AccordLinter) { window.AccordLinter.openCompare(); return; }
    const a = e.target.closest('a[href="/api/export/xlsx"]');
    if (!a || !window.AccordLinter) return;
    e.preventDefault();
    window.AccordLinter.exportXlsx().then(n => {
      if (!n) toast('No rules in “My linter”: the Excel file is empty.', 'bad');
    }).catch(err => toast(err.message, 'bad'));
  });
  const dec = $('decisions-body');
  if (dec) dec.addEventListener('click', async e => {
    const b = e.target.closest('[data-pair]'); if (!b) return;
    try {
      await call('/api/decision', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ pair: b.dataset.pair, choice: b.dataset.choice }) });
    } catch (err) { toast(err.message, 'bad'); return; }
    await refresh();
  });
  window.addEventListener('hashchange', () => showPanel(window.location.hash.slice(1)));
  window.addEventListener('keydown', e => {
    if (!(e.metaKey || e.ctrlKey) || e.altKey || e.shiftKey) return;
    const i = '123456'.indexOf(e.key);
    if (i < 0) return;
    e.preventDefault(); window.location.hash = '#' + PANELS[i];
  });
  showPanel(window.location.hash.slice(1));
  refresh();
}
if (typeof module !== 'undefined') module.exports = { esc, renderConfig, renderAnalysis, renderDecisions, renderResolution, renderExport, refresh };
if (typeof window !== 'undefined') {
  window.accordToast = toast;
  window.accordUpload = upload;
  window.addEventListener('DOMContentLoaded', boot);
}
