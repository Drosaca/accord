/* Accord linter builder: plain ES2020. Pure functions first, DOM mount last. */
(function (root) {
  'use strict';
  var KEY = 'accord.linter'; // where versions before the saves kept their only list
  var Saves = root.AccordSaves || null;
  var Csv = root.AccordCsv || (typeof require !== 'undefined' ? require('./csv.js') : null);
  var LABEL = { valid: 'validated', prop: 'proposed', none: 'no equivalent' };
  // the search returns French confidence keys (forte/moyenne/faible); they stay the internal values
  var CONF = { forte: 'high', moyenne: 'medium', faible: 'low' };
  function confLabel(c) { return CONF[c] || c || ''; }

  function empty() { return { raw: '', cards: [] }; }

  function card(text) {
    return { mine: text, hits: [], pick: null, state: 'prop', query: '' };
  }

  function tableCards(t) {
    var main = Csv.mainCol(t);
    return Csv.rows(t).map(function (r) { return card(r[main].trim() || r.filter(function (x) { return x.trim(); })[0]); });
  }

  // A level of '' goes back to the one of the config.
  function withLevel(levels, key, level) {
    var l = Object.assign({}, levels);
    if (level) l[key] = level; else delete l[key];
    return l;
  }

  // The choices of another list applied line by line, whatever the lines say. Undecided lines change nothing.
  function merged(cards, from) {
    return cards.map(function (c, i) {
      var f = from[i], h = f && f.state === 'valid' ? picked(f) : null;
      if (h) {
        var known = c.hits.some(function (x) { return x.key === h.key; });
        return Object.assign({}, c, { hits: known ? c.hits : [h].concat(c.hits), pick: h.key, state: 'valid', refused: false, note: f.note, query: f.query });
      }
      return f && f.refused ? Object.assign({}, c, { pick: null, state: 'none', refused: true, note: f.note, query: f.query }) : c;
    });
  }

  // State: { raw, cards, table?, levels? }. `table` is the imported CSV; cards[i] is then its i-th data row.
  // `levels`: severity chosen per Sonar rule.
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
      case 'matches': // proposals for every row of the table; what the user decided stays
        cards = cards.map(function (x, k) {
          var hits = a.hits[k] || [];
          if (x.state === 'valid') {
            var kept = picked(x);
            return Object.assign({}, x, { hits: kept && !hits.some(function (h) { return h.key === kept.key; }) ? [kept].concat(hits) : hits });
          }
          if (x.refused) return Object.assign({}, x, { hits: hits });
          return Object.assign({}, x, { hits: hits, pick: hits.length ? hits[0].key : null, state: hits.length ? 'prop' : 'none' });
        });
        return Object.assign({}, s, { cards: cards });
      case 'table': return { raw: s.raw, cards: tableCards(a.table), table: a.table };
      case 'cols': return Object.assign({}, s, { table: a.table });
      case 'header': { // the first line of the file becomes, or stops being, a rule
        if (!s.table || s.table.header === a.on || s.table.records.length < 2) return s;
        var t = Csv.setHeader(s.table, a.on);
        return Object.assign({}, s, { cards: a.on ? cards.slice(1) : tableCards(t).slice(0, 1).concat(cards), table: t });
      }
      case 'level': return Object.assign({}, s, { levels: withLevel(s.levels, a.key, a.level) });
      case 'merge': return Object.assign({}, s, { cards: merged(cards, a.from.cards), levels: Object.assign({}, s.levels, a.from.levels) });
      case 'validate':
        if (c.pick) c.state = 'valid'; else c.state = 'none';
        break;
      case 'choose': {
        var h = a.hit;
        if (!c.hits.some(function (x) { return x.key === h.key; })) c.hits = [h].concat(c.hits);
        c.pick = h.key; c.state = 'valid'; c.refused = false;
        break;
      }
      case 'none': c.pick = null; c.state = 'none'; c.refused = true; break;
      case 'note': c.note = a.note; break;
      case 'query': c.query = a.q; break;
      case 'reset': return empty();
      case 'load': return a.state;
      default: return s;
    }
    cards[a.i] = c;
    return Object.assign({}, s, { cards: cards });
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

  // Body of PUT /api/linter/rows: the rows, with the kept columns when they come from a CSV.
  function buildPayload(s) {
    var rows = buildRows(s).map(function (r) { return Object.assign(r, { level: r.sonar && (s.levels || {})[r.sonar] || '' }); });
    if (!s.table) return rows;
    var k = Csv.kept(s.table);
    return { columns: k.columns, rows: rows.map(function (r, i) { return Object.assign(r, { cells: k.cells[i] }); }) };
  }

  // Lines the user decided on.
  function decided(s) { return s.cards.filter(function (c) { return c.state === 'valid' || c.refused; }).length; }

  // Conflicts inside the list: per line, [{ key, lines, reason }] for each Sonar rule of other lines that
  // conflicts with its own. clashes: [{ a, b, reason }], the known conflicts between two Sonar rules.
  function conflicts(s, clashes) {
    var key = s.cards.map(function (c) { var h = c.state !== 'none' && picked(c); return h ? h.key : null; });
    return key.map(function (k) {
      if (!k) return [];
      return (clashes || []).map(function (x) {
        var other = x.a === k ? x.b : x.b === k ? x.a : null, lines = [];
        if (other) key.forEach(function (o, i) { if (o === other) lines.push(i); });
        return { key: other, lines: lines, reason: x.reason };
      }).filter(function (x) { return x.lines.length; });
    });
  }

  function warnings(s, clashes) {
    var rows = buildRows(s), w = [];
    var n = rows.filter(function (r) { return r.sonar === null; }).length;
    var p = rows.filter(function (r) { return r.status === LABEL.prop; }).length;
    var dep = s.cards.filter(function (c) { var h = picked(c); return h && h.deprecated; }).length;
    var low = rows.filter(function (r) { return r.sonar && r.confidence === CONF.faible; }).length;
    var bad = {};
    conflicts(s, clashes).forEach(function (l, i) { l.forEach(function (x) { bad[[picked(s.cards[i]).key, x.key].sort().join()] = 1; }); });
    bad = Object.keys(bad).length;
    if (bad) w.push(bad + ' conflict(s) between Sonar rules');
    if (n) w.push(n + ' rule(s) with no equivalent');
    if (p) w.push(p + ' proposal(s) not validated');
    if (low) w.push(low + ' low-confidence match(es)');
    if (dep) w.push(dep + ' deprecated Sonar rule(s)');
    return w;
  }

  // ---- Saves: what is kept, and how it is read back ----
  function snapshot(s) {
    var o = { version: 2, raw: s.raw, cards: s.cards };
    if (s.table) o.table = s.table;
    if (s.levels) o.levels = s.levels;
    return o;
  }
  function revive(o) {
    if (!o || !Array.isArray(o.cards)) throw new Error('This save cannot be read.');
    var t = Csv.restore(o.table);
    if (o.table && (!t || Csv.rows(t).length !== o.cards.length)) throw new Error('This save cannot be read.');
    var s = { raw: String(o.raw || ''), cards: o.cards.map(function (c) {
      var k = { mine: String(c.mine || ''), hits: Array.isArray(c.hits) ? c.hits : [], pick: c.pick || null,
        state: ['valid', 'prop', 'none'].indexOf(c.state) >= 0 ? c.state : 'prop', query: c.query || '', note: c.note || '' };
      if (c.refused) k.refused = true;
      return k;
    }) };
    if (t) s.table = t;
    Object.keys(o.levels || {}).forEach(function (k) { if (SEVS[o.levels[k]]) s.levels = withLevel(s.levels, k, o.levels[k]); });
    return s;
  }

  // ---- My linter against the config (pure) ----
  var STATUS = {
    added: { label: 'Added', tone: 'ok', hint: 'In My linter, not in my config' },
    present: { label: 'Already present', tone: 'info', hint: 'In My linter and in my config' },
    missing: { label: 'Missing', tone: 'warn', hint: 'In my config, not in My linter' }
  };
  // profile: { rules: [{ key, severity, params }] }. One entry per Sonar rule, from My linter's point of view:
  // { key, status, rule, mine: [my rules], severity (kept when no level is chosen), params }
  function compare(s, catalogue, profile) {
    var cat = {}, conf = {}, mine = {};
    (catalogue || []).forEach(function (r) { cat[r.key] = r; });
    profile.rules.forEach(function (r) { conf[r.key] = r; });
    s.cards.forEach(function (c) {
      var h = c.state === 'valid' && picked(c);
      if (h) (mine[h.key] = mine[h.key] || { hit: h, texts: [] }).texts.push(c.mine);
    });
    function entry(key, status) {
      var r = cat[key] || Object.assign({ key: key }, mine[key] && mine[key].hit);
      return { key: key, status: status, rule: r, mine: mine[key] ? mine[key].texts : [],
        severity: conf[key] ? conf[key].severity : r.severity || 'MAJOR', params: conf[key] ? conf[key].params : {} };
    }
    var own = sortByKey(Object.keys(mine).map(function (k) { return { key: k }; })).map(function (x) { return x.key; });
    var rest = sortByKey(profile.rules).map(function (r) { return r.key; }).filter(function (k) { return !mine[k]; });
    return own.filter(function (k) { return !conf[k]; }).map(function (k) { return entry(k, 'added'); })
      .concat(own.filter(function (k) { return conf[k]; }).map(function (k) { return entry(k, 'present'); }))
      .concat(rest.map(function (k) { return entry(k, 'missing'); }));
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

  var api = { reduce: reduce, buildRows: buildRows, warnings: warnings, snapshot: snapshot, revive: revive, empty: empty, compare: compare,
    joinHits: joinHits, filterRules: filterRules, sortByKey: sortByKey, toHit: toHit, examples: examples,
    buildPayload: buildPayload, decided: decided, conflicts: conflicts };

  // ---- DOM (browser only) ----
  var live = null; // current state of the mounted panel
  var ready = Promise.resolve(); // settled once the last save is back
  function mount(host) {
    var doc = root.document, state = empty();
    var clashes = [], marks = []; // known conflicts between Sonar rules, and those of each line
    live = function () { return state; };
    function el(tag, cls, text) { var e = doc.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; }
    function btn(cls, text, fn) { var b = el('button', 'btn ' + cls, text); b.type = 'button'; if (fn) b.onclick = fn; return b; }
    function notify(msg, kind) {
      if (typeof root.accordToast === 'function') root.accordToast(msg, kind); else if (kind === 'bad' && root.alert) root.alert(msg);
    }
    function fail(e) { notify(e && e.message ? e.message : String(e), 'bad'); }

    // ---- Saves: the list on screen is written by itself after every change ----
    var store = null, save = null, pending = null, broken = false;
    function unsaved(e) {
      if (!broken) notify('This list is not saved: ' + (e && e.message || e), 'bad');
      broken = true; showSaved();
    }
    function remember(id) {
      try { if (id) root.localStorage.setItem(Saves.CURRENT, id); else root.localStorage.removeItem(Saves.CURRENT); } catch (e) { /* the list of saves still has it */ }
    }
    function flush() {
      if (!pending) return Promise.resolve();
      clearTimeout(pending); pending = null;
      if (!store) return Promise.resolve();
      save = Object.assign({}, save, { updated: Date.now(), rules: state.cards.length, decided: decided(state) });
      return store.put(save, snapshot(state)).then(function () { broken = false; showSaved(); }, unsaved);
    }
    function persist() {
      if (!save) {
        if (!state.cards.length) return;
        save = Saves.create(state.table ? state.table.name : 'Pasted rules', Date.now());
        remember(save.id);
      }
      clearTimeout(pending); pending = setTimeout(flush, 300);
    }
    // Leave the current save as it is and show another list.
    function leave(next, meta) {
      flush(); stopMatch(); wrap = null;
      state = next; save = meta || null; remember(save && save.id);
      if (!save) persist();
      ta.value = state.raw; render(); showSaved();
      resume();
    }
    function showSaved() {
      savedAs.textContent = broken ? 'Not saved' : save ? 'Saved in this browser: ' + save.name + ', ' + new Date(save.updated).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' }) : '';
      savedAs.className = 'lt-saved' + (broken ? ' is-bad' : '');
    }
    function dispatch(a) {
      state = reduce(state, a); persist();
      if (!state.table || a.i == null || !rowEls[a.i]) { render(); return; }
      var was = marks; marks = conflicts(state, clashes);
      renderRow(a.i);
      // the choice may start or end a conflict on other lines
      marks.forEach(function (m, i) { if (i !== a.i && JSON.stringify(m) !== JSON.stringify(was[i])) renderRow(i); });
    }
    function download(name, type, text) {
      var a = doc.createElement('a'), url = URL.createObjectURL(new root.Blob([text], { type: type }));
      a.href = url; a.download = name; a.click();
      setTimeout(function () { URL.revokeObjectURL(url); }, 10000);
    }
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

    // Proposal of a rule: title, key, chips, matched terms.
    function proposal(c, i) {
      var h = picked(c), p = el('div', 'lt-prop');
      if (h && c.state !== 'none') {
        p.appendChild(el('div', 'lt-title', title(h)));
        p.appendChild(el('div', 'lt-key', h.key));
        var chips = el('div', 'lt-chips');
        chips.appendChild(chip(h.confidence));
        chips.appendChild(el('span', 'chip ' + (c.state === 'valid' ? 'chip-ok' : 'chip-info'), c.state === 'valid' ? LABEL.valid : LABEL.prop));
        if (h.deprecated) chips.appendChild(el('span', 'chip chip-warn', 'deprecated'));
        (marks[i] || []).forEach(function (m) {
          var b = el('span', 'chip chip-bad', 'conflicts with ' + m.key); b.title = m.reason; chips.appendChild(b);
        });
        p.appendChild(chips);
        (marks[i] || []).forEach(function (m) {
          p.appendChild(el('div', 'lt-terms', m.key + ' is the rule of: ' + m.lines.slice(0, 3).map(function (l) { return '“' + state.cards[l].mine + '” (rule ' + (l + 1) + ')'; }).join(', ') +
            (m.lines.length > 3 ? '… ' + (m.lines.length - 3) + ' more' : '')));
        });
        if (h.matched_terms && h.matched_terms.length) p.appendChild(el('div', 'lt-terms', 'Matched terms: ' + h.matched_terms.join(', ')));
      } else if (matching && c.state !== 'none') {
        p.appendChild(el('div', 'lt-none', 'Searching…'));
      } else {
        p.appendChild(el('div', 'lt-none', c.state === 'none' ? 'No equivalent kept.' : 'No proposal.'));
        if (c.state === 'none') { var cs = el('div', 'lt-chips'); cs.appendChild(el('span', 'chip chip-bad', LABEL.none)); p.appendChild(cs); }
      }
      return p;
    }
    function actions(c, i) {
      var act = el('div', 'lt-actions');
      var ok = btn('btn-tinted lt-sm', 'Validate', function () { dispatch({ type: 'validate', i: i }); }); ok.disabled = !picked(c);
      act.appendChild(ok);
      act.appendChild(btn('lt-sm', 'Choose another', function () { openPicker(state.cards[i], i); }));
      act.appendChild(btn('lt-sm', 'No equivalent', function () { dispatch({ type: 'none', i: i }); }));
      return act;
    }

    function renderCard(c, i) {
      var d = el('div', 'card lt-card' + (c.state === 'valid' ? ' lt-done' : ''));
      var cols = el('div', 'lt-cols'), left = el('div', 'lt-col'), right = el('div', 'lt-col');
      left.appendChild(el('div', 'lt-label', 'My rule'));
      left.appendChild(el('div', 'lt-mine', c.mine));
      right.appendChild(el('div', 'lt-label', 'Proposal'));
      right.appendChild(proposal(c, i));
      cols.appendChild(left); cols.appendChild(right); d.appendChild(cols);
      d.appendChild(actions(c, i));
      d.addEventListener('keydown', function (e) {
        if (e.key === 'Enter' && e.target.tagName !== 'INPUT' && e.target.tagName !== 'BUTTON' && picked(c)) { dispatch({ type: 'validate', i: i }); }
      });
      d.tabIndex = 0;
      return d;
    }

    // ---- Imported CSV: one table row per rule, the user's columns then the proposal ----
    var rowEls = [], wrap = null, matching = false, matchSeq = 0, matchTimer = null, dragFrom = -1;

    function tableRow(i) {
      var c = state.cards[i], cells = Csv.rows(state.table)[i];
      var tr = el('tr', c.state === 'valid' ? 'lt-done' : '');
      state.table.cols.forEach(function (col) { tr.appendChild(el('td', 'lt-cell' + (col.keep ? '' : ' lt-off'), cells[col.src])); });
      var td = el('td', 'lt-pcell'); td.appendChild(proposal(c, i)); td.appendChild(actions(c, i));
      tr.appendChild(td);
      return tr;
    }
    // One decision repaints one row: scroll position and focus survive.
    function renderRow(i) {
      var old = rowEls[i], at = Array.prototype.indexOf.call(old.querySelectorAll('button'), doc.activeElement);
      var tr = tableRow(i);
      old.parentNode.replaceChild(tr, old); rowEls[i] = tr;
      if (at >= 0) tr.querySelectorAll('button')[at].focus();
      renderWarnings();
    }
    function setTable(t) { dispatch({ type: 'cols', table: t }); }
    function rematch(wait) {
      clearTimeout(matchTimer);
      var my = ++matchSeq;
      var none = !state.table.cols.some(function (c) { return c.search; });
      if (none) { matching = false; render(); notify('Tick “Search” on at least one column.', 'bad'); return; }
      matching = true;
      matchTimer = setTimeout(function () {
        jfetch('/api/linter/match', { method: 'POST', headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ rows: Csv.searchRows(state.table), limit: 5 }) })
          .then(function (hits) { if (my !== matchSeq) return; matching = false; dispatch({ type: 'matches', hits: hits }); })
          .catch(function (e) { if (my !== matchSeq) return; matching = false; render(); fail(e); });
      }, wait || 0);
    }
    // Drop results still on their way to a list that no longer exists.
    function stopMatch() { clearTimeout(matchTimer); matchSeq++; matching = false; }

    function columnHead(col, at) {
      var th = el('th', 'lt-th' + (col.keep ? '' : ' lt-off')); th.scope = 'col';
      function move(to) {
        if (to < 0 || to >= state.table.cols.length || to === at) return;
        setTable(Csv.moveCol(state.table, at, to));
        listBox.querySelectorAll('.lt-grip')[to].focus();
      }
      var top = el('div', 'lt-thtop');
      var grip = el('button', 'lt-grip', '⠿'); grip.type = 'button'; grip.draggable = true;
      grip.title = 'Drag to move, or use the left and right arrow keys';
      grip.setAttribute('aria-label', 'Move column ' + col.label);
      grip.addEventListener('dragstart', function (e) { dragFrom = at; e.dataTransfer.effectAllowed = 'move'; e.dataTransfer.setData('text/plain', col.label); });
      grip.addEventListener('dragend', function () { dragFrom = -1; th.classList.remove('lt-over'); });
      grip.addEventListener('keydown', function (e) {
        if (e.key === 'ArrowLeft') { move(at - 1); e.preventDefault(); } else if (e.key === 'ArrowRight') { move(at + 1); e.preventDefault(); }
      });
      th.addEventListener('dragover', function (e) { if (dragFrom < 0) return; e.preventDefault(); th.classList.add('lt-over'); });
      th.addEventListener('dragleave', function (e) { if (!th.contains(e.relatedTarget)) th.classList.remove('lt-over'); });
      th.addEventListener('drop', function (e) {
        if (dragFrom < 0) return;
        e.preventDefault(); var from = dragFrom; dragFrom = -1;
        setTable(Csv.moveCol(state.table, from, at));
      });
      var name = el('input', 'lt-name'); name.type = 'text'; name.value = col.label; name.size = Math.max(6, Math.min(28, col.label.length + 1));
      name.setAttribute('aria-label', 'Name of column ' + (at + 1)); name.title = 'Click to rename';
      name.addEventListener('change', function () {
        var v = name.value.trim();
        if (!v) { name.value = col.label; return; }
        // no repaint: the click that ended the edit may be on another control of the table
        col = Object.assign({}, col, { label: v }); name.value = v;
        state = reduce(state, { type: 'cols', table: Csv.setCol(state.table, at, { label: v }) }); persist();
      });
      name.addEventListener('keydown', function (e) { if (e.key === 'Enter') name.blur(); });
      top.appendChild(grip); top.appendChild(name); th.appendChild(top);
      function check(text, field, tip, then) {
        var l = el('label', 'lt-check'), b = el('input'); b.type = 'checkbox'; b.checked = col[field]; l.title = tip;
        b.setAttribute('aria-label', text + ': ' + col.label);
        b.onchange = function () {
          var ch = {}; ch[field] = b.checked;
          setTable(Csv.setCol(state.table, at, ch));
          listBox.querySelectorAll('.lt-th')[at].querySelectorAll('input[type=checkbox]')[field === 'search' ? 0 : 1].focus();
          if (then) then();
        };
        l.appendChild(b); l.appendChild(doc.createTextNode(text));
        return l;
      }
      var checks = el('div', 'lt-checks');
      checks.appendChild(check('Search', 'search', 'Use this column to find the Sonar rule', function () { rematch(400); }));
      checks.appendChild(check('Export', 'keep', 'Keep this column in the Excel export'));
      th.appendChild(checks);
      return th;
    }

    function renderTable() {
      var t = state.table;
      var info = el('div', 'lt-tinfo');
      info.appendChild(el('strong', '', t.name));
      info.appendChild(el('span', '', state.cards.length + ' rule(s), ' + t.cols.length + ' column(s)'));
      if (t.skipped) info.appendChild(el('span', '', 'Title left out: ' + t.skipped.join(' / ')));
      var hl = el('label', 'lt-check'), hb = el('input'); hb.type = 'checkbox'; hb.checked = t.header; hb.disabled = t.records.length < 2;
      hb.onchange = function () { stopMatch(); dispatch({ type: 'header', on: hb.checked }); rematch(); };
      hl.appendChild(hb); hl.appendChild(doc.createTextNode('First line holds the column names'));
      info.appendChild(hl);
      wrap = el('div', 'card lt-table');
      var tb = el('table'), thead = el('thead'), hr = el('tr'), body = el('tbody');
      t.cols.forEach(function (col, at) { hr.appendChild(columnHead(col, at)); });
      var ph = el('th', 'lt-pcell', 'Sonar rule'); ph.scope = 'col'; hr.appendChild(ph);
      thead.appendChild(hr);
      rowEls = state.cards.map(function (_, i) { var tr = tableRow(i); body.appendChild(tr); return tr; });
      tb.appendChild(thead); tb.appendChild(body); wrap.appendChild(tb);
      listBox.appendChild(info); listBox.appendChild(wrap);
    }

    function importCsv(file) {
      if (/\.json$/i.test(file.name)) { // a session exported by an earlier version
        return file.text().then(function (x) { leave(revive(JSON.parse(x))); });
      }
      return file.arrayBuffer().then(function (b) {
        var t = Csv.table(file.name, Csv.read(b));
        leave(reduce(empty(), { type: 'table', table: t })); // a new file is a new save
      });
    }

    // Rule picker: modal over the whole Sonar catalogue, list + facets on the left, details on the right.
    var catalogue = [];
    function loadCatalogue() { return jfetch('/api/sonar/rules').then(function (r) { catalogue = r; return r; }); }

    // Everything known about a Sonar rule. o: { chips: [], search: bool, sections: [], params: {} }
    function ruleDetail(box, r, o) {
      box.appendChild(el('h3', 'lt-pk-dtitle', title(r)));
      box.appendChild(el('div', 'lt-key', r.key));
      var chips = el('div', 'lt-chips');
      if (r.type) chips.appendChild(el('span', 'chip chip-info', TYPES[r.type] || r.type));
      if (r.severity) chips.appendChild(el('span', 'chip ' + (/BLOCKER|CRITICAL/.test(r.severity) ? 'chip-bad' : 'chip-warn'), (o.severityName || '') + (SEVS[r.severity] || r.severity)));
      o.chips.forEach(function (x) { chips.appendChild(x); });
      if (r.deprecated) chips.appendChild(el('span', 'chip chip-warn', 'deprecated'));
      if (o.search && r.confidence) chips.appendChild(chip(r.confidence));
      box.appendChild(chips);
      if (o.search && r.matched_terms && r.matched_terms.length) box.appendChild(el('div', 'lt-terms', 'Matched terms: ' + r.matched_terms.join(', ')));
      (o.sections || []).forEach(function (x) { box.appendChild(x); });
      if (r.summary) { box.appendChild(el('div', 'lt-label', 'Description')); box.appendChild(el('p', 'lt-pk-summary', r.summary)); }
      var exs = examples(r);
      if (exs.length) {
        box.appendChild(el('div', 'lt-label', 'Examples'));
        exs.forEach(function (x) {
          var fig = el('figure', 'lt-pk-ex is-' + x.tone);
          fig.appendChild(el('figcaption', 'lt-pk-excap', x.label));
          var pre = el('pre', 'lt-pk-code'); pre.appendChild(el('code', '', x.code));
          fig.appendChild(pre);
          box.appendChild(fig);
        });
      }
      var refs = Object.keys(REFS).filter(function (k) { return r.refs && r.refs[k] && r.refs[k].length; });
      if (refs.length) {
        box.appendChild(el('div', 'lt-label', 'References'));
        var dl = el('dl', 'lt-pk-dl');
        refs.forEach(function (k) { dl.appendChild(el('dt', '', REFS[k])); dl.appendChild(el('dd', '', r.refs[k].join(', '))); });
        box.appendChild(dl);
      }
      if (r.params && r.params.length) {
        box.appendChild(el('div', 'lt-label', 'Parameters'));
        var pl = el('dl', 'lt-pk-dl');
        r.params.forEach(function (p) { pl.appendChild(el('dt', '', p.key || '?'));
          var dflt = p['default'] != null ? String(p['default']) : '—', set = (o.params || {})[p.key];
          pl.appendChild(el('dd', '', set != null && set !== dflt ? set + ' (default ' + dflt + ')' : dflt)); });
        box.appendChild(pl);
      }
      if (r.tags && r.tags.length) {
        box.appendChild(el('div', 'lt-label', 'Tags'));
        var tg = el('div', 'lt-chips');
        r.tags.forEach(function (t) { tg.appendChild(el('span', 'lt-pk-tag', t)); });
        box.appendChild(tg);
      }
    }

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
        ruleDetail(right, r, { chips: [r.in_profile ? el('span', 'chip chip-ok', 'Active in my config') : el('span', 'badge-default', 'Not in my config')], search: fromSearch });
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
          if (state.table && q === (c.query || c.mine)) { // proposals used every column, this query only one
            var known = {}; c.hits.forEach(function (h) { known[h.key] = 1; });
            hits = c.hits.concat(hits.filter(function (h) { return !known[h.key]; }));
          }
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
      stopMatch();
      var my = matchSeq;
      go.disabled = true;
      jfetch('/api/linter/split', { method: 'POST', headers: { 'Content-Type': 'text/plain' }, body: ta.value })
        .then(function (rules) {
          if (rules && rules.rules) rules = rules.rules;
          if (my !== matchSeq) return; // a CSV was imported meanwhile
          var next = reduce(empty(), { type: 'split', raw: ta.value, rules: rules });
          if (state.table || decided(state)) { leave(next); my = matchSeq; } // keep that work in its own save
          else { state = next; persist(); render(); }
          state.cards.forEach(function (c, i) {
            search(i, c.mine, function (hits) { if (my === matchSeq) dispatch({ type: 'hits', i: i, hits: hits }); });
          });
        }).catch(fail).then(function () { go.disabled = false; });
    });
    var cf = el('input'); cf.type = 'file'; cf.accept = '.csv,.tsv,.txt,.json,text/csv'; cf.hidden = true; cf.title = 'Import a CSV file';
    cf.onchange = function () { var f = cf.files[0]; cf.value = ''; if (f) importCsv(f).catch(fail); };
    var pbar = el('div', 'lt-pbar');
    [btn('', 'Import CSV…', function () { cf.click(); }), cf, go].forEach(function (x) { pbar.appendChild(x); });
    paste.appendChild(ta); paste.appendChild(pbar);

    var bar = el('div', 'lt-bar');
    var xl = btn('', 'Export Excel', function () { exportXlsx().catch(fail); }); // always enabled
    var cmp = btn('btn-primary', 'Complete my config…', function () { openCompare(); });
    cmp.title = 'Compare My linter with the current config, then export the result';
    var rs = btn('lt-end', 'New list', function () { leave(empty()); ta.focus(); });
    rs.title = 'Start an empty list; the current one stays in the saves';
    var savedAs = el('span', 'lt-saved'); savedAs.setAttribute('role', 'status');
    var merge = btn('', 'Merge a save…', function () { openSaves(true); });
    merge.title = 'Reapply the choices of a save to this list, line by line';
    [cmp, xl, btn('', 'Saves…', function () { openSaves(false); }), merge, savedAs, rs].forEach(function (b) { bar.appendChild(b); });
    top.appendChild(paste); top.appendChild(bar);
    host.textContent = '';
    [top, warnBox, listBox].forEach(function (x) { host.appendChild(x); });

    function renderWarnings() {
      warnBox.textContent = '';
      if (!matching) warnings(state, clashes).forEach(function (t) { warnBox.appendChild(el('span', 'chip chip-warn', t)); });
    }
    function render() {
      marks = conflicts(state, clashes);
      if (doc.activeElement !== ta) ta.value = state.raw;
      cmp.disabled = merge.disabled = !state.cards.length;
      renderWarnings();
      rowEls = [];
      var left = wrap ? wrap.scrollLeft : 0, down = wrap ? wrap.scrollTop : 0; // read before the list is emptied
      listBox.textContent = ''; wrap = null;
      if (state.table) { renderTable(); wrap.scrollLeft = left; wrap.scrollTop = down; return; }
      if (!state.cards.length) { offerSaves(); return; }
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
    // the page was closed, or the save left, before the proposals arrived
    function resume() {
      if (!state.cards.length || !state.cards.every(function (c) { return !c.hits.length && c.state === 'prop'; })) return;
      if (state.table) { matching = true; render(); rematch(); return; }
      var my = matchSeq;
      state.cards.forEach(function (c, i) { search(i, c.mine, function (hits) { if (my === matchSeq) dispatch({ type: 'hits', i: i, hits: hits }); }); });
    }

    // ---- List of saves ----
    function when(t) { return new Date(t).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' }); }
    function loadSave(m) {
      return store.load(m.id).then(function (d) { leave(revive(d), m); notify('Loaded: ' + m.name); });
    }
    function mergeSave(m) {
      return store.load(m.id).then(function (d) {
        var from = revive(d), n = 0, lost = 0, over = 0;
        from.cards.forEach(function (c, i) {
          if (!(c.state === 'valid' || c.refused)) return;
          var mine = state.cards[i];
          if (!mine) { lost++; return; }
          n++; if (mine.state === 'valid' || mine.refused) over++;
        });
        if (over && !root.confirm(over + ' line(s) already decided in this list will take the choice of “' + m.name + '”. Continue?')) return false;
        dispatch({ type: 'merge', from: from });
        notify(n + ' choice(s) reapplied line by line' + (lost ? ', ' + lost + ' left out: this list is shorter' : ''));
        return true;
      });
    }
    // box is filled with one row per save; after(): what to do once one was used
    function saveRows(box, list, merging, after) {
      box.textContent = '';
      var shown = list.filter(function (m) { return !(merging && save && m.id === save.id); });
      if (!shown.length) box.appendChild(el('div', 'lt-none', merging ? 'No other save to merge.' : 'No saves yet.'));
      shown.forEach(function (m) {
        var here = save && m.id === save.id;
        var li = el('div', 'lt-sv' + (here ? ' is-here' : '')), text = el('div', 'lt-sv-text');
        if (merging) text.appendChild(el('div', 'lt-sv-name', m.name));
        else {
          var name = el('input', 'lt-name lt-sv-name'); name.type = 'text'; name.value = m.name; name.title = 'Click to rename';
          name.setAttribute('aria-label', 'Name of the save ' + m.name);
          name.onchange = function () {
            var v = name.value.trim(); if (!v) { name.value = m.name; return; }
            if (save && m.id === save.id) save = Object.assign({}, save, { name: v });
            m = Object.assign({}, m, { name: v });
            store.put(m).then(showSaved).catch(fail);
          };
          text.appendChild(name);
        }
        text.appendChild(el('div', 'lt-sv-info', m.rules + ' rule(s), ' + m.decided + ' decided, ' + when(m.updated)));
        li.appendChild(text);
        if (here) li.appendChild(el('span', 'chip chip-ok', 'on screen'));
        else {
          li.appendChild(btn('btn-tinted lt-sm', merging ? 'Merge' : 'Load', function () {
            (merging ? mergeSave(m) : loadSave(m)).then(function (ok) { if (ok !== false) after(); }).catch(fail);
          }));
          if (!merging) li.appendChild(btn('btn-danger lt-sm', 'Delete', function () {
            if (!root.confirm('Delete the save “' + m.name + '” and its ' + m.decided + ' decision(s)? This cannot be undone.')) return;
            store.remove(m.id).then(function () { li.remove(); }).catch(fail);
          }));
        }
        box.appendChild(li);
      });
    }
    function openSaves(merging) {
      if (!store) { notify('This browser cannot keep saves.', 'bad'); return; }
      flush().then(function () { return store.list(); }).then(function (list) {
        var d = dialog('lt-saves', merging ? 'Merge a save' : 'Saves', merging
          ? 'Its choices are reapplied to this list in the same order: line 1 on line 1, line 2 on line 2, even if the text changed.'
          : 'Every list is saved by itself in this browser. Importing a CSV starts a new save.');
        var box = el('div', 'lt-sv-list'); d.node.appendChild(box);
        saveRows(box, list, merging, d.close);
        d.show();
      }).catch(fail);
    }
    // Nothing on screen: offer to take up an earlier list.
    function offerSaves() {
      if (!store) return;
      store.list().then(function (list) {
        if (state.cards.length || !list.length) return;
        var box = el('div', 'lt-sv-list'), c = el('div', 'card');
        c.appendChild(el('h3', '', 'Resume a save')); c.appendChild(box);
        listBox.textContent = ''; listBox.appendChild(c);
        saveRows(box, list, false, function () {});
      }).catch(fail);
    }

    // Modal frame shared by the saves and the comparison.
    function dialog(cls, name, lead) {
      var dlg = el('dialog', 'lt-picker ' + cls); dlg.setAttribute('aria-label', name);
      var head = el('div', 'lt-pk-head'), ht = el('div', 'lt-pk-htext');
      ht.appendChild(el('h2', 'lt-pk-title', name)); ht.appendChild(el('div', 'lt-pk-mine', lead));
      function close() { if (dlg.open) dlg.close(); dlg.remove(); }
      var x = btn('lt-pk-close', '✕', close); x.setAttribute('aria-label', 'Close');
      head.appendChild(ht); head.appendChild(x); dlg.appendChild(head);
      dlg.addEventListener('close', close);
      dlg.addEventListener('click', function (e) { if (e.target === dlg) close(); }); // backdrop
      return { node: dlg, close: close, show: function () { doc.body.appendChild(dlg); dlg.showModal(); } };
    }

    // ---- Comparison with the current config, then the resulting profile ----
    function openCompare() {
      if (!state.cards.length) { notify('My linter is empty: paste rules or import a CSV first.', 'bad'); return; }
      Promise.all([loadCatalogue(), jfetch('/api/sonar/profile')]).then(function (got) { showCompare(compare(state, got[0], got[1]), got[1]); }).catch(fail);
    }
    function showCompare(all, profile) {
      var only = null, mode = 'complete', sel = null, preview = null, seq = 0;
      var left = state.cards.filter(function (c) { return c.state === 'prop' && picked(c); }).length;
      var d = dialog('lt-compare', 'Complete my config', 'My linter compared with “' + profile.name + '” (' + profile.rules.length + ' rules).');
      var tiles = el('div', 'lt-cp-tiles'), body = el('div', 'lt-pk-body'), side = el('div', 'lt-pk-left'), right = el('div', 'lt-pk-detail');
      var lab = el('label', 'search lt-pk-search'), inp = el('input'); inp.type = 'search'; inp.placeholder = 'Filter rules';
      inp.setAttribute('aria-label', 'Filter rules'); inp.oninput = paint;
      lab.innerHTML = '<svg class="ico" aria-hidden="true"><use href="#i-search"/></svg>'; lab.appendChild(inp);
      var count = el('div', 'lt-pk-count'), list = el('div', 'lt-pk-list');
      [lab, count, list].forEach(function (x) { side.appendChild(x); });
      body.appendChild(side); body.appendChild(right);

      Object.keys(STATUS).forEach(function (k) {
        var s = STATUS[k], b = el('button', 'stat tone-' + s.tone); b.type = 'button'; b.setAttribute('aria-pressed', 'false');
        b.appendChild(el('span', 'stat-n', String(all.filter(function (e) { return e.status === k; }).length)));
        b.appendChild(el('span', 'stat-l', s.label)); b.appendChild(el('span', 'lt-cp-hint', s.hint));
        b.onclick = function () {
          only = only === k ? null : k;
          Array.prototype.forEach.call(tiles.children, function (x) { x.classList.toggle('selected', x === b && !!only); x.setAttribute('aria-pressed', String(x === b && !!only)); });
          paint();
        };
        tiles.appendChild(b);
      });

      function removed(e) { return preview && preview.dropped.filter(function (x) { return x.rule === e.key; })[0]; }
      function rivals(e) {
        return (preview ? preview.conflicts : []).filter(function (x) { return x.a === e.key || x.b === e.key; })
          .map(function (x) { return { key: x.a === e.key ? x.b : x.a, reason: x.reason, decided: x.decided }; });
      }
      function statusChip(e) { return el('span', 'chip chip-' + STATUS[e.status].tone, STATUS[e.status].label); }
      function levelSelect(e) {
        var s = el('select', 'lt-cp-level'); s.setAttribute('aria-label', 'Level of ' + e.key);
        var keep = el('option', '', SEVS[e.severity] + (e.status === 'added' ? ' (Sonar default)' : ' (my config)')); keep.value = ''; s.appendChild(keep);
        Object.keys(SEVS).forEach(function (k) { var o = el('option', '', SEVS[k]); o.value = k; s.appendChild(o); });
        s.value = (state.levels || {})[e.key] || '';
        s.classList.toggle('is-set', !!s.value);
        s.onchange = function () {
          state = reduce(state, { type: 'level', key: e.key, level: s.value }); persist();
          s.classList.toggle('is-set', !!s.value);
        };
        return s;
      }
      function paint() {
        var q = inp.value.trim().toLowerCase();
        var items = all.filter(function (e) {
          return (!only || e.status === only) && (!q || [e.key, title(e.rule), e.rule.summary || ''].concat(e.mine).join(' ').toLowerCase().indexOf(q) >= 0);
        });
        count.textContent = items.length + ' rule(s)' + (left ? ' · ' + left + ' proposal(s) of My linter not validated, left out' : '');
        var down = list.scrollTop;
        list.textContent = '';
        if (!items.length) list.appendChild(el('div', 'lt-pk-empty', 'No matching rule.'));
        items.forEach(function (e) {
          var out = removed(e) || mode === 'only' && e.status === 'missing';
          var line = el('div', 'lt-cp-row tone-' + STATUS[e.status].tone + (out ? ' is-out' : '') + (e === sel ? ' is-sel' : ''));
          var open = el('button', 'lt-cp-open'); open.type = 'button';
          open.appendChild(el('span', 'lt-pk-rtitle', title(e.rule)));
          var meta = el('span', 'lt-pk-rmeta');
          meta.appendChild(el('span', 'lt-pk-rkey', e.key)); meta.appendChild(statusChip(e));
          if (removed(e)) meta.appendChild(el('span', 'chip chip-bad', 'removed by a conflict'));
          rivals(e).forEach(function (x) { meta.appendChild(el('span', 'chip chip-bad', 'conflicts with ' + x.key)); });
          open.appendChild(meta);
          if (e.rule.summary) open.appendChild(el('span', 'lt-cp-sum', e.rule.summary));
          open.onclick = function () {
            Array.prototype.forEach.call(list.children, function (x) { x.classList.toggle('is-sel', x === line); });
            sel = e; detail();
          };
          line.appendChild(open); line.appendChild(levelSelect(e));
          list.appendChild(line);
        });
        list.scrollTop = down;
      }
      function detail() {
        right.textContent = '';
        if (!sel) { right.appendChild(el('div', 'lt-pk-none', 'Click a rule to see everything about it.')); return; }
        var extra = [], gone = removed(sel);
        if (gone) extra.push(el('div', 'lt-terms', 'Left out of the result: ' + gone.reason));
        rivals(sel).forEach(function (x) {
          extra.push(el('div', 'lt-terms', 'Conflicts with ' + x.key + ': ' + x.reason + (x.decided ? '. You chose to keep both.' : '. Both are in the result; to keep only one, click “Use as my config”, then choose in Decisions.')));
        });
        if (sel.mine.length) {
          extra.push(el('div', 'lt-label', sel.mine.length > 1 ? 'My rules' : 'My rule'));
          sel.mine.forEach(function (m) { extra.push(el('p', 'lt-pk-summary', m)); });
        }
        ruleDetail(right, sel.rule, { chips: [statusChip(sel)], sections: extra, params: sel.params, severityName: 'Sonar default: ' });
      }

      var foot = el('div', 'lt-cp-foot'), modes = el('div', 'segmented'), result = el('span', 'lt-cp-result');
      modes.setAttribute('role', 'group'); modes.setAttribute('aria-label', 'Content of the profile');
      [['complete', 'My config + My linter'], ['only', 'My linter alone']].forEach(function (m) {
        var b = el('button', '', m[1]); b.type = 'button'; b.setAttribute('aria-pressed', String(m[0] === mode));
        b.onclick = function () {
          mode = m[0];
          Array.prototype.forEach.call(modes.children, function (x) { x.setAttribute('aria-pressed', String(x === b)); });
          refreshResult();
        };
        modes.appendChild(b);
      });
      function build() {
        return jfetch('/api/linter/profile', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ mode: mode,
          rules: all.filter(function (e) { return e.status !== 'missing'; }).map(function (e) { return e.key; }), levels: state.levels || {} }) });
      }
      function refreshResult() {
        var my = ++seq;
        build().then(function (r) {
          if (my !== seq) return;
          preview = r;
          var tidy = r.dropped.filter(function (x) { return x.rule.indexOf(':') < 0; }).length;
          var gone = r.dropped.length - tidy, open = r.conflicts.filter(function (x) { return !x.decided; }).length;
          result.textContent = 'Result: ' + r.rules + ' Sonar rules' + (gone ? ', ' + gone + ' Sonar rule(s) removed by your decisions' : '') +
            (open ? ', ' + open + ' conflict(s) between Sonar rules left to decide' : '') + (tidy ? ', ' + tidy + ' clang-tidy check(s) removed by conflicts' : '') +
            (r.unknown.length ? ', left out because unknown: ' + r.unknown.join(', ') : '');
          paint(); detail();
        }).catch(fail);
      }
      var use = btn('', 'Use as my config', function () {
        build().then(function (r) { return root.accordUpload('sonar', r.sonar); }).then(d.close).catch(fail);
      });
      use.title = 'Load the result in Configurations: the analysis, the decisions and the exports then follow it';
      foot.appendChild(modes); foot.appendChild(result);
      [use,
        btn('', '.clang-tidy', function () { build().then(function (r) { download('.clang-tidy', 'text/plain', r.tidy); }).catch(fail); }),
        btn('btn-primary', 'Sonar profile', function () { build().then(function (r) { download('sonar-profile.xml', 'application/xml', r.sonar); }).catch(fail); })
      ].forEach(function (b) { foot.appendChild(b); });
      [tiles, body, foot].forEach(function (x) { d.node.appendChild(x); });
      paint(); detail(); d.show(); refreshResult();
    }
    api.openCompare = function () { ready.then(openCompare); };

    jfetch('/api/sonar/conflicts').then(function (l) { clashes = l; render(); }).catch(fail);
    root.addEventListener('pagehide', flush);
    doc.addEventListener('visibilitychange', function () { if (doc.visibilityState === 'hidden') flush(); });
    render();
    ta.disabled = true; // until the last list is back, so that it cannot cover something just typed
    ready = Saves.open().then(function (s) {
      store = s;
      var old = root.localStorage.getItem(KEY);
      if (old) { // the only list of an earlier version becomes a save
        var was = null; try { was = revive(JSON.parse(old)); } catch (e) { /* unreadable: nothing to keep */ }
        if (was && was.cards.length) { leave(was); return flush().then(function () { if (!broken) root.localStorage.removeItem(KEY); }); }
        root.localStorage.removeItem(KEY);
      }
      var id = root.localStorage.getItem(Saves.CURRENT);
      return store.list().then(function (list) {
        var m = list.filter(function (x) { return x.id === id; })[0];
        if (m) return store.load(id).then(function (d) { leave(revive(d), m); });
        render();
      });
    }).catch(unsaved).then(function () { ta.disabled = false; });
  }
  api.mount = mount;

  // Excel export from anywhere (My linter or the Export panel): the server keeps no linter state
  // across restarts, so the rows shown in this browser are sent right before the download.
  // Resolves with the number of rows exported.
  function exportXlsx() {
    return ready.then(sendXlsx);
  }
  function sendXlsx() {
    var body = buildPayload(live ? live() : empty()), n = (body.rows || body).length;
    return root.fetch('/api/linter/rows', { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) })
      .then(function (r) {
        if (!r.ok) return r.json().then(function (j) { throw new Error(j && j.erreur || r.statusText); });
        var a = root.document.createElement('a'); a.href = '/api/export/xlsx'; a.download = 'linter-rules.xlsx';
        root.document.body.appendChild(a); a.click(); a.remove();
        return n;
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
  // a save gives back the list and the chosen levels
  var copy = function (x) { return JSON.parse(JSON.stringify(x)); };
  s = L.reduce(s, { type: 'level', key: 'cpp:S1', level: 'INFO' });
  var back = L.revive(copy(L.snapshot(s)));
  assert.deepStrictEqual(L.buildPayload(back), L.buildPayload(s));
  assert.deepStrictEqual(back.levels, { 'cpp:S1': 'INFO' });
  assert.strictEqual(L.buildPayload(s)[2].level, 'INFO');
  assert.deepStrictEqual(L.reduce(s, { type: 'level', key: 'cpp:S1', level: '' }).levels, {});
  assert.throws(function () { L.revive({ x: 1 }); });
  // merge: same line, same choice, whatever the text; undecided lines and extra lines change nothing
  var fresh = L.reduce(L.empty(), { type: 'split', rules: ['other', 'two', 'three'] });
  fresh = L.reduce(fresh, { type: 'choose', i: 1, hit: H[0] });
  var mg = L.reduce(fresh, { type: 'merge', from: s });
  assert.deepStrictEqual(L.buildRows(mg).map(function (x) { return [x.mine, x.sonar, x.status]; }),
    [['other', null, 'no equivalent'], ['two', 'cpp:S907', 'validated'], ['three', 'cpp:S1', 'validated']]);
  assert.deepStrictEqual(mg.levels, { 'cpp:S1': 'INFO' });
  assert.strictEqual(L.reduce(L.reduce(L.empty(), { type: 'split', rules: ['a'] }), { type: 'merge', from: s }).cards.length, 1);
  // proposals arriving after a merge do not undo it
  assert.deepStrictEqual(L.buildRows(L.reduce(mg, { type: 'matches', hits: [[H[0]], [], [H[0]]] })).map(function (x) { return x.sonar; }), [null, 'cpp:S907', 'cpp:S1']);
  // comparison with the config, from My linter's point of view; proposals do not count
  var two = L.reduce(L.empty(), { type: 'split', rules: ['a', 'b', 'c', 'd'] });
  two = L.reduce(two, { type: 'choose', i: 0, hit: H[0] }); two = L.reduce(two, { type: 'choose', i: 1, hit: H[1] });
  two = L.reduce(two, { type: 'choose', i: 2, hit: H[1] }); two = L.reduce(two, { type: 'hits', i: 3, hits: [{ key: 'cpp:S3' }] });
  var cp = L.compare(two, [{ key: 'cpp:S907', severity: 'MINOR' }], { rules: [{ key: 'cpp:S10', severity: 'INFO', params: {} }, { key: 'cpp:S1', severity: 'BLOCKER', params: { max: '3' } }] });
  assert.deepStrictEqual(cp.map(function (e) { return [e.key, e.status, e.severity, e.mine]; }),
    [['cpp:S907', 'added', 'MINOR', ['a']], ['cpp:S1', 'present', 'BLOCKER', ['b', 'c']], ['cpp:S10', 'missing', 'INFO', []]]);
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
  // conflicts between Sonar rules: both lines say so, until one of them changes
  var CL = [{ a: 'cpp:S907', b: 'cpp:S1', reason: 'why' }];
  var cf = L.reduce(L.empty(), { type: 'split', rules: ['a', 'b', 'c'] });
  cf = L.reduce(cf, { type: 'choose', i: 0, hit: H[0] }); cf = L.reduce(cf, { type: 'choose', i: 2, hit: H[1] });
  assert.deepStrictEqual(L.conflicts(cf, CL), [[{ key: 'cpp:S1', lines: [2], reason: 'why' }], [], [{ key: 'cpp:S907', lines: [0], reason: 'why' }]]);
  assert.ok(L.warnings(cf, CL).indexOf('1 conflict(s) between Sonar rules') >= 0);
  cf = L.reduce(cf, { type: 'none', i: 2 });
  assert.deepStrictEqual(L.conflicts(cf, CL), [[], [], []]);
  console.log('linter selftest ok');
}
