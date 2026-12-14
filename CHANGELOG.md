# Changelog

## Unreleased

- Data panel: every known link between rules (Sonar / clang-tidy, Sonar / Sonar, clang-tidy /
  clang-tidy) as a circular diagram, around one rule, or as a table. Filters by kind of link and by
  current config.
- My linter: import a CSV of in-house rules, whatever its columns. Delimiter and encoding are
  detected. Columns can be reordered, renamed, left out of the search or of the Excel export.
- The Excel export of an imported CSV holds the kept columns, in the shown order, then the Sonar columns.
- My linter saves itself in the browser, one save per list: load, rename, delete, or merge the choices of
  a save into the current list, line by line. This replaces Export / Import session and Export CSV; a
  session file exported earlier can still be opened with "Import CSV…".
- Complete my config: My linter compared with the current Sonar profile (added, already present, missing),
  a level per rule, then a Sonar profile and a `.clang-tidy` made from the result.
- Sonar profile export: the severity, impacts, type, template and language of the loaded profile are kept.
  Every rule used to be written as MAJOR. Rules without a severity in the config get Sonar's default.
- Two Sonar rules that conflict (S787 / S1708) both stay until you choose which one to keep. The first one
  used to win silently, in the exports and in Complete my config. The buttons now name the rules.
- My linter: "conflicts with …" on both lines whose Sonar rules conflict, and in the notes of the Excel export.
- CSV import: title lines above the column names are recognised and left out.
- Accord listens on port 27182 by default instead of a random one, so that the browser finds the saves again.

## 0.1.0 (2026-12-10)

First standalone release, extracted from the rulemap repository.

- Analysis of a Sonar C++ profile against a `.clang-tidy`: duplicates, overlaps,
  threshold-dependent pairs, parameter mismatches, unknown rules and checks, proven conflicts.
  Output identical to rulemap's `analyze` on 77 real pairs.
- Decisions per conflict and export of a resolved `.clang-tidy` and Sonar profile.
- Derivation of a missing side from the other one.
- My linter: map in-house rules onto Sonar rules with an EN/FR search, a full-catalogue rule
  picker and an Excel export.
- Rule picker shows the noncompliant / compliant code examples of each Sonar rule.
- Interface and exports in English.
- Local only: binds 127.0.0.1, refuses non-local Host/Origin, no network access.
