use accord_core::search::Index;
use accord_core::Kb;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Case {
    text: String,
    expected: Vec<String>,
    lang: String,
}

#[test]
fn test_holdout_report() {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../../knowledge/i18n/search_holdout.json");
    let cases: Vec<Case> = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    assert_eq!(cases.len(), 50);
    let kb = Kb::embedded();
    for c in &cases {
        for k in &c.expected {
            assert!(kb.sonar_rules_ui.iter().any(|r| &r.key == k), "unknown key {k}");
        }
    }
    let idx = Index::build(&kb);
    let (mut n, mut t1, mut t3, mut forte_wrong) = (0, 0, 0, 0);
    let mut conf: BTreeMap<String, [usize; 2]> = BTreeMap::new(); // [right, wrong]
    let (mut none_n, mut none_by) = (0, BTreeMap::<String, usize>::new());
    println!("{:<5}{:<4}{:<8}{}", "res", "lang", "conf", "text | expected | returned top3");
    for c in &cases {
        let hits = idx.query(&c.text, 3);
        let line: Vec<String> = hits.iter().map(|h| format!("{}:{:.2}:{}", h.key, h.score, h.confidence)).collect();
        if c.expected.is_empty() {
            none_n += 1;
            let cf = hits.first().map_or("aucune".to_string(), |h| h.confidence.clone());
            *none_by.entry(cf.clone()).or_default() += 1;
            println!("NONE {:<4}{:<8}{} | {}", c.lang, cf, c.text, line.join(" "));
            continue;
        }
        n += 1;
        let ok1 = hits.first().is_some_and(|h| c.expected.contains(&h.key));
        let ok3 = hits.iter().any(|h| c.expected.contains(&h.key));
        t1 += ok1 as usize;
        t3 += ok3 as usize;
        let cf = hits.first().map_or("aucune".to_string(), |h| h.confidence.clone());
        conf.entry(cf.clone()).or_default()[if ok1 { 0 } else { 1 }] += 1;
        if cf == "forte" && !ok1 {
            forte_wrong += 1;
        }
        println!(
            "{:<5}{:<4}{:<8}{} | {:?} | {}",
            if ok1 { "OK" } else if ok3 { "ok3" } else { "MISS" },
            c.lang, cf, c.text, c.expected, line.join(" ")
        );
    }
    println!("\ntop1 {t1}/{n} top3 {t3}/{n} forte-but-wrong {forte_wrong}");
    for (k, v) in &conf {
        println!("confidence {k}: right {} wrong {}", v[0], v[1]);
    }
    println!("no-equivalent {none_n}: top-1 confidence {none_by:?}");
}
