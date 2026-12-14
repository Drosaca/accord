/* Accord Data panel: every known link between rules, as a wheel, around one rule, or as a table.
   Plain ES2020. Pure functions first (data in, numbers or HTML out), page glue last. */
(function (root) {
  'use strict';
  const esc = s => String(s ?? '').replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');
  const num = n => String(n).replace(/\B(?=(\d{3})+(?!\d))/g, ',');
  const many = (n, w) => `${num(n)} ${w}${n === 1 ? '' : 's'}`;

  // Strongest first: a pair linked in several ways is drawn once, in the style of its strongest link.
  const KINDS = [
    ['conflict', 'Conflict', 'Shown by compiled and analysed example code'],
    ['contradicts', 'Contradiction', 'Found by reviewing the documentation of both rules'],
    ['exact', 'Equivalent', 'Both rules report the same code'],
    ['partial', 'Partial overlap', 'Some code is reported by both rules'],
    ['param', 'Linked setting', 'A Sonar parameter and a clang-tidy option that set the same thing'],
    ['related', 'Related topic', 'Same topic, different checks'],
    ['alias', 'Alias', 'Two names of the same clang-tidy check'],
    ['former', 'Former name', 'Old name of a rule'],
    ['tested', 'Tested, no conflict shown', 'Example code was run and did not show a conflict'],
    ['shared', 'Shared counterpart', 'Deduced: both overlap the same rule of the other tool'],
    ['refused', 'Reviewed, not linked', 'A suggested link that the review refused'],
  ];
  const RANK = Object.fromEntries(KINDS.map(([k], i) => [k, i]));
  const NAME = Object.fromEntries(KINDS.map(([k, n]) => [k, n]));
  const VERDICT = { fix_conflict: 'Fixing one triggers the other', conflict_no_witness: 'No code found that satisfies both',
    friction: 'Conflict with the default options', fix_breaks_build: 'The automatic fix no longer compiles',
    not_reproduced: 'Conflict not reproduced', unproven: 'Not conclusive' };
  const SCOPES = [['all', 'All'], ['cross', 'Sonar ↔ clang-tidy'], ['sonar', 'Sonar ↔ Sonar'], ['tidy', 'clang-tidy ↔ clang-tidy']];
  // Hidden until asked for: refused links are not links; deduced ones and old names would drown the whole picture.
  const HIDDEN = { all: ['refused', 'shared', 'former'], cross: ['refused'], sonar: ['refused'], tidy: ['refused'], rule: ['refused'] };

  const isSonar = k => k.includes(':');
  const inScope = (l, scope) => {
    const a = isSonar(l.a), b = isSonar(l.b);
    return scope === 'cross' ? a !== b : scope === 'sonar' ? a && b : scope === 'tidy' ? !a && !b : true;
  };

  // Links -> pairs { a, b, links (strongest first) }, strongest pair first.
  function pairs(links) {
    const by = new Map();
    for (const l of links) {
      const k = l.a < l.b ? l.a + '|' + l.b : l.b + '|' + l.a;
      if (!by.has(k)) by.set(k, { a: l.a, b: l.b, links: [] });
      by.get(k).links.push(l);
    }
    const out = [...by.values()];
    for (const p of out) p.links.sort((x, y) => RANK[x.kind] - RANK[y.kind]);
    return out.sort((x, y) => RANK[x.links[0].kind] - RANK[y.links[0].kind] || x.a.localeCompare(y.a, 'en', { numeric: true }) || x.b.localeCompare(y.b));
  }

  // What the filters let through. opt: { scope, hidden: Set, config, rule }
  function select(data, opt) {
    const active = opt.config ? new Set(data.nodes.filter(n => n.active).map(n => n.key)) : null;
    const base = data.links.filter(l => (opt.rule ? l.a === opt.rule || l.b === opt.rule : inScope(l, opt.scope)) &&
      (!active || (active.has(l.a) && active.has(l.b))));
    const counts = {};
    for (const l of base) counts[l.kind] = (counts[l.kind] || 0) + 1;
    return { counts, links: base.filter(l => !opt.hidden.has(l.kind)) };
  }

  // ---- wheel ----
  const SIZE = 1120, C = SIZE / 2, LABELS_MAX = 150;
  const polar = (deg, r) => { const t = (deg - 90) * Math.PI / 180; return [C + r * Math.cos(t), C + r * Math.sin(t)]; };
  const pt = ([x, y]) => x.toFixed(1) + ' ' + y.toFixed(1);

  // Places the rules on the circle: by group, Sonar on the left and clang-tidy on the right when both are there.
  // Inside a group, rules are sorted against the direction of their neighbours, so that links cross less.
  function layout(nodes, prs) {
    const sides = [nodes.filter(n => !n.sonar), nodes.filter(n => n.sonar)].filter(s => s.length);
    const near = new Map(nodes.map(n => [n.key, []]));
    for (const p of prs) { near.get(p.a).push(p.b); near.get(p.b).push(p.a); }
    const at = new Map(), bands = [];
    sides.forEach((side, i) => {
      const by = new Map();
      for (const n of side) { if (!by.has(n.group)) by.set(n.group, []); by.get(n.group).push(n); }
      const last = g => (g === 'Former names' ? 1 : 0);
      const groups = [...by].sort((x, y) => last(x[0]) - last(y[0]) || y[1].length - x[1].length || x[0].localeCompare(y[0]));
      const span = 360 / sides.length, margin = sides.length > 1 ? 5 : 0, gap = Math.min(1.6, span / 4 / groups.length);
      const step = (span - 2 * margin - gap * groups.length) / side.length;
      let deg = i * span + margin + gap / 2;
      for (const [name, list] of groups) {
        const b = { name, list, sonar: list[0].sonar, from: deg, to: deg + step * list.length };
        bands.push(b); deg = b.to + gap;
      }
    });
    const place = b => b.list.forEach((n, i) => at.set(n.key, b.from + (b.to - b.from) * (i + .5) / b.list.length));
    bands.forEach(place);
    for (let round = 0; round < 6; round++) {
      for (const b of bands) {
        const mid = (b.from + b.to) / 2;
        const pull = new Map(b.list.map(n => {
          const l = near.get(n.key);
          return [n.key, l.length ? l.reduce((s, k) => s + (at.get(k) - mid + 720) % 360, 0) / l.length : 180];
        }));
        b.list.sort((x, y) => pull.get(y.key) - pull.get(x.key) || x.key.localeCompare(y.key));
        place(b);
      }
    }
    return { at, bands, near };
  }

  function curve(a, b, r, bandOf) {
    const A = bandOf.a, B = bandOf.b;
    const d = Math.abs(((a - b + 540) % 360) - 180); // angle between the two ends
    const depth = r * (1 - Math.min(1, .25 + d / 110)) * .9;
    // control points lean to the middle of the group: neighbours travel together
    const lean = (x, g) => x + ((g.from + g.to) / 2 - x) * .55;
    return `M${pt(polar(a, r))}C${pt(polar(A === B ? a : lean(a, A), Math.max(depth, r * .12)))} ${pt(polar(A === B ? b : lean(b, B), Math.max(depth, r * .12)))} ${pt(polar(b, r))}`;
  }

  function wheel(nodes, prs) {
    if (!prs.length) return '<div class="empty">No link with these filters.</div>';
    const used = new Set(prs.flatMap(p => [p.a, p.b]));
    nodes = nodes.filter(n => used.has(n.key));
    const labels = nodes.length <= LABELS_MAX, R = labels ? 300 : 410;
    const { at, bands, near } = layout(nodes, prs);
    const bandOf = new Map(bands.flatMap(b => b.list.map(n => [n.key, b])));
    const lines = prs.map((p, i) => ({ p, i })).reverse().map(({ p, i }) =>
      `<path class="dl-link k-${p.links[0].kind}" data-i="${i}" d="${curve(at.get(p.a), at.get(p.b), R - 6, { a: bandOf.get(p.a), b: bandOf.get(p.b) })}"/>`).join('');
    // wide invisible strokes make thin lines easy to point at, as long as they do not cover each other
    const hits = prs.length <= 250 ? prs.map((p, i) =>
      `<path class="dl-hit" data-i="${i}" d="${curve(at.get(p.a), at.get(p.b), R - 6, { a: bandOf.get(p.a), b: bandOf.get(p.b) })}"/>`).join('') : '';
    const room = 2 * Math.PI * R * (at.size > 1 ? 1 : 0) / nodes.length;
    const dots = nodes.map(n => {
      const [x, y] = polar(at.get(n.key), R), deg = near.get(n.key).length;
      const r = Math.max(1.6, Math.min(2 + Math.sqrt(deg) * .9, Math.max(1.8, room * .6), 7));
      return `<circle class="dl-dot${n.active ? ' is-on' : ''}" data-k="${esc(n.key)}" cx="${x.toFixed(1)}" cy="${y.toFixed(1)}" r="${r.toFixed(1)}"/>`;
    }).join('');
    let text = '';
    if (labels) {
      text = nodes.map(n => {
        const a = at.get(n.key), flip = a > 180, [x, y] = polar(a, R + 12);
        const name = n.key.length > 44 ? n.key.slice(0, 43) + '…' : n.key;
        return `<text class="dl-name" data-k="${esc(n.key)}" x="${x.toFixed(1)}" y="${y.toFixed(1)}" transform="rotate(${(flip ? a + 90 : a - 90).toFixed(2)} ${pt([x, y])})" text-anchor="${flip ? 'end' : 'start'}">${esc(name)}</text>`;
      }).join('');
    } else {
      const taken = { left: [], right: [] };
      text = bands.map(b => {
        const big = b.to - b.from > 180 ? 1 : 0;
        return `<path class="dl-band" d="M${pt(polar(b.from, R + 14))}A${R + 14} ${R + 14} 0 ${big} 1 ${pt(polar(b.to, R + 14))}"/>`;
      }).join('') + [...bands].sort((x, y) => y.list.length - x.list.length).map(b => {
        const mid = (b.from + b.to) / 2, [x, y] = polar(mid, R + 26), side = mid > 180 ? 'left' : 'right';
        if (taken[side].some(t => Math.abs(t - y) < 16)) return ''; // the tooltip of its rules still names the group
        taken[side].push(y);
        return `<text class="dl-group" x="${x.toFixed(1)}" y="${y.toFixed(1)}" text-anchor="${side === 'left' ? 'end' : 'start'}">${esc(b.name)} <tspan>${b.list.length}</tspan></text>`;
      }).join('');
    }
    const both = nodes.some(n => n.sonar) && nodes.some(n => !n.sonar);
    const pad = labels ? 0 : 110; // room for the group names on both sides
    const top = labels ? 0 : C - R - (both ? 66 : 44), low = labels ? 0 : C - R - 44; // nothing to show above and below the circle
    const heads = both ? `<text class="dl-side" x="${C - 26}" y="${top + 24}" text-anchor="end">Sonar</text><text class="dl-side" x="${C + 26}" y="${top + 24}">clang-tidy</text>` : '';
    return `<svg class="dl-wheel" viewBox="${-pad} ${top} ${SIZE + 2 * pad} ${SIZE - top - low}" data-r="${R}" role="img" aria-label="${esc(many(prs.length, 'linked pair'))} between ${esc(many(nodes.length, 'rule'))}; the Table view lists them">` +
      `<g class="dl-links">${lines}${hits}</g>${dots}${text}${heads}</svg>`;
  }

  // ---- around one rule ----
  const CARD = 76, GAP = 10;
  const chips = p => p.links.map(l => `<span class="dl-tag"><i class="dl-key k-${l.kind}"></i>${esc(NAME[l.kind])}</span>`).join('');
  const why = l => [VERDICT[l.verdict], l.kind === 'shared' ? 'Through ' + l.note : l.note].filter(Boolean).join('. ');

  function around(data, key, prs) {
    const node = new Map(data.nodes.map(n => [n.key, n]));
    const me = node.get(key);
    if (!me) return '<div class="card empty">Unknown rule.</div>';
    const other = p => (p.a === key ? p.b : p.a);
    const left = prs.filter(p => isSonar(other(p))), right = prs.filter(p => !isSonar(other(p)));
    const h = Math.max(left.length, right.length, 2) * (CARD + GAP) - GAP;
    const col = list => `<div class="dl-col">${list.map(p => {
      const n = node.get(other(p));
      return `<button type="button" class="dl-card${n.active ? ' is-on' : ''}" data-k="${esc(n.key)}" title="${esc(n.key + (n.title ? '\n' + n.title : ''))}">` +
        `<span class="dl-ckey">${esc(n.key)}</span><span class="dl-ctitle">${esc(n.title || n.group)}</span><span class="dl-tags">${chips(p)}</span></button>`;
    }).join('')}</div>`;
    const wires = (list, toRight) => {
      const top = (h - (list.length * (CARD + GAP) - GAP)) / 2;
      return `<svg class="dl-wires" width="120" height="${h}" viewBox="0 0 120 ${h}" aria-hidden="true">` + list.map((p, i) => {
        const y = top + i * (CARD + GAP) + CARD / 2, m = h / 2;
        return `<path class="dl-link k-${p.links[0].kind}" d="${toRight ? `M0 ${m}C60 ${m} 60 ${y} 120 ${y}` : `M120 ${m}C60 ${m} 60 ${y} 0 ${y}`}"/>`;
      }).join('') + '</svg>';
    };
    const mine = `<div class="dl-me"><span class="dl-ckey">${esc(key)}</span><strong>${esc(me.title || me.group)}</strong>` +
      `<span class="dl-mgroup">${esc(me.sonar ? 'Sonar' : 'clang-tidy')} · ${esc(me.group)} · ${me.active ? 'in my config' : 'not in my config'}</span></div>`;
    const rows = prs.flatMap(p => p.links.map(l => `<div class="row"><div class="row-line"><div class="row-main"><span class="mono">${esc(other(p))}</span></div>` +
      `<div class="row-chips"><span class="dl-tag"><i class="dl-key k-${l.kind}"></i>${esc(NAME[l.kind])}</span></div></div>${why(l) ? `<div class="row-note">${esc(why(l))}</div>` : ''}</div>`)).join('');
    return `<div class="card dl-around"><div class="dl-heads"><span>Sonar</span><span>clang-tidy</span></div>` +
      `<div class="dl-flow" style="height:${h}px">${col(left)}${wires(left, false)}${mine}${wires(right, true)}${col(right)}</div></div>` +
      (rows ? `<section><h3 class="group-title"><span>Why they are linked</span></h3><div class="inset">${rows}</div></section>` : '<div class="card empty">No link with these filters.</div>');
  }

  // ---- table ----
  const PAGE = 200;
  function matches(p, node, q) {
    return !q || [p.a, p.b, (node.get(p.a) || {}).title, (node.get(p.b) || {}).title].some(x => (x || '').toLowerCase().includes(q));
  }
  function table(data, prs, q, limit) {
    const node = new Map(data.nodes.map(n => [n.key, n]));
    const found = prs.filter(p => matches(p, node, (q || '').trim().toLowerCase()));
    if (!found.length) return '<div class="card empty">No link with these filters.</div>';
    const cell = k => `<button type="button" class="dl-ref" data-k="${esc(k)}">${esc(k)}</button><div class="dl-ttitle">${esc((node.get(k) || {}).title)}</div>`;
    const shown = found.slice(0, limit || PAGE);
    return `<div class="card dl-table"><table><thead><tr><th scope="col">Rule</th><th scope="col">Linked with</th><th scope="col">Link</th><th scope="col">Why</th></tr></thead><tbody>` +
      shown.map(p => `<tr><td>${cell(p.a)}</td><td>${cell(p.b)}</td><td><span class="dl-tags">${chips(p)}</span></td><td class="dl-why">${p.links.map(l => esc(why(l))).filter(Boolean).join('<br>')}</td></tr>`).join('') +
      `</tbody></table>${found.length > shown.length ? `<button type="button" class="btn dl-more" data-more>Show ${num(Math.min(PAGE, found.length - shown.length))} more of ${num(found.length)}</button>` : ''}</div>`;
  }

  function legend(counts, hidden) {
    return KINDS.filter(([k]) => counts[k]).map(([k, name, tip]) =>
      `<button type="button" class="dl-leg" data-kind="${k}" aria-pressed="${!hidden.has(k)}" title="${esc(tip)}"><i class="dl-key k-${k}"></i>${esc(name)}<span class="dl-n">${num(counts[k])}</span></button>`).join('');
  }

  // Absence of a link is not a result: say how much was examined.
  function coverage(c, scope) {
    const line = (x, w) => `${num(x.examined)} of ${num(x.possible)} ${w} pairs were examined`;
    const parts = { cross: [line(c.cross, 'Sonar / clang-tidy')], sonar: [line(c.sonar, 'Sonar / Sonar')], tidy: [line(c.tidy, 'clang-tidy / clang-tidy')] };
    return (parts[scope] || [...parts.cross, ...parts.sonar, ...parts.tidy]).join('; ') +
      '. No link means “not examined”, never “no conflict”. Aliases, former names and shared counterparts come from the catalogues, not from that review.';
  }

  // Best rule for a typed text: exact key, then key, then title.
  function find(nodes, q) {
    q = q.trim().toLowerCase();
    if (!q) return null;
    const key = n => n.key.toLowerCase();
    return nodes.find(n => key(n) === q || key(n) === 'cpp:' + q) || nodes.find(n => key(n).includes(q)) || nodes.find(n => n.title.toLowerCase().includes(q)) || null;
  }

  const api = { KINDS, pairs, select, layout, wheel, around, table, legend, coverage, find, isSonar };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  if (!root.document) return;

  // ---- page ----
  const doc = root.document, $ = id => doc.getElementById(id);
  let data = null, prs = [], limit = PAGE;
  const view = { scope: 'all', mode: 'wheel', rule: null, config: false, q: '' };
  const hidden = Object.fromEntries(Object.entries(HIDDEN).map(([k, v]) => [k, new Set(v)]));
  const hiddenNow = () => hidden[view.rule ? 'rule' : view.scope];

  function render() {
    if (!data) return;
    const set = hiddenNow(), s = select(data, { scope: view.scope, hidden: set, config: view.config, rule: view.rule });
    prs = pairs(s.links);
    hideTip();
    $('data-scopes').innerHTML = SCOPES.map(([k, t]) => `<button type="button" data-scope="${k}" aria-selected="${!view.rule && view.scope === k}" role="tab">${t}</button>`).join('');
    for (const b of $('data-modes').children) b.setAttribute('aria-pressed', String(!view.rule && b.dataset.mode === view.mode));
    $('data-config').checked = view.config;
    $('data-legend').innerHTML = legend(s.counts, set);
    const rules = new Set(prs.flatMap(p => [p.a, p.b])), seen = data.nodes.filter(n => rules.has(n.key) && n.group !== 'Former names');
    const nSonar = seen.filter(n => n.sonar).length, nTidy = seen.length - nSonar;
    $('data-summary').textContent = [many(prs.length, 'linked pair'), nSonar && many(nSonar, 'Sonar rule'), nTidy && many(nTidy, 'clang-tidy check')].filter(Boolean).join(' · ');
    $('data-back').hidden = !view.rule;
    $('data-body').innerHTML = view.rule ? around(data, view.rule, prs)
      : view.mode === 'table' ? table(data, prs, view.q, limit) : `<div class="card dl-stage">${wheel(data.nodes, prs)}</div>`;
    $('data-note').textContent = coverage(data.coverage, view.rule ? 'all' : view.scope);
    $('data-hint').textContent = view.rule ? 'Click a rule to move to it.' : view.mode === 'table' ? 'Click a rule to see its links.'
      : 'Point at a rule or a line for details, click a rule to open it. A filled dot is a rule of your config.';
  }
  function open(key) {
    view.rule = key; render();
    const b = $('data-back'); b.focus({ preventScroll: true });
    if ($('data-toolbar').getBoundingClientRect().top < 0) $('data-toolbar').scrollIntoView({ block: 'start' });
  }
  function load() {
    return root.fetch('/api/links').then(r => { if (!r.ok) throw new Error('Error ' + r.status); return r.json(); }).then(d => {
      data = d;
      $('data-rules').innerHTML = d.nodes.map(n => `<option value="${esc(n.key)}">${esc(n.title)}</option>`).join('');
      render();
    }).catch(e => { $('data-body').innerHTML = `<div class="card empty">${esc(e.message)}</div>`; });
  }

  // tooltip + highlight
  const tip = doc.createElement('div'); tip.className = 'dl-tip'; tip.hidden = true;
  let hot = null;
  function hideTip() { tip.hidden = true; hot = null; }
  function line(cls, text) { const e = doc.createElement('div'); e.className = cls; e.textContent = text; tip.appendChild(e); return e; }
  function showTip(x, y) {
    tip.hidden = false;
    const w = tip.offsetWidth, h = tip.offsetHeight;
    tip.style.left = Math.max(8, Math.min(x + 16, root.innerWidth - w - 8)) + 'px';
    tip.style.top = Math.max(8, y + 16 + h > root.innerHeight ? y - h - 12 : y + 16) + 'px';
  }
  function cool(svg) {
    svg.classList.remove('has-hot');
    for (const e of svg.querySelectorAll('.is-hot')) e.classList.remove('is-hot');
    svg.style.cursor = ''; hideTip();
  }
  function heat(svg, id, idx, keys) {
    if (hot === id) return false;
    cool(svg); hot = id; svg.classList.add('has-hot');
    const ks = new Set(keys), is = new Set(idx.map(String));
    for (const e of svg.querySelectorAll('.dl-link')) if (is.has(e.dataset.i)) e.classList.add('is-hot');
    for (const e of svg.querySelectorAll('[data-k]')) if (ks.has(e.dataset.k)) e.classList.add('is-hot');
    return true;
  }
  // The dots are tiny: the nearest one within reach answers for the whole rim.
  function dotAt(svg, e) {
    const m = svg.getScreenCTM(); if (!m) return null;
    const p = new root.DOMPoint(e.clientX, e.clientY).matrixTransform(m.inverse());
    const away = Math.hypot(p.x - C, p.y - C), R = Number(svg.dataset.r);
    if (away < R - 14 || away > R + (svg.querySelector('.dl-name') ? 250 : 40)) return null;
    const a = Math.atan2(p.y - C, p.x - C); let best = null, d = 24 / R;
    for (const c of svg.querySelectorAll('.dl-dot')) {
      let t = Math.abs(Math.atan2(c.cy.baseVal.value - C, c.cx.baseVal.value - C) - a); if (t > Math.PI) t = 2 * Math.PI - t;
      if (t < d) { d = t; best = c.dataset.k; }
    }
    return best;
  }
  function move(e) {
    const svg = e.target.closest && e.target.closest('.dl-wheel');
    if (!svg) { const w = doc.querySelector('.dl-wheel'); if (w && hot) cool(w); return; }
    const k = dotAt(svg, e);
    if (k) {
      const idx = prs.map((p, i) => i).filter(i => prs[i].a === k || prs[i].b === k), n = data.nodes.find(x => x.key === k);
      if (heat(svg, k, idx, idx.flatMap(i => [prs[i].a, prs[i].b]))) {
        tip.textContent = ''; line('dl-tkey', k); if (n.title) line('', n.title);
        line('dl-tsub', `${n.group} · ${n.active ? 'in my config' : 'not in my config'}`);
        const c = {}; for (const i of idx) { const t = prs[i].links[0].kind; c[t] = (c[t] || 0) + 1; }
        for (const [kind] of KINDS) if (c[kind]) { const l = line('dl-trow', ''); const i = doc.createElement('i'); i.className = 'dl-key k-' + kind; l.append(i, `${c[kind]} ${NAME[kind]}`); }
        svg.style.cursor = 'pointer';
      }
      showTip(e.clientX, e.clientY); return;
    }
    const i = e.target.dataset && e.target.dataset.i;
    if (i === undefined) { cool(svg); return; }
    const p = prs[i];
    if (heat(svg, 'link' + i, [Number(i)], [p.a, p.b])) {
      tip.textContent = ''; line('dl-tkey', `${p.a} ↔ ${p.b}`);
      for (const l of p.links) { const r = line('dl-trow', ''); const s = doc.createElement('i'); s.className = 'dl-key k-' + l.kind; r.append(s, NAME[l.kind]); if (why(l)) line('dl-tsub', why(l).slice(0, 260) + (why(l).length > 260 ? '…' : '')); }
    }
    showTip(e.clientX, e.clientY);
  }

  function boot() {
    const body = $('data-body'); if (!body) return;
    doc.body.appendChild(tip);
    body.addEventListener('pointermove', move);
    body.addEventListener('pointerleave', () => { const w = doc.querySelector('.dl-wheel'); if (w) cool(w); });
    body.addEventListener('click', e => {
      if (e.target.closest('[data-more]')) { limit += PAGE; render(); return; }
      const b = e.target.closest('button[data-k]'); if (b) { open(b.dataset.k); return; }
      const svg = e.target.closest('.dl-wheel'), k = svg && dotAt(svg, e); if (k) open(k);
    });
    $('data-scopes').addEventListener('click', e => { const b = e.target.closest('[data-scope]'); if (b) { view.scope = b.dataset.scope; view.rule = null; limit = PAGE; render(); } });
    $('data-modes').addEventListener('click', e => { const b = e.target.closest('[data-mode]'); if (b) { view.mode = b.dataset.mode; view.rule = null; limit = PAGE; render(); } });
    $('data-legend').addEventListener('click', e => {
      const b = e.target.closest('[data-kind]'); if (!b) return;
      const set = hiddenNow(), k = b.dataset.kind; if (set.has(k)) set.delete(k); else set.add(k);
      render(); const again = doc.querySelector(`#data-legend [data-kind="${k}"]`); if (again) again.focus();
    });
    $('data-config').addEventListener('change', e => { view.config = e.target.checked; render(); });
    $('data-back').addEventListener('click', () => { view.rule = null; render(); });
    const q = $('data-search');
    const go = () => { const n = data && find(data.nodes, q.value); if (n) { open(n.key); q.value = ''; view.q = ''; } else if (q.value.trim() && root.accordToast) root.accordToast('No linked rule found', 'bad'); };
    q.addEventListener('input', () => {
      if (view.mode === 'table' && !view.rule) { view.q = q.value; limit = PAGE; render(); }
      else if (data && data.nodes.some(n => n.key === q.value)) go(); // picked in the suggestions
    });
    q.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); go(); } });
    // read again at each visit: "in my config" follows the files loaded since
    const visit = () => { if (root.location.hash === '#data') load(); };
    root.addEventListener('hashchange', visit); visit();
  }
  if (doc.readyState === 'loading') doc.addEventListener('DOMContentLoaded', boot); else boot();
})(typeof window !== 'undefined' ? window : globalThis);
