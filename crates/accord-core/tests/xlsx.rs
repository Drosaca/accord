use accord_core::xlsx::linter_table;
use accord_core::{Kb, LinterRow, SonarProfile};
use std::io::Write;
use std::process::{Command, Stdio};

fn row(mine: &str, sonar: Option<&str>, status: &str) -> LinterRow {
    LinterRow {
        mine: mine.into(),
        sonar: sonar.map(|s| s.into()),
        status: status.into(),
        confidence: "high".into(),
        note: String::new(),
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
    let b = linter_table(&[row("Pas de goto", Some("cpp:S907"), "validated")], None, &kb);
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
    let b = linter_table(&[row("In-house rule", None, "no equivalent")], None, &kb);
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
        Some(&p),
        &kb,
    );
    let t = text(&b);
    assert!(t.contains("Active in profile"));
    assert!(t.contains("not in the profile"));
    assert!(t.contains("cpp:S99999"));
}

#[test]
fn test_empty_rows_no_panic() {
    let b = linter_table(&[], None, &Kb::embedded());
    assert_eq!(&b[..2], b"PK");
    // an empty export says why instead of showing a bare header
    assert!(text(&b).contains("No rules: paste your rules"));
}

#[test]
fn test_overlong_cell_is_cut_not_lost() {
    let kb = Kb::embedded();
    let long = "x".repeat(40000);
    let bytes = linter_table(&[row(&long, None, "no equivalent"), row("suite", None, "no equivalent")], None, &kb);
    let t = text(&bytes);
    assert!(t.contains("xxxxxxxxxx") && t.contains("suite"), "row kept");
    assert!(!t.contains(&"x".repeat(32768)));
}
