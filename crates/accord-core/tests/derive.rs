use accord_core::{derive, Decision, Kb, Origin, SonarProfile, TidyConfig};
use std::collections::BTreeMap;

fn kb() -> Kb {
    Kb::embedded()
}

fn golden_checks(dir: &str) -> Vec<String> {
    let p = format!("{}/../../tests/parity/{dir}/derived.clang-tidy", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(p).unwrap();
    let line = text.lines().find(|l| l.starts_with("Checks:")).unwrap();
    line.trim_start_matches("Checks:").trim().trim_matches('\'').split(',').map(String::from).collect()
}

fn profile(keys: &[&str]) -> SonarProfile {
    SonarProfile { name: "p".into(), rules: keys.iter().map(|k| (k.to_string(), BTreeMap::new())).collect() }
}

fn tidy(checks: &str) -> TidyConfig {
    TidyConfig { checks: checks.into(), ..Default::default() }
}

fn xml(ws: &accord_core::Workspace, name: &str) -> String {
    derive::export_sonar(ws, name, &Default::default(), &BTreeMap::new(), &kb())
}

#[test]
fn test_none_none_is_sonar_way_core() {
    let ws = derive::complete(None, None, &kb());
    assert_eq!(ws.sonar.rules.len(), 176);
    assert_eq!(ws.sonar_origin, Origin::Default);
    assert_eq!(ws.tidy_origin, Origin::Derived);
    let got: Vec<String> = ws.tidy.checks.split(',').map(String::from).collect();
    assert_eq!(got, golden_checks("sonar-way-core__none"));
    assert_eq!(got[0], "-*");
}

#[test]
fn test_other_profiles_match_goldens() {
    let kb = kb();
    for name in ["sonar-way-comprehensive", "sonar-way-extended", "mission-critical", "boup"] {
        let keys = kb.profile(name);
        let p = SonarProfile { name: name.into(), rules: keys.into_iter().map(|k| (k, BTreeMap::new())).collect() };
        let ws = derive::complete(Some(p), None, &kb);
        let want = golden_checks(&format!("{name}__none"));
        let got: Vec<String> = ws.tidy.checks.split(',').map(String::from).collect();
        // deprecated Sonar rules never feed a derived .clang-tidy: result is a subset of the golden
        assert!(got.iter().all(|c| want.contains(c)), "{name}");
        assert!(got.len() + 15 > want.len(), "{name}");
    }
}

const PAIR: &str = "cpp:M23_338|modernize-macro-to-enum";

fn conflicted() -> accord_core::Workspace {
    derive::complete(Some(profile(&["cpp:M23_338"])), Some(tidy("-*,modernize-macro-to-enum,misc-unused-using-decls")), &kb())
}

#[test]
fn test_conflict_default_sonar_leads() {
    let ws = conflicted();
    assert_eq!(ws.conflicts.len(), 1);
    assert_eq!(ws.conflicts[0].pair, PAIR);
    let t = derive::export_tidy(&ws);
    assert!(t.contains("-modernize-macro-to-enum"), "{t}");
    assert!(xml(&ws, "x").contains("<key>M23_338</key>"));
}

#[test]
fn test_decision_keep_both_respected() {
    let mut ws = conflicted();
    ws.decisions.push(Decision { pair: PAIR.into(), choice: "both".into() });
    let t = derive::export_tidy(&ws);
    assert!(t.contains("modernize-macro-to-enum") && !t.contains("-modernize-macro-to-enum"), "{t}");
    assert!(xml(&ws, "x").contains("<key>M23_338</key>"));
}

#[test]
fn test_decision_tidy_drops_sonar() {
    let mut ws = conflicted();
    ws.decisions.push(Decision { pair: PAIR.into(), choice: "tidy".into() });
    assert!(!xml(&ws, "x").contains("M23_338"));
    assert!(!derive::export_tidy(&ws).contains("-modernize-macro-to-enum"));
}

#[test]
fn test_option_conflict_default_and_decision() {
    let ws = derive::complete(
        Some(profile(&["cpp:M23_007"])),
        Some(tidy("-*,bugprone-unused-return-value")),
        &kb(),
    );
    let c = &ws.conflicts[0];
    assert_eq!(c.default_choice, "option");
    let t = derive::export_tidy(&ws);
    assert!(t.contains("bugprone-unused-return-value.AllowCastToVoid: 'true'"), "{t}");
    let mut ws2 = ws.clone();
    ws2.decisions.push(Decision { pair: c.pair.clone(), choice: "both".into() });
    assert!(!derive::export_tidy(&ws2).contains("AllowCastToVoid"));
}

#[test]
fn test_loaded_sides_kept_and_glob_expanded() {
    let ws = derive::complete(Some(profile(&["cpp:S1"])), Some(tidy("bugprone-*,-bugprone-branch-clone")), &kb());
    assert_eq!(ws.sonar_origin, Origin::Loaded);
    assert_eq!(ws.tidy_origin, Origin::Loaded);
    assert!(ws.tidy_enabled.iter().any(|c| c == "bugprone-sizeof-expression"));
    assert!(!ws.tidy_enabled.iter().any(|c| c == "bugprone-branch-clone"));
    assert!(derive::export_tidy(&ws).starts_with("Checks: '-*,bugprone-*,-bugprone-branch-clone'"));
}

#[test]
fn test_export_tidy_verify_config() {
    let ws = derive::complete(None, None, &kb());
    let text = derive::export_tidy(&ws);
    assert!(text.starts_with("Checks: '-*,"));
    assert!(text.contains("\nWarningsAsErrors: ''\n"));
    let dir = std::env::var("TMPDIR").unwrap_or_else(|_| "/tmp".into());
    let path = format!("{dir}/derive-verify-{}.clang-tidy", std::process::id());
    std::fs::write(&path, &text).unwrap();
    // the repo venv ships clang-tidy: look there before PATH
    let venv = format!("{}/../../.venv/bin/clang-tidy", env!("CARGO_MANIFEST_DIR"));
    let exe = if std::path::Path::new(&venv).exists() { venv } else { "clang-tidy".to_string() };
    match std::process::Command::new(&exe).args(["--verify-config", &format!("--config-file={path}")]).output() {
        Ok(out) => {
            let msg = String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && !msg.contains("unknown check"), "{msg}");
        }
        Err(e) => eprintln!("clang-tidy not found ({exe}): {e}; --verify-config skipped"),
    }
    let _ = std::fs::remove_file(&path);
}

