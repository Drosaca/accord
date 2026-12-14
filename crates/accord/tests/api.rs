#[path = "../src/api.rs"]
#[allow(dead_code)]
mod api;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;

fn app() -> axum::Router {
    api::router(api::AppState::embedded())
}

async fn send(app: axum::Router, req: Request<Body>) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let r = app.oneshot(req).await.unwrap();
    let (s, h) = (r.status(), r.headers().clone());
    (s, h, r.into_body().collect().await.unwrap().to_bytes().to_vec())
}

fn req(method: &str, uri: &str, ct: &str, body: &str) -> Request<Body> {
    Request::builder().method(method).uri(uri).header("content-type", ct).body(Body::from(body.to_string())).unwrap()
}

#[tokio::test]
async fn state_defaults() {
    let (s, _, b) = send(app(), req("GET", "/api/state", "text/plain", "")).await;
    assert_eq!(s, StatusCode::OK);
    let v: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(v["sonar"]["origin"], "default");
    assert_eq!(v["sonar"]["name"], "Sonar way core");
    assert_eq!(v["sonar"]["rules"], 176);
    assert_eq!(v["tidy"]["origin"], "derived");
}

#[tokio::test]
async fn state_tidy_only_says_the_sonar_side_is_derived() {
    let a = app();
    upload(&a, "/api/tidy", "Checks: '-*,modernize-use-override,readability-else-after-return,bugprone-use-after-move'\n").await;
    let v = get_json(&a, "/api/state").await;
    assert_eq!(v["sonar"]["origin"], "derived");
    assert_eq!(v["sonar"]["derived_from"], "tidy");
    assert_eq!(v["sonar"]["name"], "Dérivé du .clang-tidy");
    assert!(v["sonar"]["rules"].as_u64().unwrap() > 0 && v["sonar"]["rules"] != 176, "{v}");
    assert_eq!(v["tidy"]["origin"], "loaded");
    // the analysis and the Sonar export see that derived profile, not Sonar way core
    let sonar = get_text(&a, "/api/export/sonar").await;
    let kept = sonar.matches("<rule>").count() as u64;
    assert_eq!(kept + dropped_sonar(&a).await, v["sonar"]["rules"].as_u64().unwrap());
    // loading a profile then replaces the derivation
    upload(&a, "/api/sonar", &read(&repo_root().join("tests/fixtures/real/sonar/boup.xml"))).await;
    let v = get_json(&a, "/api/state").await;
    assert_eq!(v["sonar"]["origin"], "loaded");
    assert!(v["sonar"].get("derived_from").is_none());
    // and clearing both sides goes back to the defaults
    upload(&a, "/api/sonar", "").await;
    upload(&a, "/api/tidy", "").await;
    let v = get_json(&a, "/api/state").await;
    assert_eq!((v["sonar"]["origin"].as_str(), v["sonar"]["rules"].as_u64()), (Some("default"), Some(176)));
    assert_eq!((v["tidy"]["origin"].as_str(), v["tidy"]["derived_from"].as_str()), (Some("derived"), Some("sonar")));
}

/// Number of Sonar rules the default decisions drop (a conflict can drop a Sonar rule from the export).
async fn dropped_sonar(a: &axum::Router) -> u64 {
    let r = get_json(a, "/api/resolution").await;
    r["dropped"].as_array().unwrap().iter().filter(|d| d["rule"].as_str().unwrap().contains(':')).count() as u64
}

#[tokio::test]
async fn decision_invalid_choice_is_json_error() {
    let (s, _, b) = send(app(), req("POST", "/api/decision", "application/json", &json!({"pair":"a|b","choice":"zzz"}).to_string())).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let v: Value = serde_json::from_slice(&b).unwrap();
    assert!(v["erreur"].as_str().unwrap().contains("zzz"));
}

#[tokio::test]
async fn decision_bad_pair_and_bad_json() {
    let (s, _, _) = send(app(), req("POST", "/api/decision", "application/json", &json!({"pair":"ab","choice":"sonar"}).to_string())).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _, b) = send(app(), req("POST", "/api/decision", "application/json", "{")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(serde_json::from_slice::<Value>(&b).unwrap()["erreur"].is_string());
}

#[tokio::test]
async fn decision_valid_ok() {
    let (s, _, _) = send(app(), req("POST", "/api/decision", "application/json", &json!({"pair":"a|b","choice":"both"}).to_string())).await;
    assert_eq!(s, StatusCode::OK);
}

