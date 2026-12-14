use accord_core::search::{split_rules, Index};
use accord_core::Kb;
use serde::Deserialize;
use std::sync::OnceLock;

#[derive(Deserialize)]
struct Case {
    text: String,
    expected: Vec<String>,
    lang: String,
}

fn cases() -> Vec<Case> {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../../knowledge/i18n/search_eval.json");
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn index() -> &'static Index {
    static I: OnceLock<Index> = OnceLock::new();
    I.get_or_init(|| Index::build(&Kb::embedded()))
}

struct Stats {
    n: usize,
    top1: usize,
    top3: usize,
    none_n: usize,
    none_faible: usize,
    forte_wrong: usize,
}

fn run(verbose: bool) -> Stats {
    let idx = index();
    let mut s = Stats { n: 0, top1: 0, top3: 0, none_n: 0, none_faible: 0, forte_wrong: 0 };
    for c in cases() {
        let hits = idx.query(&c.text, 3);
        if c.expected.is_empty() {
            s.none_n += 1;
            let faible = hits.first().map_or(true, |h| h.confidence == "faible");
            s.none_faible += faible as usize;
            if verbose {
                let h = hits.first();
                println!(
                    "NONE [{}] {} -> {:?}",
                    c.lang,
                    c.text,
                    h.map(|h| (h.key.clone(), (h.score * 100.0).round() / 100.0, h.confidence.clone()))
                );
            }
            continue;
        }
        s.n += 1;
        let ok1 = hits.first().is_some_and(|h| c.expected.contains(&h.key));
        let ok3 = hits.iter().any(|h| c.expected.contains(&h.key));
        s.top1 += ok1 as usize;
        s.top3 += ok3 as usize;
        if hits.first().is_some_and(|h| h.confidence == "forte") && !ok1 {
            s.forte_wrong += 1;
        }
        if verbose {
            let line: Vec<String> =
                hits.iter().map(|h| format!("{}:{:.2}:{}", h.key, h.score, &h.confidence[..2])).collect();
            println!("{} [{}] {} | exp {:?} | {}", if ok1 { "OK " } else if ok3 { "ok3" } else { "MISS" }, c.lang, c.text, c.expected, line.join(" "));
        }
    }
    s
}

#[test]
fn test_eval_top3() {
    let s = run(std::env::var("SEARCH_VERBOSE").is_ok());
    println!(
        "top1 {}/{} top3 {}/{} no-equivalent faible {}/{} forte-but-wrong {}",
        s.top1, s.n, s.top3, s.n, s.none_faible, s.none_n, s.forte_wrong
    );
    assert!(s.top3 as f64 / s.n as f64 >= 0.75, "top-3 below 0.75: {}/{}", s.top3, s.n);
    assert!(s.top1 as f64 / s.n as f64 >= 0.85, "top-1 below 0.85: {}/{}", s.top1, s.n);
    assert!(s.none_faible as f64 / s.none_n as f64 >= 0.8, "no-equivalent not faible: {}/{}", s.none_faible, s.none_n);
    assert!(s.forte_wrong <= 1, "too many confident wrong answers: {}", s.forte_wrong);
}

#[test]
fn test_confidence_is_calibrated() {
    let idx = index();
    let strong = idx.query("Les noms de classes doivent respecter une convention de nommage", 1);
    assert_eq!(strong[0].key, "cpp:S101");
    assert_eq!(strong[0].confidence, "forte");
    assert!(strong[0].score > 0.55 && strong[0].score <= 1.0);
    let none = idx.query("Les messages de commit suivent Conventional Commits", 3);
    assert!(none.iter().all(|h| h.confidence == "faible"), "{none:?}");
    assert!(idx.query("", 3).is_empty());
    assert!(idx.query("le la les de", 3).is_empty());
}

#[test]
fn test_accents_and_language_are_irrelevant() {
    let idx = index();
    let a = idx.query("complexité cognitive", 1);
    let b = idx.query("COMPLEXITE COGNITIVE", 1);
    let c = idx.query("cognitive complexity", 1);
    assert_eq!(a[0].key, "cpp:S3776");
    assert_eq!(b[0].key, "cpp:S3776");
    assert_eq!(c[0].key, "cpp:S3776");
    assert!(!a[0].matched_terms.is_empty());
}

#[test]
fn test_hit_carries_display_fields_and_deprecated_last() {
    let idx = index();
    let hits = idx.query("nested code blocks", 695);
    assert!(hits.iter().any(|h| h.deprecated));
    let first_dep = hits.iter().position(|h| h.deprecated).unwrap();
    assert!(hits[first_dep..].iter().all(|h| h.deprecated));
    assert_ne!(hits[0].confidence, "");
    assert!(!hits[0].name.is_empty() && !hits[0].title_fr.is_empty());
    assert!(hits.iter().filter(|h| h.deprecated).all(|h| h.confidence != "forte"));
    for h in &hits {
        assert!((0.0..=1.0).contains(&h.score));
    }
}

