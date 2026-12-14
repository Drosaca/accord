// CSV import, column layout and exports of My linter (pure functions, no browser).
const assert = require('assert');
const C = require('../csv.js');
const L = require('../linter.js');
const bytes = (s, enc) => new Uint8Array(Buffer.from(s, enc || 'utf8'));
const eq = assert.deepStrictEqual;

// reading: delimiter, quotes, line breaks in cells, code page, BOM
eq(C.read(bytes('id;texte\n1;a, b\n2;c, d\n')), { delim: ';', records: [['id', 'texte'], ['1', 'a, b'], ['2', 'c, d']] });
eq(C.read(bytes('id,text\r\n1,"a; ""x""\r\nb"\r\n\r\n2,c')).records, [['id', 'text'], ['1', 'a; "x"\r\nb'], ['2', 'c']]);
eq(C.read(bytes('a\tb\n1\t2\n')).delim, '\t');
eq(C.read(bytes('﻿Règle;b\n1;2\n')).records[0], ['Règle', 'b']);
eq(C.read(bytes('R\xe8gle;b\n\xe9t\xe9;2\n', 'latin1')).records, [['Règle', 'b'], ['été', '2']]);
eq(C.read(new Uint8Array([0xff, 0xfe, ...Buffer.from('é;b\n1;2', 'utf16le')])).records, [['é', 'b'], ['1', '2']]);
eq(C.read(bytes('sep=|\nx|y\n1|2\n')), { delim: '|', records: [['x', 'y'], ['1', '2']] });
// a single column of sentences is not cut at its commas
eq(C.read(bytes('Rule\nno goto, please\nno new, no delete, ever\n')), { delim: null, records: [['Rule'], ['no goto, please'], ['no new, no delete, ever']] });
// short rows are completed; a quote inside a cell is an ordinary character
eq(C.read(bytes('a;b;c\n1;2\n3;say "hi";4\n')).records, [['a', 'b', 'c'], ['1', '2', ''], ['3', 'say "hi"', '4']]);
assert.throws(() => C.read(bytes('a;b\n1;"open\n2;3\n')), /line 2/);
assert.throws(() => C.read(bytes('\n \n')), /empty/);
assert.throws(() => C.read(bytes('PK\x03\x04', 'latin1')), /save it as CSV/);

// writing is the inverse of reading
const nasty = [['a;b', 'say "x"'], ['l1\nl2', ' pad '], ['é', '']];
eq(C.parse(C.stringify(nasty, ';'), ';'), nasty);

// columns: rename, move, untick, header on and off
const file = 'Id;Exigence;Domaine\nR1;Ne pas utiliser goto;Style\nR2;Les classes en PascalCase;Nommage\n';
let t = C.table('normes.csv', C.read(bytes(file)));
assert(t.cols.every(c => c.search && c.keep), 'every column is ticked by default');
assert.strictEqual(C.mainCol(t), 1);
t = C.setCol(t, 1, { label: 'Règle' });
t = C.moveCol(t, 1, 0);
t = C.setCol(t, 1, { keep: false });
eq(C.kept(t), { columns: ['Règle', 'Domaine'], cells: [['Ne pas utiliser goto', 'Style'], ['Les classes en PascalCase', 'Nommage']] });
eq(C.moveCol(t, 0, 9), t);
const off = C.setHeader(t, false);
eq(off.cols.map(c => c.label), ['Règle', 'Column 1', 'Column 3']);
eq(C.setHeader(off, true).cols.map(c => c.label), ['Règle', 'Id', 'Domaine']);
eq(C.searchRows(C.setCol(t, 1, { search: false })), [['Ne pas utiliser goto', 'Style'], ['Les classes en PascalCase', 'Nommage']]);

// session: proposals, decisions, exports
const hit = (key, name) => ({ key, name, title_fr: null, confidence: 'forte', matched_terms: [], deprecated: false });
let s = L.reduce(L.empty(), { type: 'table', table: C.table('normes.csv', C.read(bytes(file))) });
eq(s.cards.map(c => c.mine), ['Ne pas utiliser goto', 'Les classes en PascalCase']);
s = L.reduce(s, { type: 'matches', hits: [[hit('cpp:S907', 'No goto')], [hit('cpp:S101', 'Class names')]] });
s = L.reduce(s, { type: 'validate', i: 0 });
s = L.reduce(s, { type: 'none', i: 1 });
assert.strictEqual(L.decided(s), 2);
// searching again keeps what was decided, even when the chosen rule is no longer found
const again = L.reduce(s, { type: 'matches', hits: [[hit('cpp:S1', 'x')], [hit('cpp:S2', 'y')]] });
eq(L.buildRows(again).map(r => [r.sonar, r.status]), [['cpp:S907', 'validated'], [null, 'no equivalent']]);
// the first line becoming a rule does not shift the decisions
const shifted = L.reduce(s, { type: 'header', on: false });
eq(L.buildRows(shifted).map(r => r.sonar), [null, 'cpp:S907', null]);
eq(L.buildRows(L.reduce(shifted, { type: 'header', on: true })), L.buildRows(s));

// Excel: chosen columns, shown names, shown order
s = L.reduce(s, { type: 'cols', table: t });
const p = L.buildPayload(s);
eq(p.columns, ['Règle', 'Domaine']);
eq([p.rows[0].cells, p.rows[0].sonar, p.rows[0].status], [['Ne pas utiliser goto', 'Style'], 'cpp:S907', 'validated']);

// CSV: the file as imported (names, order and every column), then the choices
const out = L.buildCsv(s);
eq(C.read(bytes(out)).records, [
  ['Id', 'Exigence', 'Domaine', ...C.ADDED],
  ['R1', 'Ne pas utiliser goto', 'Style', 'cpp:S907', 'No goto', 'validated', 'high'],
  ['R2', 'Les classes en PascalCase', 'Nommage', '', '', 'no equivalent', '']]);
// importing it again starts from zero: old answers are not searched with, and are replaced on export
const t2 = C.table('b.csv', C.read(bytes(out)));
eq(t2.cols.filter(c => c.search).map(c => c.label), ['Id', 'Exigence', 'Domaine']);
const s2 = L.reduce(L.empty(), { type: 'table', table: t2 });
assert.strictEqual(L.decided(s2), 0);
eq(C.read(bytes(L.buildCsv(s2))).records[0], ['Id', 'Exigence', 'Domaine', ...C.ADDED]);

// saved session: the table comes back; a damaged one is refused
eq(L.parse(L.serialise(s)).table, s.table);
eq(L.buildPayload(L.parse(L.serialise(s))), p);
const broken = JSON.parse(L.serialise(s)); broken.table.cols.pop();
assert.throws(() => L.parse(JSON.stringify(broken)), /invalid session/);
// pasting rules afterwards leaves the table
assert.strictEqual(L.reduce(s, { type: 'split', raw: 'x', rules: ['x'] }).table, undefined);
console.log('csv ok');