#[tokio::test]
async fn empty_posts_clear_and_split_empty() {
    let a = app();
    for u in ["/api/sonar", "/api/tidy"] {
        let (s, _, _) = send(a.clone(), req("POST", u, "text/plain", "  ")).await;
        assert_eq!(s, StatusCode::OK);
    }
    let (s, _, b) = send(a.clone(), req("POST", "/api/linter/split", "text/plain", "")).await;
    assert_eq!((s, b), (StatusCode::OK, b"[]".to_vec()));
    let (s, _, b) = send(a, req("GET", "/api/linter/search?q=", "text/plain", "")).await;
    assert_eq!((s, b), (StatusCode::OK, b"[]".to_vec()));
}

#[tokio::test]
async fn rows_put_validates_json() {
    let a = app();
    let rows = json!([{"mine":"pas de goto","sonar":"cpp:S907","status":"validated","confidence":"high","note":""},
                      {"mine":"x","sonar":null,"status":"aucune","confidence":"","note":"n"}]);
    let (s, _, _) = send(a.clone(), req("PUT", "/api/linter/rows", "application/json", &rows.to_string())).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, b) = send(a, req("PUT", "/api/linter/rows", "application/json", "{\"a\":1}")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(serde_json::from_slice::<Value>(&b).unwrap()["erreur"].is_string());
}

#[tokio::test]
async fn test_export_without_configs_uses_defaults() {
    for (u, name) in [("/api/export/clang-tidy", ".clang-tidy"), ("/api/export/sonar", "sonar-profile.xml")] {
        let (s, h, b) = send(app(), req("GET", u, "text/plain", "")).await;
        assert_eq!(s, StatusCode::OK, "{u}");
        assert!(h["content-disposition"].to_str().unwrap().contains(name));
        assert!(!b.is_empty());
    }
}

#[tokio::test]
async fn test_xlsx_content_type() {
    let (s, h, b) = send(app(), req("GET", "/api/export/xlsx", "text/plain", "")).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h["content-type"], "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet");
    assert!(h["content-disposition"].to_str().unwrap().starts_with("attachment"));
    assert_eq!(&b[..2], b"PK");
}

#[tokio::test]
async fn analysis_after_defaults() {
    let (s, _, b) = send(app(), req("GET", "/api/analysis", "text/plain", "")).await;
    assert_eq!(s, StatusCode::OK);
    assert!(serde_json::from_slice::<Value>(&b).unwrap().is_object());
}

// ---------------------------------------------------------------------------------------------
// Wiring to the real core
// ---------------------------------------------------------------------------------------------

fn repo_root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn parity_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/parity")
}

fn read(p: &std::path::Path) -> String {
    std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

async fn upload(a: &axum::Router, uri: &str, text: &str) {
    let (s, _, b) = send(a.clone(), req("POST", uri, "text/plain", text)).await;
    assert_eq!(s, StatusCode::OK, "{uri}: {}", String::from_utf8_lossy(&b));
}

async fn get_json(a: &axum::Router, uri: &str) -> Value {
    let (s, _, b) = send(a.clone(), req("GET", uri, "text/plain", "")).await;
    assert_eq!(s, StatusCode::OK, "{uri}");
    serde_json::from_slice(&b).unwrap()
}

async fn get_text(a: &axum::Router, uri: &str) -> String {
    let (s, _, b) = send(a.clone(), req("GET", uri, "text/plain", "")).await;
    assert_eq!(s, StatusCode::OK, "{uri}");
    String::from_utf8(b).unwrap()
}

/// Path of the first difference between two JSON values (for readable failures).
fn first_diff(a: &Value, b: &Value, path: &str) -> String {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys()) {
                match (x.get(k), y.get(k)) {
                    (Some(p), Some(q)) if p != q => return first_diff(p, q, &format!("{path}.{k}")),
                    (Some(_), None) | (None, Some(_)) => return format!("{path}.{k} (missing on one side)"),
                    _ => {}
                }
            }
            path.to_string()
        }
        (Value::Array(x), Value::Array(y)) => {
            for (i, (p, q)) in x.iter().zip(y).enumerate() {
                if p != q {
                    return first_diff(p, q, &format!("{path}[{i}]"));
                }
            }
            format!("{path} (length {} vs {})", x.len(), y.len())
        }
        _ => format!("{path}: {a} vs {b}"),
    }
}

