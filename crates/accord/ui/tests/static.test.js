// Static checks of the UI files: no network assets, required ids and classes, English only.
const assert = require('assert');
const fs = require('fs');
const path = require('path');
const D = path.join(__dirname, '..');
const read = f => fs.readFileSync(path.join(D, f), 'utf8');

// the UI loads without network: no remote src/href, no remote url(), no @import
for (const f of ['index.html', 'app.css', 'linter.css', 'data.css']) {
  const t = read(f);
  assert(!/(?:src|href)\s*=\s*["']https?:/.test(t), f + ': remote asset');
  assert(!/url\(\s*["']?(https?:)?\/\//.test(t), f + ': remote url()');
  assert(!/@import/.test(t), f + ': @import');
}

// ids the scripts and tests rely on
const h = read('index.html');
for (const i of ['configurations', 'analyse', 'decisions', 'linter', 'export', 'drop-sonar', 'drop-tidy',
  'count-analyse', 'count-decisions', 'toast', 'analyse-filter', 'analyse-tabs', 'clear-sonar', 'clear-tidy',
  'state-sonar', 'state-tidy', 'badge-sonar', 'badge-tidy', 'data', 'data-body', 'data-legend', 'data-scopes', 'data-modes', 'data-config', 'data-search', 'data-rules',
  'data-back', 'data-summary', 'data-hint', 'data-note', 'data-toolbar']) assert(h.includes(`id="${i}"`), 'missing id ' + i);
assert(!/compatible/i.test(h), 'forbidden word');
for (const a of ['app.css', 'linter.css', 'data.css', 'analyse.js', 'csv.js', 'saves.js', 'linter.js', 'data.js']) assert(h.includes(a), 'asset not linked: ' + a);

// chip classes used by the renderers
const c = read('app.css');
for (const k of ['chip-ok', 'chip-warn', 'chip-bad', 'chip-info', 'card', 'badge-default'])
  assert(new RegExp('\\.' + k + '\\b').test(c), 'missing class ' + k);

// the UI is in English; analysis data keys (EXEC) are the only French literals allowed
const french = /['"][^'"\n]*\b(Chargement|Termes|Aucun|Aucune|Erreur|règles?|Importer|Exporter|Choisir|Valider|Retirer|Effacer|par défaut)\b/;
for (const f of ['index.html', 'analyse.js', 'csv.js', 'saves.js', 'linter.js', 'data.js']) {
  read(f).split('\n').forEach((line, n) => {
    if (line.trim().startsWith('//') || line.includes('const EXEC')) return;
    assert(!french.test(line), `${f}:${n + 1}: ${line.trim()}`);
  });
}
console.log('static ok');
