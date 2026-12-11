# Real fixtures

Third-party data, untrusted: read and analyse only, never execute.
With clang-tidy, only use `--list-checks` or `--dump-config` on these files.

## sonar/

SonarQube quality profile backups (XML, language cpp, CFamily 6.85.0), exported from a local
server: `boup.xml` is a user profile; `sonar-way-core`, `sonar-way-extended`,
`sonar-way-comprehensive` and `mission-critical` are built-in profiles.
`derived-sonar-way-core-plus-s107.xml`: backup of a temporary profile inheriting from
"Sonar way core" (176 rules) with `cpp:S107` also active; the backup lists the 177 active rules
(inherited ones included) and has no `<parent>` element.

## tidy/

`.clang-tidy` files of public repositories, downloaded at a fixed commit. Provenance
(repository, path, commit, date) is in `tidy/sources.tsv`, one line per file:
`file<TAB>repository<TAB>path<TAB>commit<TAB>date`.

## generated/

A pair produced by rulemap itself (`config` stage): `sonar-profile.xml` and `clang-tidy.yaml`.
Generated data: read only.
