# Changelog

## Unreleased

- Data panel: every known link between rules (Sonar / clang-tidy, Sonar / Sonar, clang-tidy /
  clang-tidy) as a circular diagram, around one rule, or as a table. Filters by kind of link and by
  current config.
- My linter: import a CSV of in-house rules, whatever its columns. Delimiter and encoding are
  detected. Columns can be reordered, renamed, left out of the search or of the Excel export.
- The Excel export of an imported CSV holds the kept columns, in the shown order, then the Sonar columns.
- Export CSV: the imported file with the choices appended (`Accord: …` columns).
- "Find matches" asks before replacing a list that already has decisions.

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
