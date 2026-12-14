# Architecture

Accord is a Cargo workspace with two crates and a static web UI.

```
            ┌──────────────── accord (binary) ─────────────────┐
browser ──► │ main.rs  serves the embedded UI on 127.0.0.1     │
            │ api.rs   JSON API, in-memory workspace + decisions│
            └───────────────┬──────────────────────────────────┘
                            │
            ┌───────────────▼──────────── accord-core (library) ┐
            │ config    read Sonar XML / .clang-tidy YAML         │
            │ derive    derive the missing side, resolve, export  │
            │ analysis  duplicates, overlaps, conflicts, params   │
            │ search    BM25F rule search (EN/FR)                 │
            │ xlsx      Excel export of My linter                 │
            │ kb        knowledge bundle (compiled in)            │
            └─────────────────────────────────────────────────────┘
```

## accord-core

| Module | Role |
|---|---|
| `kb` | Loads the knowledge bundle `knowledge/bundle/accord-knowledge.json`, embedded with `include_str!`. Holds the Sonar rule catalogue (`sonar_rules_ui`, with code examples), the clang-tidy check catalogue, the reviewed Sonar ↔ clang-tidy mapping, executed validation cases and the built-in profiles. |
| `config` | Reads Sonar quality profile backups (XML; DOCTYPE and oversized files are refused) and `.clang-tidy` files (YAML read the way LLVM reads it), including the `Checks` glob semantics. |
| `derive` | Builds the side that was not loaded (a `.clang-tidy` from Sonar rules, or a Sonar profile from clang-tidy checks, through confirmed exact/partial mapping rows), applies the user's decisions and writes the exports. Sonar leads clang-tidy by default; between two Sonar rules nothing is dropped without a decision. |
| `analysis` | Port of rulemap's `analyze`: `pairs` (duplicates, overlaps, gated pairs), `conflicts` (proven conflicts from executed cases), `params` (Sonar parameters ↔ clang-tidy options), `effective` (the effective value of each option). The output must match the Python goldens exactly (see [testing](testing.md)). |
| `search` | Rule search for My linter: normalisation, accent folding, identifier splitting, stemming, FR/EN synonyms, BM25F scoring over title, keywords and summary. Returns a confidence band per hit (`forte` / `moyenne` / `faible` internally; shown as high / medium / low). `query_rows` searches with every cell of a table row: identifiers and dates are ignored, a column weighs as much as its values vary, and a rule keeps the better of its whole-row and best single-column scores. |
| `links` | Every link between two rules found in the bundle: reviewed mapping, executed cases, linked parameters, aliases, former names, plus the rules of one tool that overlap the same rule of the other (deduced). |
| `xlsx` | Excel workbook of the My linter mapping: one row per in-house rule with its Sonar rule, title, type, severity, status, confidence, whether it is active in the loaded profile, clang-tidy equivalent and notes, plus a summary sheet. |

## accord (server)

`main.rs` binds `127.0.0.1` (port 27182 unless `--port` is given, a free port when it is taken), serves the UI files
compiled into the binary with `Cache-Control: no-store`, and opens the browser unless
`--no-browser` is passed. A middleware refuses any request whose `Host` or `Origin` is not
local.

### HTTP API

All bodies are JSON unless stated. Errors are `{"erreur": "<message>"}` with a 4xx status.

| Method | Path | Purpose |
|---|---|---|
| GET | `/api/state` | Current Sonar and clang-tidy sides: origin (`default`, `loaded`, `derived`), name, rule count. |
| POST | `/api/sonar` | Body: Sonar profile XML (text). An empty body removes the loaded profile. |
| POST | `/api/tidy` | Body: `.clang-tidy` YAML (text). An empty body removes it. |
| GET | `/api/analysis` | Full analysis of the current pair. |
| GET | `/api/resolution` | Conflicts with their default and chosen resolution, rules kept and checks dropped. |
| POST | `/api/decision` | `{"pair": "a\|b", "choice": "sonar\|tidy\|option\|both"}`. |
| POST | `/api/linter/split` | Body: pasted text. Returns the list of individual rules. |
| GET | `/api/linter/search?q=…&limit=…` | Ranked Sonar rules for a query (limit 1–100, default 8). |
| GET | `/api/sonar/rules` | The whole Sonar catalogue for the rule picker, with `examples` and `in_profile`. |
| POST | `/api/linter/match` | `{"rows": [["cell", …], …], "limit": 5}`: ranked Sonar rules for each row of an imported table. |
| GET | `/api/sonar/profile` | Rules of the current Sonar profile with their severity and parameters. |
| POST | `/api/linter/profile` | `{"mode": "complete\|only", "rules": ["cpp:S107"], "levels": {"cpp:S107": "MINOR"}}`: the Sonar profile and `.clang-tidy` made from My linter, with or without the current profile. Stores nothing. |
| PUT | `/api/linter/rows` | The My linter rows to put in the next Excel export: a list of rows, or `{"columns": […], "rows": […]}` where each row has its `cells`. |
| GET | `/api/links` | Every known link between rules (`nodes`, `links`, `coverage`); `active` follows the current config. |
| GET | `/api/export/clang-tidy` | Resolved `.clang-tidy`. |
| GET | `/api/export/sonar` | Resolved Sonar profile backup (XML). |
| GET | `/api/export/xlsx` | Excel workbook of the My linter rows. |

State lives in memory only: restarting the server resets it. The My linter lists are saved in the
browser (IndexedDB, per address and port).

## UI

Plain HTML, CSS and ES2020 in `crates/accord/ui`, no framework, no build step, no CDN.

- `analyse.js`: Configurations, Analysis, Decisions and Export panels. The `render*`
  functions are pure (data in, HTML out) so they can be tested under Node.
- `data.js`: Data panel. Pure layout and SVG / HTML renderers, then the page glue.
- `saves.js`: the saves of My linter in IndexedDB (an index of saves, and their content).
- `csv.js`: CSV reading and the layout of the imported columns. Pure, tested under Node.
- `linter.js`: My linter. A pure reducer holds the state; the DOM layer renders cards and
  the rule picker (filters by type, severity, "in my config", deprecated; detail pane with
  description, code examples, references, parameters and tags).

## Data flow

1. The user loads zero, one or two files. Missing sides are completed by `derive`.
2. `analysis` compares both sides against the knowledge base.
3. Decisions are applied by `derive` to produce the resolution and the exports.
4. My linter does not change the analysis: it uses `search`, the Sonar catalogue and the loaded profile.
   "Complete my config" builds a profile from both; it becomes the config only with "Use as my config".
