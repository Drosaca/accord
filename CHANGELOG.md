# Changelog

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