#[test]
fn test_split_numbered_and_bullets() {
    assert_eq!(
        split_rules("1. Pas de goto\n2) Toujours des accolades"),
        vec!["Pas de goto", "Toujours des accolades"]
    );
    assert_eq!(
        split_rules("- no goto\n* no globals\n• braces\n\n[ ] [[nodiscard]] everywhere\n3. 2 espaces d'indentation"),
        vec!["no goto", "no globals", "braces", "[[nodiscard]] everywhere", "2 espaces d'indentation"]
    );
    assert_eq!(split_rules("Règles :\n- a b\n- c d"), vec!["a b", "c d"]);
    assert_eq!(split_rules("- une règle\n  qui continue\n- autre"), vec!["une règle qui continue", "autre"]);
    assert_eq!(split_rules("  a\n  b"), vec!["a", "b"]);
    assert!(split_rules(" \n\n").is_empty());
}

#[test]
fn test_ties_prefer_plain_sonar_rule() {
    let idx = index();
    let hits = idx.query("pas de goto", 8);
    assert_eq!(hits[0].key, "cpp:S907", "{hits:?}");
    // an explicit empty profile removes the profile preference but keeps the other tie-breaks
    let empty = std::collections::BTreeSet::new();
    assert!(!idx.query_in("pas de goto", 8, Some(&empty)).is_empty());
}

/// Imported tables: searching with every column must stay close to searching with the rule text alone.
#[test]
fn test_rows_with_every_column_stay_close_to_the_text_alone() {
    const CAT: [&str; 5] = ["Naming", "Memory", "Style", "Sécurité", "Performance"];
    const SEV: [&str; 4] = ["High", "Medium", "Low", "Bloquant"];
    const WHO: [&str; 3] = ["Alice Martin", "Bob Durand", "Équipe architecture"];
    const A: [&str; 5] = ["Uncontrolled changes here", "Audits showed this pattern", "La relecture du module", "Our client reported that it", "Une erreur en production"];
    const B: [&str; 5] = ["increases maintenance cost", "rend le code difficile à comprendre", "caused a crash on the embedded target", "is hard to test", "complique le portage vers une autre plateforme"];
    let mut cases: Vec<(String, Vec<String>)> = Vec::new();
    for f in ["search_eval", "search_holdout"] {
        let p = format!("{}/../../knowledge/i18n/{f}.json", env!("CARGO_MANIFEST_DIR"));
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
        for c in v.as_array().unwrap() {
            let expected = c["expected"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
            cases.push((c["text"].as_str().unwrap().to_string(), expected));
        }
    }
    let noisy: Vec<Vec<String>> = cases
        .iter()
        .enumerate()
        .map(|(i, (t, _))| {
            let why = format!("{} {}.", A[i % 5], B[i / 5 % 5]);
            [&format!("CPP-{:03}", i + 1), t.as_str(), CAT[i % 5], SEV[i % 4], WHO[i % 3], "2024-03-12", &why].map(String::from).to_vec()
        })
        .collect();
    let alone: Vec<Vec<String>> = cases.iter().map(|c| vec![c.0.clone()]).collect();
    let idx = accord_core::search::Index::build(&accord_core::Kb::embedded());
    // (expected rule first, among the first three, confidence "forte")
    let score = |rows: &[Vec<String>]| {
        let mut r = (0i32, 0i32, 0i32);
        for (hits, (_, expected)) in idx.query_rows(rows, 3).iter().zip(&cases).filter(|(_, c)| !c.1.is_empty()) {
            r.0 += hits.first().is_some_and(|h| expected.contains(&h.key)) as i32;
            r.1 += hits.iter().any(|h| expected.contains(&h.key)) as i32;
            r.2 += hits.first().is_some_and(|h| h.confidence == "forte") as i32;
        }
        r
    };
    let (text, all) = (score(&alone), score(&noisy));
    println!("text alone {text:?}, every column {all:?}");
    assert!(all.0 >= text.0 - 4 && all.1 >= text.1 - 2 && all.2 >= text.2 - 8, "text {text:?} all {all:?}");
}

#[test]
fn test_rows_edge_cases() {
    let idx = accord_core::search::Index::build(&accord_core::Kb::embedded());
    let rows = |r: &[&[&str]]| r.iter().map(|r| r.iter().map(|c| c.to_string()).collect::<Vec<_>>()).collect::<Vec<_>>();
    assert!(idx.query_rows(&[], 3).is_empty());
    assert_eq!(idx.query_rows(&rows(&[&[], &["", " "]]), 3).iter().map(Vec::len).sum::<usize>(), 0);
    // identical rows still get their proposals
    let same = idx.query_rows(&rows(&[&["no goto", "Style"], &["no goto", "Style"], &["no goto"]]), 8);
    assert!(same.iter().all(|h| h.iter().any(|h| h.key == "cpp:S907")));
    // rules that tie keep the order of the plain search (cpp:S907 before its MISRA twin)
    let tie = idx.query_rows(&rows(&[&["Ne pas utiliser goto", "Rend le flot difficile à suivre ; vu en audit"]]), 3);
    assert_eq!(tie[0][0].key, "cpp:S907");
}
