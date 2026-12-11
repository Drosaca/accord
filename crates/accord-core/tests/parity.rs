//! Parity of the Rust analysis with the Python `analyze` goldens (tests/parity, tests/parity-extra).
use accord_core::analysis::analyze_full;
use accord_core::config::{read_sonar_full, read_tidy_full};
use accord_core::{derive, Kb, Origin};
use serde_json::Value;
use std::path::Path;

fn root() -> String {
    format!("{}/../..", env!("CARGO_MANIFEST_DIR"))
}

fn read(p: &str) -> String {
    std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

/// First differing JSON path ("" when equal).
fn diff(a: &Value, b: &Value, path: &str) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys()) {
                let p = format!("{path}/{k}");
                match (x.get(k), y.get(k)) {
                    (Some(u), Some(v)) => {
                        if let Some(d) = diff(u, v, &p) {
                            return Some(d);
                        }
                    }
                    (u, v) => return Some(format!("{p}: rust={u:?} golden={v:?}")),
                }
            }
            None
        }
        (Value::Array(x), Value::Array(y)) => {
            for i in 0..x.len().max(y.len()) {
                let p = format!("{path}/{i}");
                match (x.get(i), y.get(i)) {
                    (Some(u), Some(v)) => {
                        if let Some(d) = diff(u, v, &p) {
                            return Some(d);
                        }
                    }
                    (u, v) => return Some(format!("{p}: rust={u:?} golden={v:?}")),
                }
            }
            None
        }
        _ if a == b => None,
        _ => Some(format!("{path}: rust={a} golden={b}")),
    }
}

fn check_set(checks: &str) -> Vec<String> {
    let mut v: Vec<String> = checks.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    v.sort();
    v
}

#[test]
fn parity_all_pairs() {
    let root = root();
    let kb = Kb::embedded();
    let mut dirs: Vec<_> = std::fs::read_dir(format!("{root}/tests/parity")).unwrap().map(|e| e.unwrap().path()).collect();
    dirs.sort();
    assert_eq!(dirs.len(), 77);
    let mut failures = vec![];
    for d in &dirs {
        let name = d.file_name().unwrap().to_string_lossy().to_string();
        let input: Value = serde_json::from_str(&read(&d.join("input.json").to_string_lossy())).unwrap();
        let golden: Value = serde_json::from_str(&read(&d.join("analysis.json").to_string_lossy())).unwrap();
        let sonar_path = input["sonar_effective"].as_str().unwrap();
        // a Sonar side derived from the .clang-tidy is a file of the golden directory, not of the repository
        let sonar_file = if sonar_path == "derived.sonar.xml" {
            d.join(sonar_path).to_string_lossy().to_string()
        } else {
            format!("{root}/{sonar_path}")
        };
        let (sonar, smeta) = read_sonar_full(&read(&sonar_file)).unwrap();
        let tidy_text = match input["tidy"].as_str() {
            Some(p) => {
                let text = read(&format!("{root}/{p}"));
                if input["sonar"].is_null() {
                    // only a .clang-tidy: derive::complete derives the Sonar side, the golden's rules exactly
                    let (t, _) = read_tidy_full(&text).unwrap();
                    let ws = derive::complete(None, Some(t), &kb);
                    if ws.sonar_origin != Origin::Derived || ws.tidy_origin != Origin::Loaded {
                        failures.push(format!("{name}: Sonar side not derived from the .clang-tidy"));
                    }
                    let (got, want): (Vec<_>, Vec<_>) = (ws.sonar.rules.keys().collect(), sonar.rules.keys().collect());
                    if got != want {
                        failures.push(format!("{name}: derived Sonar rules differ from derived.sonar.xml"));
                    }
                }
                text
            }
            None => {
                // derived: compare derive::complete's export with the golden file (same check set)
                let derived = read(&d.join("derived.clang-tidy").to_string_lossy());
                let given = if input["sonar"].is_null() { None } else { Some(sonar.clone()) };
                let ws = derive::complete(given, None, &kb);
                assert_eq!(ws.tidy_origin, Origin::Derived);
                // the raw derivation is the golden's check set; the export then drops what the default
                // decisions (Sonar leads) remove from conflicts, and only that
                let (b, _) = read_tidy_full(&derived).unwrap();
                let (raw, gold) = (check_set(&ws.tidy.checks), check_set(&b.checks));
                if raw != gold {
                    failures.push(format!("{name}: derived checks differ from derived.clang-tidy"));
                }
                let (e, _) = read_tidy_full(&derive::export_tidy(&ws)).unwrap();
                let exported: Vec<String> = check_set(&e.checks).into_iter().filter(|c| c != "-*").collect();
                let dropped = derive::resolve(&ws).tidy_dropped;
                let mut expect: Vec<String> = gold.into_iter().filter(|c| c != "-*" && !dropped.contains(c)).collect();
                expect.sort();
                if exported != expect {
                    failures.push(format!("{name}: exported checks != golden minus conflict-dropped"));
                }
                derived
            }
        };
        let (tidy, tmeta) = read_tidy_full(&tidy_text).unwrap();
        let got = analyze_full(&sonar, &smeta, &tidy, &tmeta, &kb);
        if let Some(p) = diff(&got, &golden, "") {
            failures.push(format!("{name}: {p}"));
        }
    }
    assert!(failures.is_empty(), "{} of 77 differ:\n{}", failures.len(), failures.join("\n"));
}

#[test]
fn parity_extra_meta_paths() {
    let base = format!("{}/tests/parity-extra", root());
    let kb = Kb::embedded();
    let mut n = 0;
    let mut failures = vec![];
    let mut dirs: Vec<_> = std::fs::read_dir(&base).unwrap().map(|e| e.unwrap().path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    for d in dirs {
        let f = |n: &str| read(&d.join(n).to_string_lossy());
        let golden: Value = serde_json::from_str(&f("analysis.json")).unwrap();
        let (sonar, smeta) = read_sonar_full(&f("profile.xml")).unwrap();
        let (tidy, tmeta) = read_tidy_full(&f("config.clang-tidy")).unwrap();
        let got = analyze_full(&sonar, &smeta, &tidy, &tmeta, &kb);
        if let Some(p) = diff(&got, &golden, "") {
            failures.push(format!("{}: {p}", d.file_name().unwrap().to_string_lossy()));
        }
        n += 1;
    }
    assert!(Path::new(&base).exists() && n >= 8);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
