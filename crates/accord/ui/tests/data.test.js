// Data panel: pairs, filters, wheel geometry and renderers (pure functions, no browser).
const assert = require('assert');
const D = require('../data.js');
const eq = assert.deepStrictEqual;
const N = (key, group, active) => ({ key, title: 'title of ' + key, sonar: key.includes(':'), group, active: !!active });
const L = (a, b, kind, note) => ({ a, b, kind, note: note || '', verdict: kind === 'conflict' ? 'fix_conflict' : '' });
const data = {
  nodes: [N('cpp:S1', 'Bugs', 1), N('cpp:S2', 'Bugs'), N('cpp:S10', 'Code smells', 1), N('a-x', 'a', 1), N('b-y', 'b', 1), N('old-x', 'Former names')],
  links: [L('cpp:S1', 'a-x', 'partial', 'overlap <b>'), L('cpp:S1', 'a-x', 'conflict'), L('cpp:S2', 'a-x', 'refused'), L('cpp:S1', 'cpp:S10', 'conflict'),
    L('cpp:S10', 'cpp:S2', 'shared', 'a-x'), L('b-y', 'a-x', 'alias'), L('old-x', 'a-x', 'former')],
};
const sel = (scope, o) => D.select(data, Object.assign({ scope, hidden: new Set(), config: false, rule: null }, o));

// one pair per two rules, in the style of the strongest link
const all = D.pairs(sel('all').links);
assert.strictEqual(all.length, 6);
eq(all.find(p => p.b === 'a-x' && p.a === 'cpp:S1').links.map(l => l.kind), ['conflict', 'partial']);
assert.strictEqual(all[all.length - 1].links[0].kind, 'refused');

// scopes split the links, filters apply to both ends, counts ignore the hidden kinds
eq(['cross', 'sonar', 'tidy'].map(s => sel(s).links.length), [3, 2, 2]);
eq(sel('all', { config: true }).links.map(l => l.kind), ['partial', 'conflict', 'conflict', 'alias']);
const h = sel('cross', { hidden: new Set(['refused']) });
eq([h.links.length, h.counts.refused], [2, 1]);
eq(sel('sonar', { rule: 'a-x' }).links.length, 5);

// wheel: Sonar on the left half, clang-tidy on the right one; every rule placed once inside its group
const lay = D.layout(data.nodes, all);
for (const n of data.nodes) { const a = lay.at.get(n.key); assert(n.sonar ? a > 180 && a < 360 : a > 0 && a < 180, n.key + ' ' + a); }
for (const b of lay.bands) for (const n of b.list) assert(lay.at.get(n.key) > b.from && lay.at.get(n.key) < b.to);
assert.strictEqual(new Set(lay.at.values()).size, data.nodes.length);
const svg = D.wheel(data.nodes, all);
assert(!/NaN|undefined/.test(svg));
assert.strictEqual(svg.split('class="dl-link k-').length - 1, all.length);
assert(D.wheel(data.nodes, []).includes('No link'));

// around a rule: neighbours on the side of their tool, notes escaped
const a = D.around(data, 'a-x', D.pairs(sel('all', { rule: 'a-x' }).links));
assert(a.includes('overlap &lt;b&gt;') && !a.includes('<b>') && a.includes('Fixing one triggers the other') && !/NaN|undefined/.test(a));
assert(a.indexOf('data-k="cpp:S1"') < a.indexOf('dl-me') && a.indexOf('data-k="b-y"') > a.indexOf('dl-me'));
assert(D.around(data, 'nope', []).includes('Unknown rule'));

// table: search on keys and titles, paging
assert(D.table(data, all, 'S10').includes('cpp:S10') && !D.table(data, all, 'S10').includes('old-x'));
assert(D.table(data, all, '', 2).includes('data-more'));

// search box
eq([D.find(data.nodes, 's1').key, D.find(data.nodes, 'b-').key, D.find(data.nodes, 'TITLE OF cpp:S10').key, D.find(data.nodes, 'zzz')], ['cpp:S1', 'b-y', 'cpp:S10', null]);
assert(D.legend({ conflict: 2, alias: 1 }, new Set(['alias'])).includes('data-kind="alias" aria-pressed="false"'));
assert(D.coverage({ cross: { examined: 1, possible: 2000 }, sonar: { examined: 6, possible: 241165 }, tidy: { examined: 1, possible: 2 } }, 'sonar').startsWith('6 of 241,165'));
console.log('data ok');
