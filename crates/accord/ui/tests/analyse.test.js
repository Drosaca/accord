const assert = require('assert');
const fs = require('fs');
const A = require('../analyse.js');
const g = JSON.parse(fs.readFileSync(__dirname + '/../../../../tests/golden/boup__grpc_grpc.json', 'utf8'));
// default_badge_when_no_config
const d = A.renderConfig({ sonar: { origin: 'default', name: 'Sonar way core', rules: 176 }, tidy: { origin: 'derived' } });
assert(d.includes('badge-default') && d.includes('>default<'), 'default badge');
const u = A.renderConfig({ sonar: { origin: 'loaded', name: 'boup', rules: 238 }, tidy: { origin: 'loaded' } });
assert(!A.renderConfig({ sonar: { origin: 'loaded', name: 'n', rules: '<img onerror=1>' }, tidy: {} }).includes('<img'), 'rules escaped');
assert(!u.includes('badge-default'), 'no badge when a file is loaded');
// only a .clang-tidy loaded: the Sonar side says it is derived from it, not "default"
const ds = A.renderConfig({ sonar: { origin: 'derived', derived_from: 'tidy', name: 'Dérivé du .clang-tidy', rules: 12 }, tidy: { origin: 'loaded' } });
assert(ds.includes('<span class="badge-default">derived from .clang-tidy</span>') && !ds.includes('>default<'), 'derived Sonar badge');
// decisions come from /api/resolution (pair, choice, decision, fix_options)
const res = { conflicts: [
  { pair: 'cpp:S1|x-y', a: 'cpp:S1', b: 'x-y', kind: 'proven', reason: 'raison', fix_options: { 'x-y.O': 'true' }, default_choice: 'option', decision: null, choice: 'option' },
  { pair: 'a-b|c-d', a: 'a-b', b: 'c-d', kind: 'proven', reason: 'r2', fix_options: {}, default_choice: 'sonar', decision: 'tidy', choice: 'tidy' }],
  sonar: ['cpp:S1'], tidy_dropped: ['a-b'], dropped: [{ rule: 'a-b', reason: 'r2' }], options: {} };
const dec = A.renderDecisions(res.conflicts);
assert(dec.includes('data-pair="cpp:S1|x-y"') && dec.includes('keep Sonar') && dec.includes('keep both'));
assert(dec.split('data-choice="option"').length === 2, 'option button only when known');
assert(dec.includes('aria-pressed="true"') && dec.includes('decided') && dec.includes('default: '));
// two rules of the same tool are named: "keep Sonar" would not say which one
const twins = A.renderDecisions([{ pair: 'cpp:S787|cpp:S1708', a: 'cpp:S787', b: 'cpp:S1708', kind: 'proven', reason: 'r', fix_options: {}, default_choice: 'both', decision: null, choice: 'both' }]);
assert(twins.includes('>keep cpp:S787<') && twins.includes('>keep cpp:S1708<') && twins.includes('default: keep both') && !twins.includes('keep Sonar') && !twins.includes('keep clang-tidy'));
assert(dec.includes('>keep a-b<') && dec.includes('>keep c-d<'));
const out = A.renderAnalysis(g) + dec + A.renderResolution(res) + A.renderExport();
assert(out.length > 500 && out.includes('cpp:S134') && out.includes('modernize-use-override'));
assert(out.includes('a-b: r2'));
assert(!/compatible/i.test(out), 'forbidden word');
assert(A.esc('<a>&"') === '&lt;a&gt;&amp;&quot;');
// the section frames (drop zones) must survive a refresh: only *-body / config-state are rewritten
const els = {};
global.document = { getElementById: id => els[id] || (els[id] = { id, innerHTML: '', textContent: '', addEventListener() {}, querySelectorAll: () => [] }) };
const written = [];
global.fetch = async url => ({ ok: true, json: async () =>
  url.includes('state') ? { sonar: { origin: 'default', name: 'x', rules: 1 }, tidy: { origin: 'derived' } } : url.includes('resolution') ? res : g, text: async () => '' });
A.refresh().then(() => {
  assert(els['analyse-body'].innerHTML.length > 100);
  assert(els['decisions-body'].innerHTML.includes('r2'));
  assert(els['export-body'].innerHTML.includes('/api/export/xlsx'));
  for (const id of ['configurations', 'analyse', 'decisions', 'export', 'linter']) assert(!els[id] || els[id].innerHTML === '', id + ' section must not be overwritten');
  const html = fs.readFileSync(__dirname + '/../index.html', 'utf8');
  for (const id of ['config-state', 'analyse-body', 'decisions-body', 'export-body', 'linter-body', 'btn-analyse']) assert(html.includes(`id="${id}"`), id);
  assert(!/compatible/i.test(html), 'forbidden word in index.html');
  console.log('ok');
});