#[tokio::test]
async fn test_analysis_equals_python_goldens() {
    let mut dirs: Vec<_> = std::fs::read_dir(parity_dir()).unwrap().map(|e| e.unwrap().path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    assert!(dirs.len() >= 70, "{}", dirs.len());
    for dir in dirs {
        let input: Value = serde_json::from_str(&read(&dir.join("input.json"))).unwrap();
        let a = app();
        // a side left to null stays unloaded: the API completes it with its defaults, as the golden did
        for (field, uri) in [("sonar", "/api/sonar"), ("tidy", "/api/tidy")] {
            if let Some(rel) = input[field].as_str() {
                upload(&a, uri, &read(&repo_root().join(rel))).await;
            }
        }
        // The core derives a .clang-tidy without the deprecated Sonar rules (the Python golden keeps them),
        // so the derived side is only reproduced exactly for Sonar way core: for the other profiles the
        // golden derived.clang-tidy is uploaded as the tidy config (the analysis then sees the same input).
        let core = input["sonar"].is_null() || input["sonar"].as_str().is_some_and(|p| p.ends_with("/sonar-way-core.xml"));
        if input["tidy"].is_null() && !core {
            upload(&a, "/api/tidy", &read(&dir.join("derived.clang-tidy"))).await;
        }
        let want: Value = serde_json::from_str(&read(&dir.join("analysis.json"))).unwrap();
        let got = get_json(&a, "/api/analysis").await;
        if got != want {
            panic!("{}: first difference at {}", dir.display(), first_diff(&got, &want, "$"));
        }
    }
}

#[tokio::test]
async fn test_analysis_keeps_sonar_meta() {
    // a backup with a template custom rule, a duplicated rule and a parent profile
    let xml = r#"<?xml version="1.0"?><profile><name>P</name><language>cpp</language><parent>Sonar way</parent><rules>
      <rule><repositoryKey>cpp</repositoryKey><key>S1</key><priority>MAJOR</priority><parameters/></rule>
      <rule><repositoryKey>cpp</repositoryKey><key>S1</key><priority>MAJOR</priority><parameters/></rule>
      <rule><repositoryKey>cpp</repositoryKey><key>MyCustom</key><priority>MAJOR</priority><templateKey>S124</templateKey><parameters/></rule>
    </rules></profile>"#;
    let a = app();
    upload(&a, "/api/sonar", xml).await;
    let v = get_json(&a, "/api/analysis").await;
    let text = v.to_string();
    assert!(text.contains("Sonar way"), "parent missing: {text}");
    assert!(text.contains("MyCustom"), "template rule missing: {text}");
    // same JSON as core on the same input
    let (p, m) = accord_core::config::read_sonar_full(xml).unwrap();
    let kb = accord_core::Kb::embedded();
    let ws = accord_core::derive::complete(Some(p), None, &kb);
    let tm = accord_core::config::TidyMeta { checks_present: true, inherit_error: None };
    assert_eq!(v, accord_core::analysis::analyze_full(&ws.sonar, &m, &ws.tidy, &tm, &kb));
}

#[tokio::test]
async fn test_exports_without_configs_are_sonar_way_core_and_derived_tidy() {
    let a = app();
    let tidy = get_text(&a, "/api/export/clang-tidy").await;
    let golden = read(&parity_dir().join("sonar-way-core__none/derived.clang-tidy"));
    let checks = |t: &str| t.lines().find(|l| l.starts_with("Checks:")).unwrap().to_string();
    assert_eq!(checks(&tidy), checks(&golden));
    let sonar = get_text(&a, "/api/export/sonar").await;
    assert!(sonar.contains("<name>Sonar way core (Accord)</name>"), "{sonar}");
    assert_eq!(sonar.matches("<rule>").count(), 176);
    let kb = accord_core::Kb::embedded();
    for k in kb.profile("default") {
        let (repo, key) = k.split_once(':').unwrap();
        assert!(sonar.contains(&format!("<repositoryKey>{repo}</repositoryKey><key>{key}</key>")), "{k}");
    }
}

#[tokio::test]
async fn test_xlsx_opens_with_row_without_equivalent() {
    let a = app();
    let rows = json!([{"mine":"In-house rule with no equivalent","sonar":null,"status":"no equivalent","confidence":"","note":"n"},
                      {"mine":"pas de goto","sonar":"cpp:S907","status":"validated","confidence":"high","note":""}]);
    let (s, _, _) = send(a.clone(), req("PUT", "/api/linter/rows", "application/json", &rows.to_string())).await;
    assert_eq!(s, StatusCode::OK);
    let (s, h, b) = send(a, req("GET", "/api/export/xlsx", "text/plain", "")).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h["content-type"], "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet");
    assert!(h["content-disposition"].to_str().unwrap().contains("linter-rules.xlsx"));
    assert_eq!(&b[..2], b"PK");
    let dir = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".into());
    let path = format!("{dir}/accord-api-{}.xlsx", std::process::id());
    std::fs::write(&path, &b).unwrap();
    let out = std::process::Command::new("unzip").args(["-p", &path, "xl/sharedStrings.xml"]).output().expect("unzip available");
    let _ = std::fs::remove_file(&path);
    assert!(out.status.success());
    let t = String::from_utf8(out.stdout).unwrap();
    assert!(t.contains("In-house rule with no equivalent") && t.contains("cpp:S907"), "{t}");
    // without any upload the default profile is used, so the profile column is filled
    assert!(t.contains("Active in profile") && t.contains("Sonar way core"), "{t}");
}

