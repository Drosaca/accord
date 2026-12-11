/* Accord linter builder: plain ES2020. Pure functions first, DOM mount last. */
(function (root) {
  'use strict';
  var KEY = 'accord.linter';
  var LABEL = { valid: 'validated', prop: 'proposed', none: 'no equivalent' };
  // the search returns French confidence keys (forte/moyenne/faible); they stay the internal values
  var CONF = { forte: 'high', moyenne: 'medium', faible: 'low' };
  function confLabel(c) { return CONF[c] || c || ''; }

  function empty() { return { raw: '', cards: [] }; }

  function card(text) {
    return { mine: text, hits: [], pick: null, state: 'prop', query: '' };
  }

  // Pure reducer: (state, action) -> new state.
  function reduce(s, a) {
    s = s || empty();
    var cards = s.cards.slice();
    var c = a.i != null ? Object.assign({}, cards[a.i]) : null;
    switch (a.type) {
      case 'split':
        return { raw: a.raw != null ? a.raw : s.raw, cards: a.rules.map(function (t) {
          return card(typeof t === 'string' ? t : (t && (t.text || t.mine)) || ''); }) };
      case 'hits': // proposals from the search; top hit becomes the proposal
        c.hits = a.hits || [];
        if (c.state !== 'valid') { c.pick = c.hits.length ? c.hits[0].key : null; c.state = c.hits.length ? 'prop' : 'none'; }
        break;
      case 'validate':
        if (c.pick) c.state = 'valid'; else c.state = 'none';
        break;
      case 'choose': {
        var h = a.hit;
        if (!c.hits.some(function (x) { return x.key === h.key; })) c.hits = [h].concat(c.hits);
        c.pick = h.key; c.state = 'valid';
        break;
      }
      case 'none': c.pick = null; c.state = 'none'; break;
      case 'note': c.note = a.note; break;
      case 'query': c.query = a.q; break;
      case 'reset': return empty();
      case 'load': return a.state;
      default: return s;
    }
    cards[a.i] = c;
    return { raw: s.raw, cards: cards };
  }

  function picked(c) {
    return c.pick ? c.hits.filter(function (h) { return h.key === c.pick; })[0] || null : null;
  }

  // Rows sent to PUT /api/linter/rows. Never blocks: unmatched rules are exported too.
  function buildRows(s) {
    return s.cards.map(function (c) {
      var h = picked(c);
      var none = !h || c.state === 'none';
      return {
        mine: c.mine,
        sonar: none ? null : h.key,
        status: none ? LABEL.none : (c.state === 'valid' ? LABEL.valid : LABEL.prop),
        confidence: none ? '' : confLabel(h.confidence),
        note: c.note || ''
      };
    });
  }

  function warnings(s) {
    var rows = buildRows(s), w = [];
    var n = rows.filter(function (r) { return r.sonar === null; }).length;
    var p = rows.filter(function (r) { return r.status === LABEL.prop; }).length;
    var dep = s.cards.filter(function (c) { var h = picked(c); return h && h.deprecated; }).length;
    var low = rows.filter(function (r) { return r.sonar && r.confidence === CONF.faible; }).length;
    if (n) w.push(n + ' rule(s) with no equivalent');
    if (p) w.push(p + ' proposal(s) not validated');
    if (low) w.push(low + ' low-confidence match(es)');
    if (dep) w.push(dep + ' deprecated Sonar rule(s)');
    return w;
  }

  function serialise(s) { return JSON.stringify({ version: 1, raw: s.raw, cards: s.cards }); }

  function parse(text) {
    var o = JSON.parse(text);
    if (!o || !Array.isArray(o.cards)) throw new Error('invalid session');
    return { raw: String(o.raw || ''), cards: o.cards.map(function (c) {
      return { mine: String(c.mine || ''), hits: Array.isArray(c.hits) ? c.hits : [], pick: c.pick || null,
        state: ['valid', 'prop', 'none'].indexOf(c.state) >= 0 ? c.state : 'prop', query: c.query || '', note: c.note || '' };
    }) };
  }

  function save(s, store) { store.setItem(KEY, serialise(s)); }
  function restore(store) {
    try { var t = store.getItem(KEY); return t ? parse(t) : empty(); } catch (e) { return empty(); }
  }

  // ---- Rule picker (pure) ----
  var TYPES = { BUG: 'Bug', VULNERABILITY: 'Vulnerability', CODE_SMELL: 'Code smell' };
  var SEVS = { BLOCKER: 'Blocker', CRITICAL: 'Critical', MAJOR: 'Major', MINOR: 'Minor', INFO: 'Info' };
  var REFS = { misra: 'MISRA', cert: 'CERT', cwe: 'CWE', cppcg: 'C++ Core Guidelines' };
  var EXAMPLE_KIND = { noncompliant: 'Noncompliant', compliant: 'Compliant' };

  // Code examples of a rule, as shown on the Sonar rule page: [{ label, tone, code }] in page order.
  function examples(r) {
    return ((r && r.examples) || []).filter(function (e) { return e && e.code; }).map(function (e) {
      return { label: EXAMPLE_KIND[e.kind] || 'Example', tone: e.kind === 'compliant' ? 'ok' : e.kind === 'noncompliant' ? 'bad' : 'info',
               code: String(e.code).replace(/\s+$/, '') };
    });
  }

  // Search hits enriched with the catalogue details (type, severity, summary, in_profile…); hit fields win.
  function joinHits(hits, catalogue) {
    var by = {};
    (catalogue || []).forEach(function (r) { by[r.key] = r; });
    return (hits || []).map(function (h) { return Object.assign({}, by[h.key] || {}, h); });
  }

  // facets: { types: [], sevs: [], inProfile: bool, hideDeprecated: bool }; empty lists mean "all".
  function filterRules(rules, f) {
    f = f || {};
    return (rules || []).filter(function (r) {
      if (f.types && f.types.length && f.types.indexOf(r.type) < 0) return false;
      if (f.sevs && f.sevs.length && f.sevs.indexOf(r.severity) < 0) return false;
      if (f.inProfile && !r.in_profile) return false;
      if (f.hideDeprecated && r.deprecated) return false;
      return true;
    });
  }

  function sortByKey(rules) {
    return (rules || []).slice().sort(function (a, b) { return a.key.localeCompare(b.key, 'en', { numeric: true }); });
  }

  // What the reducer keeps for a chosen rule; browsing gives no confidence (manual choice).
  function toHit(r) {
    return { key: r.key, title_fr: r.title_fr || null, name: r.name || '', score: r.score || 0,
      confidence: r.confidence || '', matched_terms: r.matched_terms || [], deprecated: !!r.deprecated };
  }

  var api = { reduce: reduce, buildRows: buildRows, warnings: warnings, serialise: serialise,
    parse: parse, save: save, restore: restore, empty: empty, KEY: KEY,
    joinHits: joinHits, filterRules: filterRules, sortByKey: sortByKey, toHit: toHit, examples: examples };

  // ---- DOM (browser only) ----
  function mount(host) {
    var doc = root.document, state = restore(root.localStorage), timers = {};
    function el(tag, cls, text) { var e = doc.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; }
    function btn(cls, text, fn) { var b = el('button', 'btn ' + cls, text); b.type = 'button'; if (fn) b.onclick = fn; return b; }
    function notify(msg, kind) {
      if (typeof root.accordToast === 'function') root.accordToast(msg, kind); else if (kind === 'bad' && root.alert) root.alert(msg);
    }
    function fail(e) { notify(e && e.message ? e.message : String(e), 'bad'); }
    function dispatch(a) { state = reduce(state, a); save(state, root.localStorage); render(); }
    function jfetch(url, opt) {
      return root.fetch(url, opt).then(function (r) { return r.json().then(function (j) {
        if (!r.ok) throw new Error(j && j.erreur || r.statusText); return j; }); });
    }
    function search(i, q, then) {
      jfetch('/api/linter/search?q=' + encodeURIComponent(q)).then(then).catch(function () { then([]); });
    }
    function chip(conf) {
      var cls = conf === 'forte' ? 'chip-ok' : conf === 'faible' ? 'chip-bad' : 'chip-warn';
      return conf ? el('span', 'chip ' + cls, confLabel(conf)) : el('span', 'chip chip-info', 'manual choice');
    }
    function title(h) { return (h.name || h.title_fr || h.key); }

    function renderCard(c, i) {
      var d = el('div', 'card lt-card' + (c.state === 'valid' ? ' lt-done' : ''));
      var cols = el('div', 'lt-cols'), left = el('div', 'lt-col'), right = el('div', 'lt-col');
      left.appendChild(el('div', 'lt-label', 'My rule'));
      left.appendChild(el('div', 'lt-mine', c.mine));
      right.appendChild(el('div', 'lt-label', 'Proposal'));
      var h = picked(c);
      if (h && c.state !== 'none') {
        var p = el('div', 'lt-prop');
        p.appendChild(el('div', 'lt-title', title(h)));
        p.appendChild(el('div', 'lt-key', h.key));
        var chips = el('div', 'lt-chips');
        chips.appendChild(chip(h.confidence));
        chips.appendChild(el('span', 'chip ' + (c.state === 'valid' ? 'chip-ok' : 'chip-info'), c.state === 'valid' ? LABEL.valid : LABEL.prop));
        if (h.deprecated) chips.appendChild(el('span', 'chip chip-warn', 'deprecated'));
        p.appendChild(chips);
        if (h.matched_terms && h.matched_terms.length) p.appendChild(el('div', 'lt-terms', 'Matched terms: ' + h.matched_terms.join(', ')));
        right.appendChild(p);
      } else {
        var np = el('div', 'lt-prop');
        np.appendChild(el('div', 'lt-none', c.state === 'none' ? 'No equivalent kept.' : 'No proposal.'));
        if (c.state === 'none') { var cs = el('div', 'lt-chips'); cs.appendChild(el('span', 'chip chip-bad', LABEL.none)); np.appendChild(cs); }
        right.appendChild(np);
      }
      cols.appendChild(left); cols.appendChild(right); d.appendChild(cols);
      var act = el('div', 'lt-actions');
      var ok = btn('btn-tinted lt-sm', 'Validate', function () { dispatch({ type: 'validate', i: i }); }); ok.disabled = !h;
      var other = btn('lt-sm', 'Choose another');
      var no = btn('lt-sm', 'No equivalent', function () { dispatch({ type: 'none', i: i }); });
      act.appendChild(ok); act.appendChild(other); act.appendChild(no);
      d.appendChild(act);
      other.onclick = function () { openPicker(c, i); };
      d.addEventListener('keydown', function (e) {
        if (e.key === 'Enter' && e.target.tagName !== 'INPUT' && e.target.tagName !== 'BUTTON' && h) { dispatch({ type: 'validate', i: i }); }
      });
      d.tabIndex = 0;
      return d;
    }

    // Rule picker: modal over the whole Sonar catalogue, list + facets on the left, details on the right.
    var catalogue = [];
    function loadCatalogue() { return jfetch('/api/sonar/rules').then(function (r) { catalogue = r; return r; }); }

    function openPicker(c, i) {
      var facets = { types: [], sevs: [], inProfile: false, hideDeprecated: true };
      var base = [], items = [], sel = 0, fromSearch = false, seq = 0, timer = null, first = true;
      var dlg = el('dialog', 'lt-picker'); dlg.setAttribute('aria-label', 'Choose a Sonar rule');

      var head = el('div', 'lt-pk-head'), ht = el('div', 'lt-pk-htext');
      ht.appendChild(el('h2', 'lt-pk-title', 'Choose a Sonar rule'));
      ht.appendChild(el('div', 'lt-pk-mine', c.mine));
      var x = btn('lt-pk-close', '✕', close); x.setAttribute('aria-label', 'Close');
      head.appendChild(ht); head.appendChild(x);

      var left = el('div', 'lt-pk-left');
      var lab = el('label', 'search lt-pk-search');
      var inp = el('input'); inp.type = 'search'; inp.placeholder = 'Search Sonar rules (empty: whole catalogue)';
      inp.setAttribute('aria-label', 'Search for a Sonar rule'); inp.autocomplete = 'off'; inp.value = c.query || c.mine;
      lab.innerHTML = '<svg class="ico" aria-hidden="true"><use href="#i-search"/></svg>';
      lab.appendChild(inp);
      var fbar = el('div', 'lt-pk-facets');
      function group(name, map, list) {
        var g = el('div', 'lt-pk-group'); g.appendChild(el('span', 'lt-pk-glabel', name));
        Object.keys(map).forEach(function (k) {
          g.appendChild(toggle(map[k], false, function (on) {
            var at = list.indexOf(k); if (on && at < 0) list.push(k); if (!on && at >= 0) list.splice(at, 1);
          }));
        });
        return g;
      }
      function toggle(label, on, fn) {
        var b = el('button', 'lt-fchip', label); b.type = 'button'; b.setAttribute('aria-pressed', String(on));
        b.onclick = function () { var v = b.getAttribute('aria-pressed') !== 'true'; b.setAttribute('aria-pressed', String(v)); fn(v); apply(); };
        return b;
      }
      fbar.appendChild(group('Type', TYPES, facets.types));
      fbar.appendChild(group('Severity', SEVS, facets.sevs));
      var gx = el('div', 'lt-pk-group');
      gx.appendChild(toggle('In my config only', false, function (v) { facets.inProfile = v; }));
      gx.appendChild(toggle('Hide deprecated', true, function (v) { facets.hideDeprecated = v; }));
      fbar.appendChild(gx);
      var count = el('div', 'lt-pk-count', 'Loading the catalogue…');
      var ul = el('ul', 'lt-pk-list'); ul.setAttribute('role', 'listbox'); ul.setAttribute('aria-label', 'Sonar rules');
      [lab, fbar, count, ul].forEach(function (n) { left.appendChild(n); });
      var right = el('div', 'lt-pk-detail');
      var body = el('div', 'lt-pk-body'); body.appendChild(left); body.appendChild(right);
      dlg.appendChild(head); dlg.appendChild(body);

      function close() { if (dlg.open && dlg.close) dlg.close(); if (dlg.parentNode) dlg.parentNode.removeChild(dlg); }
      function choose(r) {
        if (!r) return;
        dispatch({ type: 'query', i: i, q: inp.value });
        dispatch({ type: 'choose', i: i, hit: toHit(r) });
        close();
      }
      function mini(text, cls) { return el('span', 'lt-pk-mini' + (cls ? ' ' + cls : ''), text); }

      function paint(scroll) {
        Array.prototype.forEach.call(ul.children, function (li, k) {
          li.setAttribute('aria-selected', String(k === sel));
          if (k === sel && scroll && li.scrollIntoView) li.scrollIntoView({ block: 'nearest' });
        });
        detail(items[sel]);
      }
      function apply() {
        var keep = items[sel] ? items[sel].key : (first ? c.pick : null);
        items = filterRules(base, facets);
        var at = keep ? items.map(function (r) { return r.key; }).indexOf(keep) : -1;
        sel = at >= 0 ? at : 0; first = false;
        count.textContent = items.length + (items.length > 1 ? ' rules' : ' rule') +
          (fromSearch ? ' · ranked by relevance' : ' · full catalogue');
        ul.textContent = '';
        if (!items.length) ul.appendChild(el('li', 'lt-pk-empty', 'No matching rule.'));
        items.forEach(function (r, k) {
          var li = el('li', 'lt-pk-row' + (r.key === c.pick ? ' is-current' : ''));
          li.setAttribute('role', 'option');
          var top = el('div', 'lt-pk-rtop');
          top.appendChild(el('span', 'lt-pk-rtitle', title(r)));
          if (fromSearch && r.confidence) top.appendChild(mini(confLabel(r.confidence), 'conf-' + r.confidence));
          li.appendChild(top);
          var meta = el('div', 'lt-pk-rmeta');
          meta.appendChild(el('span', 'lt-pk-rkey', r.key));
          if (r.severity) meta.appendChild(mini(SEVS[r.severity] || r.severity));
          if (r.type) meta.appendChild(mini(TYPES[r.type] || r.type));
          if (r.in_profile) meta.appendChild(mini('in my config', 'is-in'));
          if (r.deprecated) meta.appendChild(mini('deprecated', 'is-dep'));
          if (r.key === c.pick) meta.appendChild(mini('current choice', 'is-cur'));
          li.appendChild(meta);
          li.onclick = function () { sel = k; paint(false); };
          li.ondblclick = function () { choose(r); };
          ul.appendChild(li);
        });
        paint(true);
      }
      function detail(r) {
        right.textContent = '';
        if (!r) { right.appendChild(el('div', 'lt-pk-none', 'Select a rule to see its details.')); return; }
        right.appendChild(el('h3', 'lt-pk-dtitle', title(r)));
        right.appendChild(el('div', 'lt-key', r.key));
        var chips = el('div', 'lt-chips');
        if (r.type) chips.appendChild(el('span', 'chip chip-info', TYPES[r.type] || r.type));
        if (r.severity) chips.appendChild(el('span', 'chip ' + (/BLOCKER|CRITICAL/.test(r.severity) ? 'chip-bad' : 'chip-warn'), SEVS[r.severity] || r.severity));
        chips.appendChild(r.in_profile ? el('span', 'chip chip-ok', 'Active in my config') : el('span', 'badge-default', 'Not in my config'));
        if (r.deprecated) chips.appendChild(el('span', 'chip chip-warn', 'deprecated'));
        if (fromSearch && r.confidence) chips.appendChild(chip(r.confidence));
        right.appendChild(chips);
        if (fromSearch && r.matched_terms && r.matched_terms.length) right.appendChild(el('div', 'lt-terms', 'Matched terms: ' + r.matched_terms.join(', ')));
        if (r.summary) { right.appendChild(el('div', 'lt-label', 'Description')); right.appendChild(el('p', 'lt-pk-summary', r.summary)); }
        var exs = examples(r);
        if (exs.length) {
          right.appendChild(el('div', 'lt-label', 'Examples'));
          exs.forEach(function (x) {
            var fig = el('figure', 'lt-pk-ex is-' + x.tone);
            fig.appendChild(el('figcaption', 'lt-pk-excap', x.label));
            var pre = el('pre', 'lt-pk-code'); pre.appendChild(el('code', '', x.code));
            fig.appendChild(pre);
            right.appendChild(fig);
          });
        }
        var refs = Object.keys(REFS).filter(function (k) { return r.refs && r.refs[k] && r.refs[k].length; });
        if (refs.length) {
          right.appendChild(el('div', 'lt-label', 'References'));
          var dl = el('dl', 'lt-pk-dl');
          refs.forEach(function (k) { dl.appendChild(el('dt', '', REFS[k])); dl.appendChild(el('dd', '', r.refs[k].join(', '))); });
          right.appendChild(dl);
        }
        if (r.params && r.params.length) {
          right.appendChild(el('div', 'lt-label', 'Parameters'));
          var pl = el('dl', 'lt-pk-dl');
          r.params.forEach(function (p) { pl.appendChild(el('dt', '', p.key || '?')); pl.appendChild(el('dd', '', p['default'] != null ? String(p['default']) : '—')); });
          right.appendChild(pl);
        }
        if (r.tags && r.tags.length) {
          right.appendChild(el('div', 'lt-label', 'Tags'));
          var tg = el('div', 'lt-chips');
          r.tags.forEach(function (t) { tg.appendChild(el('span', 'lt-pk-tag', t)); });
          right.appendChild(tg);
        }
        var bar = el('div', 'lt-pk-actions');
        bar.appendChild(btn('btn-primary', r.key === c.pick ? 'Keep this rule' : 'Choose this rule', function () { choose(r); }));
        right.appendChild(bar);
        right.scrollTop = 0;
      }
      function refresh() {
        var q = inp.value.trim(), my = ++seq;
        if (!q) { base = sortByKey(catalogue); fromSearch = false; apply(); return; }
        jfetch('/api/linter/search?limit=60&q=' + encodeURIComponent(q)).then(function (hits) {
          if (my !== seq) return;
          base = joinHits(hits, catalogue); fromSearch = true; apply();
        }).catch(fail);
      }

      inp.addEventListener('input', function () { clearTimeout(timer); timer = setTimeout(refresh, 200); });
      dlg.addEventListener('keydown', function (e) {
        if (e.target.tagName === 'BUTTON' && e.key === 'Enter') return;
        if (e.key === 'ArrowDown') { sel = Math.min(sel + 1, items.length - 1); paint(true); e.preventDefault(); }
        else if (e.key === 'ArrowUp') { sel = Math.max(sel - 1, 0); paint(true); e.preventDefault(); }
        else if (e.key === 'Enter' && items[sel]) { choose(items[sel]); e.preventDefault(); }
        else if (e.key === 'Escape') { close(); e.preventDefault(); }
      });
      dlg.addEventListener('close', close);
      dlg.addEventListener('click', function (e) { if (e.target === dlg) close(); }); // backdrop

      doc.body.appendChild(dlg);
      if (dlg.showModal) dlg.showModal(); else dlg.setAttribute('open', '');
      detail(null);
      inp.focus(); inp.select();
      // fetched on each open: in_profile follows the profile loaded since the last time
      loadCatalogue().then(refresh).catch(function (e) { count.textContent = 'Catalogue unavailable.'; fail(e); });
    }

    // Persistent top (paste card + toolbar): never rebuilt, so typing is never interrupted by async results.
    var top = el('div', 'lt-top'), listBox = el('div', 'lt-list'), warnBox = el('div', 'lt-warn');
    var paste = el('div', 'card lt-input');
    var ta = el('textarea', 'lt-paste'); ta.value = state.raw; ta.placeholder = 'Paste your rules (one per line or per block)…';
    ta.setAttribute('aria-label', 'Your rules');
    ta.addEventListener('input', function () { state = Object.assign({}, state, { raw: ta.value }); });
    var go = btn('btn-primary', 'Find matches', function () {
      go.disabled = true;
      jfetch('/api/linter/split', { method: 'POST', headers: { 'Content-Type': 'text/plain' }, body: ta.value })
        .then(function (rules) {
          if (rules && rules.rules) rules = rules.rules;
          state = reduce(state, { type: 'split', raw: ta.value, rules: rules });
          save(state, root.localStorage); render();
          state.cards.forEach(function (c, i) {
            search(i, c.mine, function (hits) { dispatch({ type: 'hits', i: i, hits: hits }); });
          });
        }).catch(fail).then(function () { go.disabled = false; });
    });
    var pbar = el('div', 'lt-pbar'); pbar.appendChild(go);
    paste.appendChild(ta); paste.appendChild(pbar);

    var bar = el('div', 'lt-bar');
    var xl = btn('', 'Export Excel', function () { exportXlsx().catch(fail); }); // always enabled
    var ex = btn('', 'Export session', function () {
      var a = doc.createElement('a');
      a.href = URL.createObjectURL(new root.Blob([serialise(state)], { type: 'application/json' }));
      a.download = 'accord-linter-session.json'; a.click();
    });
    var im = el('input'); im.type = 'file'; im.accept = 'application/json'; im.hidden = true; im.title = 'Import a session';
    im.onchange = function () {
      var f = im.files[0]; if (!f) return;
      f.text().then(function (t) { dispatch({ type: 'load', state: parse(t) }); notify('Session imported'); }).catch(fail);
      im.value = '';
    };
    var imb = btn('', 'Import…', function () { im.click(); });
    var rs = btn('btn-danger lt-end', 'Clear', function () { ta.value = ''; dispatch({ type: 'reset' }); });
    [xl, ex, imb, im, rs].forEach(function (b) { bar.appendChild(b); });
    top.appendChild(paste); top.appendChild(bar);
    host.textContent = '';
    [top, warnBox, listBox].forEach(function (x) { host.appendChild(x); });

    function render() {
      if (doc.activeElement !== ta) ta.value = state.raw;
      warnBox.textContent = '';
      warnings(state).forEach(function (t) { warnBox.appendChild(el('span', 'chip chip-warn', t)); });
      listBox.textContent = '';
      state.cards.forEach(function (c, i) { listBox.appendChild(renderCard(c, i)); });
      if (state.cards.length) {
        var sc = el('div', 'card lt-sumcard');
        sc.appendChild(el('h3', 'lt-sumtitle', 'Summary'));
        var t = el('table', 'lt-sum'), hd = el('tr');
        ['My rule', 'Sonar rule', 'Status', 'Confidence'].forEach(function (x) { hd.appendChild(el('th', '', x)); });
        t.appendChild(hd);
        buildRows(state).forEach(function (r) {
          var tr = el('tr');
          [r.mine, r.sonar || '—', r.status, r.confidence].forEach(function (x, k) { tr.appendChild(el('td', k === 1 ? 'lt-key' : '', x)); });
          t.appendChild(tr);
        });
        sc.appendChild(t); listBox.appendChild(sc);
      }
    }
    render();
  }
  api.mount = mount;

  // Excel export from anywhere (My linter or the Export panel): the server keeps no linter state
  // across restarts, so the rows saved in this browser are sent right before the download.
  // Resolves with the number of rows exported.
  function exportXlsx() {
    var rows = buildRows(restore(root.localStorage));
    return root.fetch('/api/linter/rows', { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(rows) })
      .then(function (r) {
        if (!r.ok) return r.json().then(function (j) { throw new Error(j && j.erreur || r.statusText); });
        var a = root.document.createElement('a'); a.href = '/api/export/xlsx'; a.download = 'linter-rules.xlsx';
        root.document.body.appendChild(a); a.click(); a.remove();
        return rows.length;
      });
  }
  api.exportXlsx = exportXlsx;
  if (root.document) root.AccordLinter = api;

  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  if (root.document) {
    var start = function () { var h = root.document.getElementById('linter-body') || root.document.getElementById('linter'); if (h) mount(h); };
    if (root.document.readyState === 'loading') root.document.addEventListener('DOMContentLoaded', start); else start();
  }
})(typeof window !== 'undefined' ? window : globalThis);

