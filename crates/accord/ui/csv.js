/* Accord CSV import: reading and column layout. Pure functions, no DOM. */
(function (root) {
  'use strict';
  // Columns of the CSV files exported by earlier versions, recognised when such a file is imported.
  var PREFIX = 'Accord: ';
  var ADDED = ['Sonar rule', 'Sonar title', 'Status', 'Confidence'].map(function (n) { return PREFIX + n; });

  // Excel saves CSV in UTF-8, UTF-16 or the Windows code page depending on the menu entry.
  function decode(bytes) {
    var b = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
    if (b[0] === 0x50 && b[1] === 0x4b && b[2] === 3) throw new Error('This is an Excel workbook: save it as CSV first.');
    if (b[0] === 0xff && b[1] === 0xfe) return new TextDecoder('utf-16le').decode(b);
    if (b[0] === 0xfe && b[1] === 0xff) return new TextDecoder('utf-16be').decode(b);
    try { return new TextDecoder('utf-8', { fatal: true }).decode(b); }
    catch (e) { return new TextDecoder('windows-1252').decode(b); }
  }

  // RFC 4180 plus what spreadsheets really write. `delim` null: one column, only quotes and lines count.
  // `max` stops after that many records (used to guess the delimiter).
  function parse(text, delim, max) {
    var out = [], rec = [], cell = '', quoted = false, start = true, line = 1, opened = 0;
    function endCell() { rec.push(cell); cell = ''; start = true; }
    function endRec() { endCell(); if (rec.some(function (c) { return c.trim() !== ''; })) out.push(rec); rec = []; }
    for (var i = 0; i < text.length; i++) {
      var c = text[i];
      if (c === '\n') line++;
      if (quoted) {
        if (c !== '"') cell += c;
        else if (text[i + 1] === '"') { cell += '"'; i++; }
        else quoted = false;
      } else if (c === '"' && start) { quoted = true; start = false; opened = line; }
      else if (c === delim) endCell();
      else if (c === '\n' || c === '\r') {
        if (c === '\r' && text[i + 1] === '\n') { i++; line++; }
        endRec();
        if (max && out.length >= max) return out;
      } else { cell += c; start = false; }
    }
    if (quoted) throw new Error('CSV: the quote opened on line ' + opened + ' is never closed.');
    if (cell !== '' || rec.length) endRec();
    return out;
  }

  // The delimiter that cuts the first records into the same number of cells; null for a single column.
  function detect(text) {
    var best = null, bestScore = 0, broken = null;
    [';', ',', '\t', '|'].forEach(function (d) {
      var recs;
      try { recs = parse(text, d, 50); } catch (e) { broken = e; return; }
      var from = recs.findIndex(function (r) { return r.length > 1; }); // a title may stand above the table
      if (from < 0) return;
      recs = recs.slice(from);
      var n = recs[0].length;
      var same = recs.filter(function (r) { return r.length === n; }).length / recs.length;
      // Under a lone first line, sentences and code look like cells too: "no goto, please", "f(a,b)", "int x;".
      if (from && (same < 0.8 || d === ',' && n < 3 || recs[0].some(function (c) { return !c || /^\s/.test(c); }))) return;
      var score = same * 100 + Math.min(n, 50) / 100; // consistency first, then the number of columns
      if (same >= 0.5 && score > bestScore) { best = d; bestScore = score; }
    });
    if (!best && broken) throw broken;
    return best;
  }

  // Title lines above the column names: a text alone on its line, then a line with several cells.
  function titles(records, width) {
    var n = 0;
    function filled(r) { return r.filter(function (c) { return c.trim() !== ''; }).length; }
    // "Title;;" as spreadsheets write it. With two columns, "Name;" may as well be a header with one name missing.
    function alone(r) { return r.length === 1 || width > 2 && r[0].trim() !== '' && filled(r) === 1; }
    while (n < records.length && alone(records[n])) n++;
    return width > 1 && n < records.length && filled(records[n]) > 1 ? n : 0;
  }

  // File content -> { delim, records, skipped? (title lines) }, every record with the same number of cells.
  function read(bytes) {
    var text = decode(bytes).replace(/^﻿/, '');
    var sep = /^sep=(.)\r?\n/i.exec(text); // hint line understood by Excel
    if (sep) text = text.slice(sep[0].length);
    var delim = sep ? sep[1] : detect(text);
    var records = parse(text, delim);
    if (!records.length) throw new Error('The CSV file is empty.');
    var width = records.reduce(function (n, r) { return Math.max(n, r.length); }, 0);
    var above = records.splice(0, titles(records, width));
    records.forEach(function (r) { while (r.length < width) r.push(''); });
    var out = { delim: delim, records: records };
    if (above.length) out.skipped = above.map(function (r) { return r[0].trim(); });
    return out;
  }

  // ---- Table: the file as read, plus how its columns are shown ----
  // { name, delim, header, records, cols: [{ src, label, search, keep }], skipped? }, cols in display order.
  function label(records, header, src) { return (header && records[0][src].trim()) || 'Column ' + (src + 1); }
  function isAdded(t, src) { return t.header && ADDED.indexOf(t.records[0][src].trim()) >= 0; }

  function table(name, file) {
    var t = { name: name, delim: file.delim, header: file.records.length > 1, records: file.records, cols: [] };
    if (file.skipped) t.skipped = file.skipped;
    t.cols = file.records[0].map(function (_, src) {
      // the answers of an earlier export must not steer the new search
      return { src: src, label: label(t.records, t.header, src), search: !isAdded(t, src), keep: true };
    });
    return t;
  }
  function rows(t) { return t.header ? t.records.slice(1) : t.records; }

  function setCol(t, at, change) {
    return Object.assign({}, t, { cols: t.cols.map(function (c, i) { return i === at ? Object.assign({}, c, change) : c; }) });
  }
  function moveCol(t, from, to) {
    if (from === to || !t.cols[from] || !t.cols[to]) return t;
    var cols = t.cols.slice();
    cols.splice(to, 0, cols.splice(from, 1)[0]);
    return Object.assign({}, t, { cols: cols });
  }
  // Names typed by the user survive; names taken from the file follow the header.
  function setHeader(t, on) {
    return Object.assign({}, t, { header: on, cols: t.cols.map(function (c) {
      return c.label === label(t.records, t.header, c.src) ? Object.assign({}, c, { label: label(t.records, on, c.src) }) : c;
    }) });
  }

  // Cells to search with, one list per row.
  function searchRows(t) {
    var used = t.cols.filter(function (c) { return c.search; });
    return rows(t).map(function (r) { return used.map(function (c) { return r[c.src]; }); });
  }
  // What goes to Excel: kept columns, with their shown names, in their shown order.
  function kept(t) {
    var used = t.cols.filter(function (c) { return c.keep; });
    return { columns: used.map(function (c) { return c.label; }),
      cells: rows(t).map(function (r) { return used.map(function (c) { return r[c.src]; }); }) };
  }

  // The column that states the rule: the first one made of varied sentences, else the longest one.
  function mainCol(t) {
    var data = rows(t), best = 0, bestLen = -1, main = -1;
    t.records[0].forEach(function (_, src) {
      if (isAdded(t, src)) return;
      var v = data.map(function (r) { return r[src].trim(); }).filter(Boolean);
      if (!v.length) return;
      var words = v.reduce(function (n, x) { return n + x.split(/\s+/).length; }, 0) / v.length;
      var len = v.reduce(function (n, x) { return n + x.length; }, 0) / v.length;
      if (main < 0 && words >= 3 && new Set(v).size / v.length > 0.7) main = src;
      if (len > bestLen) { best = src; bestLen = len; }
    });
    return main >= 0 ? main : best;
  }

  // Table read back from a save; null when it is unusable.
  function restore(o) {
    if (!o || !Array.isArray(o.records) || !o.records.length || !Array.isArray(o.cols)) return null;
    var width = Array.isArray(o.records[0]) ? o.records[0].length : 0;
    if (!width || !o.records.every(function (r) { return Array.isArray(r) && r.length === width; })) return null;
    var seen = {};
    var cols = o.cols.filter(function (c) { var ok = c && c.src >= 0 && c.src < width && c.src % 1 === 0 && !seen[c.src]; if (ok) seen[c.src] = 1; return ok; });
    if (cols.length !== width) return null;
    var t = { name: String(o.name || ''), delim: typeof o.delim === 'string' && o.delim ? o.delim[0] : null, header: !!o.header,
      records: o.records.map(function (r) { return r.map(String); }),
      cols: cols.map(function (c) { return { src: c.src, label: String(c.label || ''), search: !!c.search, keep: !!c.keep }; }) };
    if (Array.isArray(o.skipped)) t.skipped = o.skipped.map(String);
    return t;
  }

  var api = { ADDED: ADDED, decode: decode, parse: parse, detect: detect, read: read, table: table, rows: rows,
    setCol: setCol, moveCol: moveCol, setHeader: setHeader, searchRows: searchRows, kept: kept, mainCol: mainCol, restore: restore };
  if (root.document) root.AccordCsv = api;
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
})(typeof window !== 'undefined' ? window : globalThis);
