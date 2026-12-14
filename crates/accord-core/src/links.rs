//! Every known link between two rules, whatever their side: reviewed mapping, executed cases,
//! linked parameters, aliases, former names, and rules that share a counterpart.
//!
//! A pair that is not listed was not examined; nothing can be concluded from its absence.
use crate::derive::is_sonar;
use crate::Kb;
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkKind {
    /// Executed case that shows a conflict.
    Conflict,
    /// Reviewed as contradictory.
    Contradicts,
    /// Reviewed as equivalent.
    Exact,
    /// Reviewed as overlapping.
    Partial,
    /// A Sonar parameter and a clang-tidy option that set the same thing.
    Param,
    /// Reviewed as being about the same topic.
    Related,
    /// clang-tidy alias of another check.
    Alias,
    /// Former name (`a`) of a rule (`b`).
    Former,
    /// Executed case that shows no conflict.
    Tested,
    /// Deduced: both rules overlap the same rule of the other tool.
    Shared,
    /// Reviewed, and found not to be linked.
    Refused,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Link {
    pub a: String,
    pub b: String,
    pub kind: LinkKind,
    /// Why (reviewer's note, case note, names of the shared counterparts…).
    pub note: String,
    /// Verdict of an executed case, empty otherwise.
    pub verdict: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LinkNode {
    pub key: String,
    pub title: String,
    pub sonar: bool,
    /// Sonar: rule type, or "MISRA C++ 2023"; clang-tidy: module; "Former names" for a retired name.
    pub group: String,
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn group_of_sonar(key: &str, kind: &str) -> String {
    match kind {
        _ if key.starts_with("cpp:M23_") => "MISRA C++ 2023",
        "BUG" => "Bugs",
        "VULNERABILITY" => "Vulnerabilities",
        _ => "Code smells",
    }
    .into()
}

/// All links, sorted by pair then kind.
pub fn links(kb: &Kb) -> Vec<Link> {
    let k = &kb.kb;
    let mut out: Vec<Link> = Vec::new();
    let mut add = |a: &str, b: &str, kind: LinkKind, note: String, verdict: &str| {
        if !a.is_empty() && !b.is_empty() && a != b {
            out.push(Link { a: a.into(), b: b.into(), kind, note, verdict: verdict.into() });
        }
    };

    // clang-tidy checks by Sonar rule and the reverse, confirmed overlaps only
    let mut counterparts: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for m in k["mapping"].as_array().into_iter().flatten() {
        let (a, b) = (s(&m["sonar"]), s(&m["tidy"]));
        if a.is_empty() || b.is_empty() {
            continue; // "no equivalent" rows
        }
        let kind = match (s(&m["status"]), s(&m["relation"])) {
            ("confirmed", "exact") => LinkKind::Exact,
            ("confirmed", "partial") => LinkKind::Partial,
            ("confirmed", "related") => LinkKind::Related,
            ("confirmed", "contradicts") => LinkKind::Contradicts,
            _ => LinkKind::Refused,
        };
        if matches!(kind, LinkKind::Exact | LinkKind::Partial) {
            counterparts.entry(b).or_default().insert(a);
            counterparts.entry(a).or_default().insert(b);
        }
        add(a, b, kind, s(&m["note"]).into(), "");
    }
    for c in k["cases"].as_array().into_iter().flatten() {
        let verdict = s(&c["verdict"]);
        // "exclusive": name of conflict_no_witness in older bundles
        let fights = matches!(verdict, "conflict_no_witness" | "exclusive" | "fix_conflict" | "friction" | "fix_breaks_build");
        let kind = if fights { LinkKind::Conflict } else { LinkKind::Tested };
        add(s(&c["a"]), s(&c["b"]), kind, s(&c["note"]).into(), verdict);
    }
    for p in k["params"]["links"].as_array().into_iter().flatten() {
        let mut note = format!("{} ↔ {}", s(&p["param"]), s(&p["option"]));
        if let Some(o) = p["offset"].as_i64().filter(|o| *o != 0) {
            note.push_str(&format!(" ({o:+})"));
        }
        if !s(&p["condition"]).is_empty() {
            note.push_str(&format!(": {}", s(&p["condition"])));
        }
        add(s(&p["sonar"]), s(&p["tidy"]), LinkKind::Param, note, "");
    }
    for t in &kb.tidy_checks_ui {
        add(&t.name, t.alias_of.as_deref().unwrap_or(""), LinkKind::Alias, String::new(), "");
    }
    for (old, new) in k["sonar_meta"]["renamed"].as_object().into_iter().flatten() {
        add(old, s(new), LinkKind::Former, String::new(), "");
    }
    for (old, new) in k["tidy_removed"].as_object().into_iter().flatten() {
        for n in new.as_array().into_iter().flatten() {
            add(old, s(n), LinkKind::Former, String::new(), "");
        }
    }
    let mut shared: BTreeMap<(&str, &str), Vec<&str>> = BTreeMap::new();
    for (via, rules) in &counterparts {
        let rules: Vec<&str> = rules.iter().copied().collect();
        for (i, a) in rules.iter().enumerate() {
            for b in &rules[i + 1..] {
                shared.entry((a, b)).or_default().push(via);
            }
        }
    }
    for ((a, b), via) in shared {
        add(a, b, LinkKind::Shared, via.join(", "), "");
    }
    out.sort_by(|x, y| (&x.a, &x.b, x.kind).cmp(&(&y.a, &y.b, y.kind)));
    out
}

/// The rules that appear in at least one link.
pub fn nodes(kb: &Kb, links: &[Link]) -> Vec<LinkNode> {
    let sonar: BTreeMap<&str, _> = kb.sonar_rules_ui.iter().map(|r| (r.key.as_str(), r)).collect();
    let tidy: BTreeMap<&str, _> = kb.tidy_checks_ui.iter().map(|t| (t.name.as_str(), t)).collect();
    let keys: BTreeSet<&str> = links.iter().flat_map(|l| [l.a.as_str(), l.b.as_str()]).collect();
    keys.into_iter()
        .map(|key| {
            let (title, group) = match (sonar.get(key), tidy.get(key)) {
                (Some(r), _) => (r.name.clone(), group_of_sonar(key, &r.kind)),
                (_, Some(t)) => (t.summary.replace("``", ""), t.module.clone()),
                _ => (String::new(), "Former names".to_string()),
            };
            LinkNode { key: key.into(), title, sonar: is_sonar(key), group }
        })
        .collect()
}