#[test]
fn test_export_sonar_params_and_escape() {
    let mut p = profile(&["cpp:S107"]);
    p.rules.get_mut("cpp:S107").unwrap().insert("max".into(), "7<8".into());
    let ws = derive::complete(Some(p), Some(tidy("-*")), &kb());
    let x = xml(&ws, "A&B");
    assert!(x.contains("<name>A&amp;B</name>"));
    assert!(x.contains("<repositoryKey>cpp</repositoryKey><key>S107</key>"));
    assert!(x.contains("<parameter><key>max</key><value>7&lt;8</value></parameter>"));
}

/// Primary name of a check of the knowledge base.
fn primary(kb: &Kb, name: &str) -> String {
    kb.kb["tidy"][name]["alias_of"].as_str().unwrap_or(name).to_string()
}

#[test]
fn test_tidy_only_derives_the_sonar_side() {
    let kb = kb();
    let t = tidy("-*,modernize-use-override,readability-else-after-return,bugprone-use-after-move,misc-no-recursion");
    let ws = derive::complete(None, Some(t), &kb);
    assert_eq!(ws.sonar_origin, Origin::Derived);
    assert_eq!(ws.tidy_origin, Origin::Loaded);
    assert!(!ws.sonar.rules.is_empty(), "a tidy-only workspace must not fall back to Sonar way core");
    assert_ne!(ws.sonar.rules.len(), 176);
    let dep: Vec<&str> = kb.sonar_rules_ui.iter().filter(|r| r.status == "DEPRECATED").map(|r| r.key.as_str()).collect();
    // every derived rule maps back to an enabled check through a confirmed exact/partial row, none is deprecated
    for rule in ws.sonar.rules.keys() {
        assert!(!dep.contains(&rule.as_str()), "{rule} is deprecated");
        let backed = kb.kb["mapping"].as_array().unwrap().iter().any(|m| {
            m["sonar"] == rule.as_str()
                && m["status"] == "confirmed"
                && matches!(m["relation"].as_str().unwrap_or("exact"), "exact" | "partial")
                && m["tidy"].as_str().is_some_and(|c| ws.tidy_enabled.contains(&primary(&kb, c)))
        });
        assert!(backed, "{rule} maps to no enabled check");
    }
}

#[test]
fn test_tidy_only_derivation_follows_the_enabled_checks() {
    let kb = kb();
    let all = derive::complete(None, Some(tidy("-*,modernize-use-override,readability-else-after-return,bugprone-use-after-move")), &kb);
    let fewer = derive::complete(None, Some(tidy("-*,modernize-use-override")), &kb);
    assert!(fewer.sonar.rules.len() < all.sonar.rules.len());
    assert!(fewer.sonar.rules.keys().all(|r| all.sonar.rules.contains_key(r)));
    // nothing enabled, nothing derived
    assert!(derive::complete(None, Some(tidy("-*")), &kb).sonar.rules.is_empty());
}

