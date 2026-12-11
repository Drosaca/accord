//! Config readers against the Python reference (expected.json, written by the `parity` stage of rulemap).
use accord_core::config::*;
use accord_core::{Kb, SonarProfile, TidyConfig};
use serde_json::{json, Value};
use std::collections::BTreeMap;

const REAL: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/real/");

fn expected() -> Value {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/config/expected.json");
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn real(rel: &str) -> String {
    std::fs::read_to_string(format!("{REAL}{rel}")).unwrap()
}

fn sonar_json(p: &SonarProfile, m: &SonarMeta) -> Value {
    let mut rules = serde_json::Map::new();
    for (k, params) in &p.rules {
        let mut r = serde_json::Map::new();
        r.insert("params".into(), json!(params));
        if let Some(t) = m.templates.get(k) {
            r.insert("template".into(), json!(t));
        }
        rules.insert(k.clone(), Value::Object(r));
    }
    let mut o = serde_json::Map::new();
    o.insert("name".into(), json!(p.name));
    o.insert("rules".into(), Value::Object(rules));
    if let Some(par) = &m.parent {
        o.insert("parent".into(), json!(par));
    }
    if !m.duplicates.is_empty() {
        o.insert("duplicates".into(), json!(m.duplicates));
    }
    Value::Object(o)
}

fn tidy_json(t: &TidyConfig, m: &TidyMeta) -> Value {
    let mut o = serde_json::Map::new();
    o.insert("checks".into(), if m.checks_present { json!(t.checks) } else { Value::Null });
    o.insert("options".into(), json!(t.options));
    o.insert("inherit".into(), json!(t.inherit));
    if let Some(e) = &m.inherit_error {
        o.insert("inherit_error".into(), json!(e));
    }
    Value::Object(o)
}

/// Python message without its path, cut where the parser detail starts.
fn norm(py: &str) -> String {
    let s = py.replace(" (<path>)", "").replace(" dans <path>", "");
    for head in ["Profil Sonar illisible (XML invalide)", "Fichier .clang-tidy illisible"] {
        if s.starts_with(head) {
            return head.to_string();
        }
    }
    s
}

fn check_error(got: &str, py: &str, name: &str) {
    let want = norm(py);
    assert!(got.starts_with(&want), "{name}: got {got:?}, want prefix {want:?}");
}

fn names() -> Vec<String> {
    Kb::embedded().tidy_checks_ui.iter().map(|c| c.name.clone()).collect()
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

#[test]
fn test_matches_python_on_real_configs() {
    let exp = expected();
    let names = names();
    assert!(!names.is_empty());
    let mut n = 0;
    for (rel, e) in exp["sonar_real"].as_object().unwrap() {
        let (p, m) = read_sonar_full(&real(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
        assert_eq!(sonar_json(&p, &m), e["ok"], "{rel}");
        n += 1;
    }
    for (rel, e) in exp["tidy_real"].as_object().unwrap() {
        let (t, m) = read_tidy_full(&real(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
        assert_eq!(tidy_json(&t, &m), e["ok"], "{rel}");
        let en = tidy_enabled(&t, &m, &names);
        let want = &exp["enabled_real"][rel];
        assert_eq!(json!(en.enabled), want["enabled"], "{rel} enabled");
        assert_eq!(json!(en.unmatched), want["unmatched"], "{rel} unmatched");
        assert_eq!(json!(en.reporting), want["reporting"], "{rel} reporting");
        n += 1;
    }
    assert!(n >= 18, "only {n} real files checked");
}

#[test]
fn test_inline_sonar_cases() {
    for (name, e) in expected()["sonar_inline"].as_object().unwrap() {
        let r = read_sonar_full(e["xml"].as_str().unwrap());
        match (r, e.get("ok"), e.get("error")) {
            (Ok((p, m)), Some(ok), _) => assert_eq!(&sonar_json(&p, &m), ok, "{name}"),
            (Err(got), _, Some(py)) => check_error(&got, py.as_str().unwrap(), name),
            (r, _, _) => panic!("{name}: unexpected {r:?}"),
        }
    }
}

#[test]
fn test_inline_tidy_cases() {
    let mut n = 0;
    for (name, e) in expected()["tidy_inline"].as_object().unwrap() {
        let r = read_tidy_full(e["yaml"].as_str().unwrap());
        match (r, e.get("ok"), e.get("error")) {
            (Ok((t, m)), Some(ok), _) => assert_eq!(&tidy_json(&t, &m), ok, "{name}"),
            (Err(got), _, Some(py)) => check_error(&got, py.as_str().unwrap(), name),
            (r, _, _) => panic!("{name}: unexpected {r:?}"),
        }
        n += 1;
    }
    assert!(n > 40);
}

#[test]
fn test_doctype_refused() {
    let xml = "<?xml version='1.0'?><!DOCTYPE profile [<!ENTITY a 'x'>]><profile><name>p</name></profile>";
    assert!(read_sonar(xml).unwrap_err().contains("DOCTYPE"));
    let nul: String = "<!DOCTYPE profile><profile/>".chars().flat_map(|c| [c, '\0']).collect();
    assert!(read_sonar(&nul).unwrap_err().contains("DOCTYPE"));
    assert!(read_sonar("<!  entity a 'x'><profile/>").unwrap_err().contains("DOCTYPE"));
}

#[test]
fn test_llvm_octal_is_decimal() {
    for raw in ["010", "'010'"] {
        let t = read_tidy(&format!("CheckOptions:\n  readability-function-size.ParameterThreshold: {raw}\n")).unwrap();
        assert_eq!(t.options["readability-function-size.ParameterThreshold"], "010");
    }
    // every scalar stays its text
    let t = read_tidy("CheckOptions:\n  a.A: ~\n  a.B: null\n  a.C: 0x10\n  a.D:\n").unwrap();
    assert_eq!(t.options["a.A"], "~");
    assert_eq!(t.options["a.B"], "null");
    assert_eq!(t.options["a.C"], "0x10");
    assert_eq!(t.options["a.D"], "");
}

#[test]
fn test_refused_files() {
    let e = read_tidy("checks: '-*'\n").unwrap_err();
    assert!(e.contains("unknown key") && e.contains("« Checks »"));
    assert!(read_tidy("Checks: '-*'\nFoo: 1\n").unwrap_err().contains("unknown key"));
    assert!(read_tidy("Checks: 'a'\nChecks: 'b'\n").unwrap_err().contains("duplicated mapping key"));
    assert!(read_tidy("Checks: '-*'\nCheckOptions:\n  a.B: 1\n  a.B: 2\n").unwrap_err().contains("duplicated mapping key"));
    assert!(read_tidy("Checks: '-*'\nCheckOptions:\n  - key: a.B\n    value: 1\n  - key: a.B\n    value: 2\n").is_ok());
    // later documents are never parsed
    assert_eq!(read_tidy("Checks: 'a-*'\n---\nFoo: [unclosed\n").unwrap().checks, "a-*");
}

#[test]
fn test_bool_helpers() {
    for t in ["y", "Yes", "ON", "true"] {
        assert_eq!(llvm_bool(t), Some(true));
    }
    for t in ["t", "tRue", "1", "yEs", ""] {
        assert_eq!(llvm_bool(t), None);
    }
    assert_eq!(option_bool("2"), Some(true));
    assert_eq!(option_bool("0"), Some(false));
    assert_eq!(option_bool("010"), Some(true));
    assert_eq!(option_bool("foo"), None);
}

#[test]
fn test_enabled_checks_example() {
    let r = enabled_checks("-*,modernize-*,-modernize-use-auto,nope-*", &s(&["modernize-use-auto", "modernize-use-override"]));
    assert_eq!(r.enabled, s(&["modernize-use-override"]));
    assert_eq!(r.unmatched, s(&["nope-*"]));
}

#[test]
fn test_enabled_matches_python_cases() {
    let all = names();
    for c in expected()["enabled_cases"].as_array().unwrap() {
        let list: Vec<String> = match c["names"].as_array() {
            Some(a) => a.iter().map(|v| v.as_str().unwrap().to_string()).collect(),
            None => all.clone(),
        };
        let g = c["globs"].as_str();
        let r = enabled_checks_full(g, &list);
        assert_eq!(json!(r.enabled), c["result"]["enabled"], "{g:?}");
        assert_eq!(json!(r.unmatched), c["result"]["unmatched"], "{g:?}");
        assert_eq!(json!(r.reporting), c["result"]["reporting"], "{g:?}");
    }
}

#[test]
fn test_diagnostic_globs_match_python() {
    for (g, want) in expected()["diagnostic_globs"].as_object().unwrap() {
        let arg = if g == "<none>" { None } else { Some(g.as_str()) };
        assert_eq!(json!(diagnostic_globs(arg)), *want, "{g}");
    }
}

#[test]
fn test_sonar_default_profile_reads() {
    let (p, _) = read_sonar_full(&real("sonar/sonar-way-core.xml")).unwrap();
    assert_eq!(p.rules.len(), 176);
    let _: BTreeMap<_, _> = p.rules;
}
