use accord_core::links::{links, nodes, LinkKind};
use accord_core::Kb;
use std::collections::BTreeSet;

#[test]
fn test_every_kind_is_found_on_the_right_side() {
    let kb = Kb::embedded();
    let all = links(&kb);
    let sonar = |k: &str| k.contains(':');
    let count = |kind: LinkKind| all.iter().filter(|l| l.kind == kind).count();
    let raw = kb.kb["mapping"].as_array().unwrap();
    let rows = |rel: &str| raw.iter().filter(|m| m["relation"] == rel && m["status"] == "confirmed" && m["tidy"].is_string()).count();
    assert_eq!((count(LinkKind::Exact), count(LinkKind::Partial)), (rows("exact"), rows("partial")));
    assert_eq!((count(LinkKind::Related), count(LinkKind::Contradicts)), (rows("related"), rows("contradicts")));
    assert_eq!(count(LinkKind::Conflict) + count(LinkKind::Tested), kb.kb["cases"].as_array().unwrap().len());
    assert_eq!(count(LinkKind::Alias), kb.tidy_checks_ui.iter().filter(|t| t.alias_of.is_some()).count());
    assert!(count(LinkKind::Param) > 0 && count(LinkKind::Former) > 0 && count(LinkKind::Refused) > 0);
    for l in &all {
        match l.kind {
            LinkKind::Alias | LinkKind::Former | LinkKind::Shared => assert_eq!(sonar(&l.a), sonar(&l.b), "{l:?}"),
            LinkKind::Conflict | LinkKind::Tested => {}
            _ => assert!(sonar(&l.a) && !sonar(&l.b), "{l:?}"),
        }
    }
    // known Sonar / Sonar conflict
    assert!(all.iter().any(|l| l.kind == LinkKind::Conflict && l.a == "cpp:S787" && l.b == "cpp:S1708" && !l.note.is_empty()));
}

#[test]
fn test_shared_counterparts_come_from_confirmed_overlaps() {
    let kb = Kb::embedded();
    let all = links(&kb);
    let overlap: BTreeSet<(&str, &str)> =
        all.iter().filter(|l| matches!(l.kind, LinkKind::Exact | LinkKind::Partial)).map(|l| (l.a.as_str(), l.b.as_str())).collect();
    for l in all.iter().filter(|l| l.kind == LinkKind::Shared) {
        for via in l.note.split(", ") {
            for x in [l.a.as_str(), l.b.as_str()] {
                assert!(overlap.contains(&(x, via)) || overlap.contains(&(via, x)), "{l:?}");
            }
        }
    }
}

#[test]
fn test_nodes_cover_the_links() {
    let kb = Kb::embedded();
    let all = links(&kb);
    let n = nodes(&kb, &all);
    let keys: BTreeSet<&str> = n.iter().map(|n| n.key.as_str()).collect();
    assert_eq!(keys.len(), n.len());
    assert!(all.iter().all(|l| keys.contains(l.a.as_str()) && keys.contains(l.b.as_str())));
    let get = |k: &str| n.iter().find(|n| n.key == k).unwrap();
    assert_eq!(get("hicpp-avoid-goto").group, "Former names");
    assert_eq!(get("cppcoreguidelines-avoid-goto").group, "cppcoreguidelines");
    assert!(get("cpp:S907").sonar && !get("cpp:S907").title.is_empty());
}