#[test]
fn test_two_sonar_rules_both_stay_until_decided() {
    let kb = kb();
    let known = derive::sonar_conflicts(&kb);
    assert!(known.iter().any(|c| c.pair == "cpp:S787|cpp:S1708"));
    for c in &known {
        let mut ws = derive::complete(Some(profile(&[&c.a, &c.b])), Some(tidy("-*")), &kb);
        assert_eq!(ws.conflicts.iter().find(|x| x.pair == c.pair).unwrap().default_choice, "both", "{}", c.pair);
        for (choice, a, b) in [(None, true, true), (Some("sonar"), true, false), (Some("tidy"), false, true), (Some("both"), true, true)] {
            if let Some(v) = choice {
                ws.decisions.push(Decision { pair: c.pair.clone(), choice: v.into() });
            }
            let r = derive::resolve(&ws);
            assert_eq!((r.sonar.contains(&c.a), r.sonar.contains(&c.b)), (a, b), "{} {choice:?}", c.pair);
        }
    }
}

#[test]
fn test_derived_sonar_still_leads_the_conflicts() {
    let kb = kb();
    // a tidy that conflicts with a Sonar rule the derivation brings: Sonar leads by default
    let ws = derive::complete(None, Some(tidy("-*,modernize-macro-to-enum")), &kb);
    for c in &ws.conflicts {
        assert!(c.default_choice == "sonar" || c.default_choice == "option", "{}", c.pair);
    }
    let r = derive::resolve(&ws);
    for rule in &r.sonar {
        assert!(ws.sonar.rules.contains_key(rule));
    }
}

#[test]
fn test_a_loaded_sonar_or_both_sides_are_never_derived() {
    let kb = kb();
    let ws = derive::complete(Some(profile(&["cpp:S134"])), Some(tidy("-*,modernize-use-override")), &kb);
    assert_eq!((ws.sonar_origin, ws.tidy_origin), (Origin::Loaded, Origin::Loaded));
    assert_eq!(ws.sonar.rules.len(), 1);
    let ws = derive::complete(Some(profile(&["cpp:S134"])), None, &kb);
    assert_eq!((ws.sonar_origin, ws.tidy_origin), (Origin::Loaded, Origin::Derived));
}

#[test]
fn test_conflict_reason_uses_the_example_wording() {
    let ws = derive::complete(Some(profile(&["cpp:S787", "cpp:S1708"])), Some(tidy("-*")), &kb());
    let c = ws.conflicts.iter().find(|c| c.pair == "cpp:S787|cpp:S1708").expect("S787/S1708 conflict");
    assert_eq!(c.reason, "conflit, aucun exemple satisfaisant les deux règles n'a été fourni s787-s1708-comment-style");
}

fn rule_xml<'a>(xml: &'a str, key: &str) -> &'a str {
    let at = xml.find(&format!("<key>{key}</key>")).unwrap();
    &xml[at..at + xml[at..].find("</rule>").unwrap()]
}

#[test]
fn test_export_sonar_keeps_everything_the_profile_says() {
    let src = "<profile><name>P</name><language>c</language><rules>\
        <rule><repositoryKey>cpp</repositoryKey><key>S107</key><type>CODE_SMELL</type><priority>INFO</priority><impacts>\
        <impact><softwareQuality>MAINTAINABILITY</softwareQuality><severity>INFO</severity></impact>\
        <impact><softwareQuality>SECURITY</softwareQuality><severity>LOW</severity></impact></impacts><parameters/></rule>\
        <rule><repositoryKey>cpp</repositoryKey><key>mine</key><name>a &lt; b</name><templateKey>S124</templateKey>\
        <priority>BLOCKER</priority><parameters/></rule></rules></profile>";
    let (p, meta) = accord_core::config::read_sonar_full(src).unwrap();
    let ws = derive::complete(Some(p.clone()), Some(tidy("-*")), &kb());
    let out = derive::export_sonar(&ws, "P", &meta, &BTreeMap::new(), &kb());
    assert_eq!(accord_core::config::read_sonar_full(&out).unwrap(), (p, meta.clone()), "{out}");

    // a chosen level wins, and moves the impact of the rule's own quality only
    let levels = BTreeMap::from([("cpp:S107".to_string(), "CRITICAL".to_string())]);
    let out = derive::export_sonar(&ws, "P", &meta, &levels, &kb());
    let r = rule_xml(&out, "S107");
    assert!(r.contains("<priority>CRITICAL</priority>"), "{r}");
    assert!(r.contains("MAINTAINABILITY</softwareQuality><severity>HIGH<") && r.contains("SECURITY</softwareQuality><severity>LOW<"), "{r}");
    assert!(rule_xml(&out, "mine").contains("<priority>BLOCKER</priority>"));
}

#[test]
fn test_export_sonar_default_severity_is_the_one_of_the_rule() {
    let k = kb();
    let ws = derive::complete(None, None, &k);
    let out = xml(&ws, "P");
    let (_, meta) = accord_core::config::read_sonar_full(&out).unwrap();
    for (key, info) in &meta.rules {
        let want = &k.sonar_rules_ui.iter().find(|r| &r.key == key).unwrap().severity;
        assert_eq!(&info.severity, want, "{key}");
    }
}