#[tokio::test]
async fn test_search_pas_de_goto_returns_s907_among_the_best() {
    let v = get_json(&app(), "/api/linter/search?q=pas%20de%20goto").await;
    let hits = v.as_array().unwrap();
    assert!(!hits.is_empty());
    // "pas" and "de" are stop words: every rule about goto ties at the top score and the core orders
    // ties by key, so cpp:S907 is among the best hits but not necessarily the first (see F-T15-1 note).
    let top = hits[0]["score"].as_f64().unwrap();
    let s907 = hits.iter().find(|h| h["key"] == "cpp:S907").expect("cpp:S907 among the hits");
    assert_eq!(s907["score"].as_f64().unwrap(), top);
    assert_eq!(s907["confidence"], "forte");
    // the hit fields come from the core search, not from the API
    assert!(s907["matched_terms"].as_array().unwrap().iter().any(|t| t == "goto"));
    assert_eq!(s907["deprecated"], false);
    assert!(s907["title_fr"].as_str().unwrap().contains("goto") && s907["name"].as_str().unwrap().contains("goto"));
}

const PAIR: &str = "cpp:M23_338|modernize-macro-to-enum";

async fn conflicted_app() -> axum::Router {
    let a = app();
    let sonar = "<profile><name>P</name><language>cpp</language><rules><rule><repositoryKey>cpp</repositoryKey><key>M23_338</key><priority>MAJOR</priority><parameters/></rule></rules></profile>";
    upload(&a, "/api/sonar", sonar).await;
    upload(&a, "/api/tidy", "Checks: '-*,modernize-macro-to-enum,misc-unused-using-decls'\n").await;
    a
}

async fn decide(a: &axum::Router, pair: &str, choice: &str) {
    let (s, _, _) = send(a.clone(), req("POST", "/api/decision", "application/json", &json!({"pair":pair,"choice":choice}).to_string())).await;
    assert_eq!(s, StatusCode::OK);
}

#[tokio::test]
async fn test_resolution_shows_what_is_dropped_and_follows_decisions() {
    let a = conflicted_app().await;
    let v = get_json(&a, "/api/resolution").await;
    let c = &v["conflicts"][0];
    assert_eq!(c["pair"], PAIR);
    assert_eq!(c["decision"], Value::Null);
    assert_eq!(c["choice"], c["default_choice"]);
    // default: Sonar leads, the tidy check is dropped
    assert_eq!(v["tidy_dropped"], json!(["modernize-macro-to-enum"]));
    assert_eq!(v["sonar"], json!(["cpp:M23_338"]));
    assert_eq!(v["dropped"][0]["rule"], "modernize-macro-to-enum");
    assert!(get_text(&a, "/api/export/clang-tidy").await.contains("-modernize-macro-to-enum"));

    // decision in the reverse order is accepted, as derive does; the Sonar rule goes
    decide(&a, "modernize-macro-to-enum|cpp:M23_338", "tidy").await;
    let v = get_json(&a, "/api/resolution").await;
    assert_eq!(v["conflicts"][0]["decision"], "tidy");
    assert_eq!(v["conflicts"][0]["choice"], "tidy");
    assert_eq!(v["sonar"], json!([]));
    assert_eq!(v["tidy_dropped"], json!([]));
    assert_eq!(v["dropped"][0]["rule"], "cpp:M23_338");
    assert!(!get_text(&a, "/api/export/sonar").await.contains("M23_338"));

    // a new decision replaces the previous one whatever the order of the pair
    decide(&a, PAIR, "both").await;
    let v = get_json(&a, "/api/resolution").await;
    assert_eq!(v["conflicts"][0]["decision"], "both");
    assert_eq!(v["dropped"], json!([]));
    assert!(get_text(&a, "/api/export/sonar").await.contains("<key>M23_338</key>"));
}