/* Self-test: `node linter.js --selftest` (no browser needed). */
if (typeof require !== 'undefined' && typeof module !== 'undefined' && require.main === module && process.argv.includes('--selftest')) {
  var assert = require('assert'), L = module.exports;
  var mem = function () { var m = {}; return { getItem: function (k) { return k in m ? m[k] : null; }, setItem: function (k, v) { m[k] = String(v); } }; };
  var H = [{ key: 'cpp:S907', title_fr: 'goto', name: 'Goto', score: 1, confidence: 'forte', matched_terms: ['goto'], deprecated: false },
           { key: 'cpp:S1', title_fr: 'x', name: 'X', score: .2, confidence: 'faible', matched_terms: [], deprecated: false }];
  var s = L.reduce(L.empty(), { type: 'split', raw: 'a\nb\nc', rules: ['no goto', 'zzz', { text: 'third' }] });
  assert.strictEqual(s.cards.length, 3);
  s = L.reduce(s, { type: 'hits', i: 0, hits: H });
  s = L.reduce(s, { type: 'hits', i: 1, hits: [] });
  var r = L.buildRows(s);
  assert.deepStrictEqual(r[0], { mine: 'no goto', sonar: 'cpp:S907', status: 'proposed', confidence: 'high', note: '' });
  assert.strictEqual(r[1].status, 'no equivalent'); assert.strictEqual(r[1].sonar, null);
  s = L.reduce(s, { type: 'validate', i: 0 });
  assert.strictEqual(L.buildRows(s)[0].status, 'validated');
  s = L.reduce(s, { type: 'choose', i: 2, hit: H[1] });
  assert.strictEqual(L.buildRows(s)[2].sonar, 'cpp:S1');
  s = L.reduce(s, { type: 'none', i: 0 });
  assert.strictEqual(L.buildRows(s)[0].sonar, null);
  // export_enabled_with_unmatched: rows are built even when nothing matched
  var u = L.reduce(L.empty(), { type: 'split', rules: ['q'] });
  assert.strictEqual(L.buildRows(u).length, 1); assert.ok(L.warnings(u).length > 0);
  // session_survives_reload
  var st = mem(); L.save(s, st);
  assert.deepStrictEqual(L.restore(st), L.parse(L.serialise(s)));
  assert.deepStrictEqual(L.buildRows(L.restore(st)), L.buildRows(s));
  assert.deepStrictEqual(L.restore(mem()), L.empty());
  assert.throws(function () { L.parse('{"x":1}'); });
  assert.deepStrictEqual(L.restore({ getItem: function () { return 'garbage'; } }), L.empty());
  // rule picker: catalogue join, facets, key order, chosen hit
  var CAT = [{ key: 'cpp:S907', type: 'CODE_SMELL', severity: 'MAJOR', in_profile: true, deprecated: false, summary: 'goto' },
             { key: 'cpp:S10', type: 'BUG', severity: 'BLOCKER', in_profile: false, deprecated: false },
             { key: 'cpp:S2', type: 'BUG', severity: 'MINOR', in_profile: true, deprecated: true }];
  var J = L.joinHits([H[0], { key: 'cpp:Zunknown', confidence: 'faible' }], CAT);
  assert.strictEqual(J[0].summary, 'goto'); assert.strictEqual(J[0].confidence, 'forte'); assert.strictEqual(J[0].in_profile, true);
  assert.strictEqual(J[1].key, 'cpp:Zunknown');
  assert.deepStrictEqual(L.sortByKey(CAT).map(function (r) { return r.key; }), ['cpp:S2', 'cpp:S10', 'cpp:S907']);
  var keys = function (f) { return L.filterRules(CAT, f).map(function (r) { return r.key; }); };
  assert.deepStrictEqual(keys({}), ['cpp:S907', 'cpp:S10', 'cpp:S2']);
  assert.deepStrictEqual(keys({ types: ['BUG'] }), ['cpp:S10', 'cpp:S2']);
  assert.deepStrictEqual(keys({ types: ['BUG'], hideDeprecated: true }), ['cpp:S10']);
  assert.deepStrictEqual(keys({ inProfile: true }), ['cpp:S907', 'cpp:S2']);
  assert.deepStrictEqual(keys({ sevs: ['BLOCKER', 'MAJOR'] }), ['cpp:S907', 'cpp:S10']);
  var th = L.toHit(CAT[1]);
  assert.strictEqual(th.confidence, ''); assert.deepStrictEqual(th.matched_terms, []);
  var m = L.reduce(L.reduce(L.empty(), { type: 'split', rules: ['x'] }), { type: 'choose', i: 0, hit: th });
  assert.deepStrictEqual(L.buildRows(m)[0], { mine: 'x', sonar: 'cpp:S10', status: 'validated', confidence: '', note: '' });
  var E = L.examples({ examples: [{ kind: 'noncompliant', code: 'int x;\n\n' }, { kind: 'compliant', code: 'int y = 0;' }, { kind: 'x', code: '' }] });
  assert.deepStrictEqual(E, [{ label: 'Noncompliant', tone: 'bad', code: 'int x;' }, { label: 'Compliant', tone: 'ok', code: 'int y = 0;' }]);
  assert.deepStrictEqual(L.examples({}), []);
  console.log('linter selftest ok');
}
