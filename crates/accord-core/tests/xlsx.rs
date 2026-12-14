use accord_core::xlsx::linter_table;
use accord_core::{Kb, LinterRow, LinterTable, SonarProfile};
use std::io::Write;
use std::process::{Command, Stdio};

fn row(mine: &str, sonar: Option<&str>, status: &str) -> LinterRow {
    LinterRow {
        mine: mine.into(),
        sonar: sonar.map(|s| s.into()),
        status: status.into(),
        confidence: "high".into(),
        note: String::new(),
        severity: String::new(),
    }
}

/// Extract one part of the xlsx (zip) with the `unzip` CLI (no zip crate in dev-deps).
fn part(bytes: &[u8], name: &str) -> String {
    let dir = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".into());
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let path = format!("{dir}/accord-xlsx-{}-{n}.xlsx", std::process::id());
    std::fs::File::create(&path).unwrap().write_all(bytes).unwrap();
    let out = Command::new("unzip")
        .args(["-p", &path, name])
        .stdout(Stdio::piped())
        .output()
        .expect("unzip available");
    let _ = std::fs::remove_file(&path);
    assert!(out.status.success(), "part {name} missing");
    String::from_utf8(out.stdout).unwrap()
}

fn text(bytes: &[u8]) -> String {
    format!(
        "{}{}{}",
        part(bytes, "xl/worksheets/sheet1.xml"),
        part(bytes, "xl/sharedStrings.xml"),
        part(bytes, "xl/workbook.xml")
    )
}

#[test]
fn test_opens_with_zip_reader() {
    let kb = Kb::embedded();
    let b = linter_table(&[row("Pas de goto", Some("cpp:S907"), "validated")], None, None, &kb);
    assert_eq!(&b[..2], b"PK");
    let t = text(&b);
    assert!(t.contains("Pas de goto"));
    assert!(t.contains("cpp:S907"));
    assert!(t.contains("My linter") && t.contains("Summary"));
    assert!(t.contains("autoFilter"));
    assert!(!t.contains("Active in profile"));
}

#[test]
fn test_row_without_equivalent_written() {
    let kb = Kb::embedded();
    let b = linter_table(&[row("In-house rule", None, "no equivalent")], None, None, &kb);
    let t = text(&b);
    assert!(t.contains("In-house rule"));
    assert!(t.contains("no equivalent"));
}

#[test]
fn test_profile_column_and_unknown_key() {
    let kb = Kb::embedded();
    let mut p = SonarProfile::default();
    p.rules.insert("cpp:S907".into(), Default::default());
    let b = linter_table(
        &[row("a", Some("cpp:S907"), "validated"), row("b", Some("cpp:S99999"), "to validate")],
        None, Some(&p),
        &kb,
    );
    let t = text(&b);
    assert!(t.contains("Active in profile"));
    assert!(t.contains("not in the profile"));
    assert!(t.contains("cpp:S99999"));
}

#[test]
fn test_empty_rows_no_panic() {
    let b = linter_table(&[], None, None, &Kb::embedded());
    assert_eq!(&b[..2], b"PK");
    // an empty export says why instead of showing a bare header
    assert!(text(&b).contains("No rules: paste your rules"));
}

#[test]
fn test_overlong_cell_is_cut_not_lost() {
    let kb = Kb::embedded();
    let long = "x".repeat(40000);
    let bytes = linter_table(&[row(&long, None, "no equivalent"), row("suite", None, "no equivalent")], None, None, &kb);
    let t = text(&bytes);
    assert!(t.contains("xxxxxxxxxx") && t.contains("suite"), "row kept");
    assert!(!t.contains(&"x".repeat(32768)));
}

#[test]
fn test_imported_columns_come_first_in_the_given_order() {
    let table = LinterTable {
        columns: vec!["Owner".into(), "Rule text".into()],
        cells: vec![vec!["Alice".into(), "no goto".into()], vec!["=1+1".into()]],
    };
    let rows = [row("no goto", Some("cpp:S907"), "validated"), row("short row", None, "no equivalent")];
    let b = linter_table(&rows, Some(&table), None, &Kb::embedded());
    let strings = part(&b, "xl/sharedStrings.xml");
    // shared strings are numbered in writing order: title, subtitle, then the header row
    let at = |s: &str| strings.find(&format!(">{s}<")).unwrap_or_else(|| panic!("{s} missing in {strings}"));
    assert!(at("Owner") < at("Rule text") && at("Rule text") < at("Sonar rule") && at("Sonar rule") < at("Notes"));
    assert!(at("Alice") < at("no goto") && at("no goto") < at("cpp:S907"));
    assert!(!strings.contains(">No.<") && !strings.contains(">My rule<"));
    // an imported cell is text, never a formula
    assert!(strings.contains("=1+1") && !part(&b, "xl/worksheets/sheet1.xml").contains("<f>"));
}

#[test]
fn test_imported_table_without_kept_column() {
    let b = linter_table(&[row("a", Some("cpp:S907"), "validated")], Some(&LinterTable::default()), None, &Kb::embedded());
    assert!(text(&b).contains("cpp:S907"));
}

#[test]
fn test_conflicting_sonar_rules_are_noted_on_both_rows() {
    let kb = Kb::embedded();
    let a = row("C comments only", Some("cpp:S787"), "validated");
    let b = row("no trailing comments", Some("cpp:S1708"), "validated");
    let t = text(&linter_table(&[a.clone(), row("x", Some("cpp:S907"), "validated"), b], None, None, &kb));
    assert!(t.contains("conflicts with cpp:S1708 (no trailing comments)"));
    assert!(t.contains("conflicts with cpp:S787 (C comments only)"));
    assert_eq!(t.matches("conflicts with").count(), 2);
    // the other rule is not in the list: nothing to say
    assert!(!text(&linter_table(&[a], None, None, &kb)).contains("conflicts with"));
}