#[tokio::test]
async fn test_foreign_host_and_origin_refused() {
    let mk = |host: &str, origin: Option<&str>, uri: &str| {
        let mut b = Request::builder().method("POST").uri(uri).header("content-type", "text/plain").header("host", host);
        if let Some(o) = origin {
            b = b.header("origin", o);
        }
        b.body(Body::from("<profile/>")).unwrap()
    };
    let a = app();
    let (s, _, _) = send(a.clone(), mk("evil.example", None, "/api/sonar")).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, _) = send(a.clone(), mk("127.0.0.1:5000", Some("https://evil.example"), "/api/sonar")).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, b) = send(a.clone(), mk("127.0.0.1:5000", Some("http://127.0.0.1:5000"), "/api/linter/split")).await;
    assert_eq!(s, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    assert!(api::is_local_request(Some("localhost:80"), None));
    assert!(!api::is_local_request(Some("127.0.0.1.evil.com"), None));
}

#[tokio::test]
async fn decision_none_is_not_a_choice() {
    let (s, _, _) = send(app(), req("POST", "/api/decision", "application/json", &json!({"pair":"a|b","choice":"none"}).to_string())).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn sonar_rules_lists_the_whole_catalogue_and_flags_the_profile() {
    let v = get_json(&app(), "/api/sonar/rules").await;
    let rules = v.as_array().unwrap();
    // the picker offers every known rule, not only the 176 of the default profile
    assert_eq!(rules.len(), accord_core::Kb::embedded().sonar_rules_ui.len());
    assert!(rules.len() > 176);
    assert_eq!(rules.iter().filter(|r| r["in_profile"] == true).count(), 176);
    let s907 = rules.iter().find(|r| r["key"] == "cpp:S907").unwrap();
    for f in ["title_fr", "name", "type", "severity", "summary", "tags", "refs"] {
        assert!(!s907[f].is_null(), "{f}");
    }
}

#[tokio::test]
async fn search_limit_is_configurable_and_bounded() {
    let a = app();
    let n = |v: Value| v.as_array().unwrap().len();
    assert_eq!(n(get_json(&a, "/api/linter/search?q=variable").await), 8);
    assert!(n(get_json(&a, "/api/linter/search?q=variable&limit=40").await) > 8);
    assert!(n(get_json(&a, "/api/linter/search?q=variable&limit=100000").await) <= 100);
}

#[tokio::test]
async fn test_sonar_rules_carry_code_examples() {
    let v = get_json(&app(), "/api/sonar/rules").await;
    let r = v.as_array().unwrap().iter().find(|r| r["key"] == "cpp:S5414").expect("S5414 in catalogue");
    let ex = r["examples"].as_array().unwrap();
    assert_eq!(ex[0]["kind"], "noncompliant");
    assert!(ex[0]["code"].as_str().unwrap().contains("class MyClass"));
    let s3656 = v.as_array().unwrap().iter().find(|r| r["key"] == "cpp:S3656").unwrap();
    let kinds: Vec<&str> = s3656["examples"].as_array().unwrap().iter().map(|e| e["kind"].as_str().unwrap()).collect();
    assert!(kinds.contains(&"noncompliant") && kinds.contains(&"compliant"), "{kinds:?}");
}

#[tokio::test]
async fn test_match_rows_then_export_the_table() {
    let a = app();
    let body = json!({"limit": 3, "rows": [["CPP-001", "pas de goto", "Style"], ["CPP-002", "les noms de classes en PascalCase", "Style"], []]});
    let (s, _, b) = send(a.clone(), req("POST", "/api/linter/match", "application/json", &body.to_string())).await;
    assert_eq!(s, StatusCode::OK);
    let v: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(v.as_array().unwrap().len(), 3);
    assert!(v[0].as_array().unwrap().iter().any(|h| h["key"] == "cpp:S907"), "{}", v[0]);
    assert_eq!(v[1][0]["key"], "cpp:S101");
    assert!(v[2].as_array().unwrap().is_empty());
    let (s, _, _) = send(a.clone(), req("POST", "/api/linter/match", "application/json", "{}")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    let sheet = |b: Vec<u8>, tag: &str| {
        let path = std::env::temp_dir().join(format!("accord-table-{}-{tag}.xlsx", std::process::id()));
        std::fs::write(&path, &b).unwrap();
        let out = std::process::Command::new("unzip").arg("-p").arg(&path).arg("xl/sharedStrings.xml").output().expect("unzip available");
        let _ = std::fs::remove_file(&path);
        String::from_utf8(out.stdout).unwrap()
    };
    let table = json!({"columns": ["Domaine", "Exigence"], "rows": [
        {"mine": "pas de goto", "sonar": "cpp:S907", "status": "validated", "confidence": "high", "note": "", "cells": ["Style", "pas de goto"]}]});
    let (s, _, _) = send(a.clone(), req("PUT", "/api/linter/rows", "application/json", &table.to_string())).await;
    assert_eq!(s, StatusCode::OK);
    let t = sheet(send(a.clone(), req("GET", "/api/export/xlsx", "text/plain", "")).await.2, "a");
    assert!(t.find(">Domaine<").unwrap() < t.find(">Exigence<").unwrap() && t.contains(">Active in profile<"), "{t}");
    // pasted rules sent afterwards do not keep the columns of the table
    let rows = json!([{"mine": "x", "sonar": null}]);
    send(a.clone(), req("PUT", "/api/linter/rows", "application/json", &rows.to_string())).await;
    let t = sheet(send(a, req("GET", "/api/export/xlsx", "text/plain", "")).await.2, "b");
    assert!(!t.contains(">Domaine<") && t.contains(">My rule<"), "{t}");
}

#[tokio::test]
async fn test_table_routes_accept_more_than_the_default_body_limit() {
    let big = json!({"columns": ["A"], "rows": [{"mine": "x", "cells": ["y".repeat(3 * 1024 * 1024)]}]});
    let (s, _, _) = send(app(), req("PUT", "/api/linter/rows", "application/json", &big.to_string())).await;
    assert_eq!(s, StatusCode::OK);
}

#[tokio::test]
async fn test_links_flag_the_active_rules_of_the_current_config() {
    let a = app();
    let active = |v: &Value| v["nodes"].as_array().unwrap().iter().filter(|n| n["active"] == true).map(|n| n["key"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let v = get_json(&a, "/api/links").await;
    assert!(v["links"].as_array().unwrap().iter().any(|l| l["kind"] == "conflict" && l["a"] == "cpp:S787" && l["b"] == "cpp:S1708"));
    assert_eq!(v["coverage"]["sonar"]["examined"], 6);
    assert!(active(&v).len() > 50);
    let sonar = "<profile><name>P</name><language>cpp</language><rules><rule><repositoryKey>cpp</repositoryKey><key>S787</key><priority>MAJOR</priority><parameters/></rule></rules></profile>";
    upload(&a, "/api/sonar", sonar).await;
    upload(&a, "/api/tidy", "Checks: '-*,modernize-use-auto'\n").await;
    assert_eq!(active(&get_json(&a, "/api/links").await), ["cpp:S787", "modernize-use-auto"]);
}

async fn profile_of(a: &axum::Router, body: Value) -> Value {
    let (s, _, b) = send(a.clone(), req("POST", "/api/linter/profile", "application/json", &body.to_string())).await;
    assert_eq!(s, StatusCode::OK, "{}", String::from_utf8_lossy(&b));
    serde_json::from_slice(&b).unwrap()
}

fn rule_of<'a>(xml: &'a str, key: &str) -> Option<&'a str> {
    let at = xml.find(&format!("<key>{key}</key>"))?;
    Some(&xml[at..at + xml[at..].find("</rule>")?])
}

#[tokio::test]
async fn linter_profile_completes_the_config_or_stands_alone() {
    let a = app();
    upload(&a, "/api/sonar", "<profile><name>Team</name><language>cpp</language><rules>\
        <rule><repositoryKey>cpp</repositoryKey><key>S107</key><priority>INFO</priority><parameters><parameter><key>max</key><value>5</value></parameter></parameters></rule>\
        <rule><repositoryKey>cpp</repositoryKey><key>S134</key><priority>BLOCKER</priority><parameters/></rule></rules></profile>").await;
    let cur = get_json(&a, "/api/sonar/profile").await;
    assert_eq!((cur["name"].as_str(), cur["rules"][0]["severity"].as_str()), (Some("Team"), Some("INFO")));

    let ask = |mode: &str, levels: Value| json!({"mode": mode, "rules": ["cpp:S107", "cpp:S907", "cpp:Znope"], "levels": levels});
    let v = profile_of(&a, ask("complete", json!({}))).await;
    let x = v["sonar"].as_str().unwrap();
    assert_eq!((v["name"].as_str(), v["rules"].as_u64(), &v["unknown"]), (Some("Team (Accord)"), Some(3), &json!(["cpp:Znope"])));
    // nothing chosen: the severity of the config wins, its parameters stay
    let r = rule_of(x, "S107").unwrap();
    assert!(r.contains("<priority>INFO</priority>") && r.contains("<value>5</value>"), "{r}");
    assert!(rule_of(x, "S134").unwrap().contains("BLOCKER") && rule_of(x, "S907").is_some());

    let v = profile_of(&a, ask("only", json!({"cpp:S107": "CRITICAL"}))).await;
    let x = v["sonar"].as_str().unwrap();
    assert_eq!((v["name"].as_str(), v["rules"].as_u64()), (Some("My linter"), Some(2)));
    let r = rule_of(x, "S107").unwrap();
    assert!(r.contains("<priority>CRITICAL</priority>") && r.contains("<value>5</value>"), "{r}");
    assert!(rule_of(x, "S134").is_none());

    // the current config did not change
    assert_eq!(get_json(&a, "/api/state").await["sonar"]["rules"], 2);
    for bad in [json!({"mode": "x", "rules": []}), ask("only", json!({"cpp:S107": "HIGH"}))] {
        let (s, _, _) = send(a.clone(), req("POST", "/api/linter/profile", "application/json", &bad.to_string())).await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
    }
    // loading the result as the config, then exporting, does not stack the suffix
    let v = profile_of(&a, ask("complete", json!({}))).await;
    upload(&a, "/api/sonar", v["sonar"].as_str().unwrap()).await;
    assert!(get_text(&a, "/api/export/sonar").await.contains("<name>Team (Accord)</name>"));
}

#[tokio::test]
async fn two_conflicting_sonar_rules_both_stay_until_the_user_decides() {
    let a = app();
    let list = get_json(&a, "/api/sonar/conflicts").await;
    assert!(list.as_array().unwrap().iter().any(|c| c["a"] == "cpp:S787" && c["b"] == "cpp:S1708" && c["reason"] != ""));

    upload(&a, "/api/sonar", "<profile><name>T</name><language>cpp</language><rules>\
        <rule><repositoryKey>cpp</repositoryKey><key>S787</key><parameters/></rule></rules></profile>").await;
    let ask = || json!({"mode": "complete", "rules": ["cpp:S1708"], "levels": {}});
    let v = profile_of(&a, ask()).await;
    let x = v["sonar"].as_str().unwrap();
    assert!(rule_of(x, "S787").is_some() && rule_of(x, "S1708").is_some(), "{v}");
    assert_eq!((v["conflicts"][0]["a"].as_str(), v["conflicts"][0]["decided"].as_bool()), (Some("cpp:S787"), Some(false)));

    // the result becomes the config, then the user decides
    upload(&a, "/api/sonar", x).await;
    assert!(get_text(&a, "/api/export/sonar").await.contains("<key>S1708</key>"));
    let body = json!({"pair": "cpp:S787|cpp:S1708", "choice": "tidy"}).to_string();
    let (s, _, _) = send(a.clone(), req("POST", "/api/decision", "application/json", &body)).await;
    assert_eq!(s, StatusCode::OK);
    let x = get_text(&a, "/api/export/sonar").await;
    assert!(rule_of(&x, "S787").is_none() && rule_of(&x, "S1708").is_some());
}
