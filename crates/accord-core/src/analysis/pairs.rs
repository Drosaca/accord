//! Duplicates, overlaps, gated pairs and alias-unexamined pairs (port of the mapping loop of
//! analyze.py), plus the clang-tidy `Checks` glob engine they rest on.
use super::effective::{is_sonar, pystr, split_option, Effective};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

// ---------------------------------------------------------------------------------------------
// Values (configgen.values_equal, params.num / situations / checked_kind)
// ---------------------------------------------------------------------------------------------

fn tokens(v: &str) -> BTreeSet<String> {
    v.split(';').map(str::trim).filter(|t| !t.is_empty()).map(String::from).collect()
}

fn parse_bool(v: &str, word_only: bool) -> Option<bool> {
    let s = v.trim().to_lowercase();
    match s.as_str() {
        "true" | "yes" | "on" => return Some(true),
        "false" | "no" | "off" => return Some(false),
        _ => {}
    }
    if !word_only {
        let d = s.strip_prefix(['+', '-']).unwrap_or(&s);
        if !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()) {
            return Some(d.bytes().any(|b| b != b'0'));
        }
    }
    None
}

/// Booleans by meaning, lists by token set, everything else exactly.
pub fn values_equal(want: &str, have: &str) -> bool {
    let (w, h) = (want.trim(), have.trim());
    if w == h {
        return true;
    }
    if let (Some(bw), Some(bh)) = (parse_bool(w, true), parse_bool(h, false)) {
        return bw == bh;
    }
    if w.contains(';') || h.contains(';') {
        return tokens(w) == tokens(h);
    }
    false
}

fn is_set(want: &Value) -> bool {
    pystr(want).trim().to_lowercase() == "set"
}

fn requirement_met(want: &Value, have: Option<&str>, inert: Option<&str>) -> bool {
    let have = match have {
        None => return false,
        Some(h) => h,
    };
    if is_set(want) {
        if matches!(have.trim().to_lowercase().as_str(), "" | "none") {
            return false;
        }
        return inert.map_or(true, |i| have.trim() != i.trim());
    }
    values_equal(&pystr(want), have)
}

fn unset(v: &Option<String>) -> bool {
    v.as_deref().map_or(true, |s| matches!(s.trim().to_lowercase().as_str(), "" | "none"))
}

const NO_CONSTRAINT: &str = "aNy_CasE";

fn kind_set(get: &dyn Fn(&str) -> Option<String>, kind: &str) -> bool {
    ["Case", "Prefix", "Suffix", "IgnoredRegexp", "HungarianPrefix"].iter().any(|p| !unset(&get(&format!("{kind}{p}"))))
}

fn kinds_of(sit: &Value) -> Vec<String> {
    sit.get("kinds").and_then(Value::as_array).map_or_else(Vec::new, |a| a.iter().map(pystr).collect())
}

/// Kind clang-tidy applies to the situation when it checks names there, else None.
fn checked_kind(sit: &Value, get: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let kind = kinds_of(sit).into_iter().find(|k| kind_set(get, k))?;
    let case = get(&format!("{kind}Case"));
    let hungarian = get(&format!("{kind}HungarianPrefix"));
    let checks = (!unset(&case) && case.as_deref().unwrap_or("").trim() != NO_CONSTRAINT)
        || !unset(&get(&format!("{kind}Prefix")))
        || !unset(&get(&format!("{kind}Suffix")))
        || (!unset(&hungarian) && hungarian.as_deref().unwrap_or("").trim().to_lowercase() != "off");
    checks.then_some(kind)
}

fn situations(link: &Value) -> Vec<Value> {
    match link.get("situations").and_then(Value::as_array) {
        Some(a) if !a.is_empty() => a.clone(),
        _ => link
            .get("kinds")
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |a| a.iter().map(|k| json!({"id": k, "label": k, "kinds": [k]})).collect()),
    }
}

/// Does one entry of a bugprone-unused-return-value style list match the function `name`?
fn listed(entries: &str, name: &str) -> bool {
    for e in entries.split(';') {
        let e = e.trim();
        if e.is_empty() {
            continue;
        }
        let target = if e.contains("::") { name } else { name.rsplit("::").next().unwrap_or(name) };
        if let Ok(rx) = Regex::new(e) {
            if rx.is_match(target) {
                return true;
            }
        }
    }
    false
}

// ---------------------------------------------------------------------------------------------
// Measures (analyze._measure)
// ---------------------------------------------------------------------------------------------

const MEASURE: [&str; 9] = [
    "sonar_own", "tidy_on_sonar_nc", "tidy_on_sonar_nc_rate", "sonar_on_tidy_tests", "sonar_on_tidy_tests_rate",
    "counter_examples", "sample", "excluded", "param_cases",
];

fn as_int(v: &Value) -> Option<i64> {
    if v.is_i64() || v.is_u64() {
        v.as_i64()
    } else {
        None
    }
}

/// Minimum sample size the validation stage defines (summary integer whose key names a minimum sample).
pub fn min_sample(summary: &Value) -> Option<i64> {
    summary.as_object()?.iter().find_map(|(k, v)| {
        let ok = k.contains("min") && (k.contains("sample") || k.contains("exempl") || k.contains("chantillon"));
        as_int(v).filter(|_| ok)
    })
}

fn denominator(frac: &Value) -> Option<i64> {
    let s = match frac {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => pystr(other),
    };
    let rx = Regex::new(r"^\s*\d+\s*/\s*(\d+)\s*$").unwrap();
    rx.captures(&s).and_then(|c| c[1].parse().ok())
}

fn sizes(row: &Value) -> Vec<i64> {
    match row.get("sample") {
        Some(Value::Object(o)) => o.iter().filter(|(k, _)| *k != "min").filter_map(|(_, v)| as_int(v)).collect(),
        Some(v) if as_int(v).is_some() => vec![as_int(v).unwrap()],
        _ => [denominator(&row["tidy_on_sonar_nc"]), denominator(&row["sonar_on_tidy_tests"])].into_iter().flatten().collect(),
    }
}

fn measure(row: Option<&Value>, minimum: Option<i64>) -> Option<Value> {
    let row = row?.as_object().filter(|o| !o.is_empty())?;
    let rowv = Value::Object(row.clone());
    let mut out = Map::new();
    for k in MEASURE {
        match row.get(k) {
            None | Some(Value::Null) => {}
            Some(Value::Array(a)) if a.is_empty() => {}
            Some(v) => {
                out.insert(k.to_string(), v.clone());
            }
        }
    }
    let own = row.get("sample").and_then(|s| s.get("min")).and_then(as_int);
    let minimum = own.or(minimum);
    let sz = sizes(&rowv);
    if let (Some(min), Some(m)) = (sz.iter().min(), minimum) {
        if *min < m {
            out.insert("small_sample".into(), json!({"min": m, "n": min}));
        }
    }
    Some(Value::Object(out))
}

// ---------------------------------------------------------------------------------------------
// Pairs
// ---------------------------------------------------------------------------------------------

pub struct PairInput<'a> {
    pub kb: &'a Value,
    pub eff: &'a Effective<'a>,
    pub pairable: &'a BTreeSet<String>,
    pub tidy_set: &'a BTreeSet<String>,
    /// primary check -> enabled reporting names, the primary itself first
    pub names_of: &'a BTreeMap<String, Vec<String>>,
}

#[derive(Default)]
pub struct PairRows {
    pub duplicates: Vec<Value>,
    pub overlaps: Vec<Value>,
    pub gated: Vec<Value>,
    pub alias_unexamined: Vec<Value>,
}

/// "inert" defaults: a measured default that leaves the check silent, valid only for the default it
/// was measured on.
fn inert(kb: &Value) -> BTreeMap<String, String> {
    let facts = kb.pointer("/params/inert_defaults").and_then(Value::as_object);
    let dumped = kb.get("tidy_defaults").and_then(Value::as_object);
    let mut out = BTreeMap::new();
    for (k, v) in facts.into_iter().flatten() {
        if let Some(d) = v.get("default") {
            if dumped.map_or(true, |m| m.get(k).map_or(true, |x| x == d)) {
                out.insert(k.clone(), pystr(d));
            }
        }
    }
    out
}

pub fn naming_links(kb: &Value) -> BTreeMap<(String, String), &Value> {
    let mut out = BTreeMap::new();
    for l in kb.pointer("/params/links").and_then(Value::as_array).into_iter().flatten() {
        if l.get("type").and_then(Value::as_str) == Some("naming") {
            let s = |k: &str| l.get(k).map(pystr).unwrap_or_default();
            out.insert((s("sonar"), s("tidy")), l);
        }
    }
    out
}

fn sstr<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// (met, details) of review row `m` for the enabled name `n` of the primary check `t`.
fn requirement(inp: &PairInput, m: &Value, t: &str, n: &str) -> (bool, Map<String, Value>) {
    let eff = inp.eff;
    let kb = inp.kb;
    let sonar = sstr(m, "sonar");
    let chosen: BTreeMap<String, String> = [(t.to_string(), n.to_string())].into();
    let get = |k: &str| eff.get(&chosen, k);
    let mut out = Map::new();
    if let Some(link) = naming_links(kb).get(&(sonar.to_string(), t.to_string())) {
        let sits = situations(link);
        let tget = |o: &str| eff.tidy(n, o);
        let on: Vec<bool> = sits.iter().map(|x| checked_kind(x, &tget).is_some()).collect();
        if on.iter().any(|b| *b) {
            let off: Vec<Value> = sits.iter().zip(&on).filter(|(_, b)| !**b).map(|(x, _)| x["label"].clone()).collect();
            if !off.is_empty() {
                out.insert("unchecked_situations".into(), Value::Array(off));
            }
            return (true, out);
        }
        let mut kinds: Vec<String> = Vec::new();
        for x in &sits {
            for k in kinds_of(x) {
                if !kinds.contains(&k) {
                    kinds.push(k);
                }
            }
        }
        let tidy = sstr(link, "tidy");
        let any: Vec<Value> = kinds.iter().map(|k| json!({format!("{tidy}.{k}Case"): "set"})).collect();
        out.insert("requires_any".into(), Value::Array(any));
        out.insert("values".into(), json!({}));
        return (false, out);
    }
    let content: BTreeMap<String, &Value> = kb
        .pointer("/params/requires_content")
        .and_then(Value::as_object)
        .map_or_else(BTreeMap::new, |o| o.iter().filter(|(_, v)| v.is_object()).map(|(k, v)| (k.clone(), v)).collect());
    let hint_of = |k: &str| content.get(&format!("{sonar}|{k}")).copied().filter(|h| h.as_object().map_or(false, |o| !o.is_empty()));
    let functions = |h: &Value| -> Vec<String> { h.get("functions").and_then(Value::as_array).map_or_else(Vec::new, |a| a.iter().map(pystr).collect()) };
    let inert = inert(kb);
    let met = |k: &str, w: &Value| -> bool {
        if let Some(h) = hint_of(k) {
            if is_set(w) {
                let have = get(k);
                return have.map_or(false, |hv| functions(h).iter().any(|f| listed(&hv, f)));
            }
        }
        requirement_met(w, get(k).as_deref(), inert.get(k).map(String::as_str))
    };
    let req: BTreeMap<String, Value> = m.get("requires").and_then(Value::as_object).map_or_else(BTreeMap::new, |o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
    let alts: Vec<Map<String, Value>> = m
        .get("requires_any")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |a| a.iter().filter_map(Value::as_object).filter(|o| !o.is_empty()).cloned().collect());
    let missing: BTreeMap<&String, &Value> = req.iter().filter(|(k, w)| !met(k, w)).collect();
    let chosen_alt = alts.iter().find(|x| x.iter().all(|(k, w)| met(k, w)));
    if !missing.is_empty() || (!alts.is_empty() && chosen_alt.is_none()) {
        if !missing.is_empty() {
            out.insert("requires".into(), Value::Object(missing.iter().map(|(k, v)| ((*k).clone(), (*v).clone())).collect()));
        }
        if !alts.is_empty() && chosen_alt.is_none() {
            out.insert("requires_any".into(), Value::Array(alts.iter().cloned().map(Value::Object).collect()));
        }
        let mut keys: Vec<String> = missing.keys().map(|k| (*k).clone()).collect();
        if chosen_alt.is_none() {
            keys.extend(alts.iter().flat_map(|x| x.keys().cloned()));
        }
        out.insert("values".into(), Value::Object(keys.iter().map(|k| (k.clone(), get(k).map_or(Value::Null, Value::String))).collect()));
        let tdef = kb.get("tidy_defaults").and_then(Value::as_object);
        out.insert(
            "defaults".into(),
            Value::Object(
                keys.iter()
                    .filter(|k| !is_sonar(k.split('.').next().unwrap_or("")))
                    .map(|k| {
                        let opt = split_option(k, eff.catalog).1;
                        (k.clone(), tdef.and_then(|d| d.get(&format!("{n}.{opt}"))).cloned().unwrap_or(Value::Null))
                    })
                    .collect(),
            ),
        );
        let hints: Map<String, Value> = keys.iter().filter_map(|k| hint_of(k).map(|h| (k.clone(), h.clone()))).collect();
        if !hints.is_empty() {
            out.insert("content".into(), Value::Object(hints));
        }
        return (false, out);
    }
    // met through "set": the value exists; its content is not compared unless a content fact names functions
    let mut used: Vec<(&String, &Value)> = req.iter().collect();
    if let Some(c) = chosen_alt {
        used.extend(c.iter());
    }
    let loose: BTreeSet<&String> = used.iter().filter(|(k, w)| is_set(w) && !content.contains_key(&format!("{sonar}|{k}"))).map(|(k, _)| *k).collect();
    if !loose.is_empty() {
        out.insert("unverified".into(), json!(loose));
    }
    let mut lacking = Map::new();
    for (k, w) in &used {
        if let Some(h) = hint_of(k) {
            if is_set(w) {
                let have = get(k).unwrap_or_default();
                let miss: Vec<String> = functions(h).into_iter().filter(|f| !listed(&have, f)).collect();
                if !miss.is_empty() {
                    lacking.insert((*k).clone(), json!(miss));
                }
            }
        }
    }
    if !lacking.is_empty() {
        out.insert("lacking".into(), Value::Object(lacking));
    }
    (true, out)
}

/// Judge each confirmed exact/partial mapping row on the name the user enabled, with its effective
/// options: duplicates, overlaps, gated (an option missing), alias-unexamined (alias with other defaults).
pub fn compute(inp: &PairInput) -> PairRows {
    let kb = inp.kb;
    let eff = inp.eff;
    let validation = kb.get("validation").and_then(Value::as_object);
    let vrows = kb.get("validation_rows").and_then(Value::as_object);
    let minimum = min_sample(&kb["validation_summary"]);
    let mut mapping: Vec<&Value> = kb.get("mapping").and_then(Value::as_array).map_or_else(Vec::new, |a| a.iter().collect());
    mapping.sort_by(|a, b| (sstr(a, "sonar"), sstr(a, "tidy")).cmp(&(sstr(b, "sonar"), sstr(b, "tidy"))));
    let mut rows = PairRows::default();
    for m in mapping {
        let t = if sstr(m, "tidy").is_empty() { String::new() } else { eff.canon(sstr(m, "tidy")) };
        let rel = sstr(m, "relation");
        if sstr(m, "status") != "confirmed" || t.is_empty() || !matches!(rel, "exact" | "partial") || !inp.pairable.contains(sstr(m, "sonar")) || !inp.tidy_set.contains(&t) {
            continue;
        }
        let mut best: Option<(u8, String, Map<String, Value>)> = None;
        for n in &inp.names_of[&t] {
            let own = eff.own_defaults(n);
            let cand = if !own.is_empty() {
                let mut x = Map::new();
                x.insert("own_defaults".into(), json!(own));
                (2, n.clone(), x)
            } else {
                let (ok, extra) = requirement(inp, m, &t, n);
                (if ok { 0 } else { 1 }, n.clone(), extra)
            };
            if best.as_ref().map_or(true, |b| cand.0 < b.0) {
                best = Some(cand);
            }
        }
        let (rank, n, extra) = best.expect("an enabled primary check has a name");
        let vkey = format!("{}|{}", sstr(m, "sonar"), t);
        let mut row = Map::new();
        row.insert("a".into(), json!(sstr(m, "sonar")));
        row.insert("b".into(), json!(n));
        row.insert("relation".into(), json!(rel));
        row.insert("note".into(), m.get("note").cloned().unwrap_or_else(|| json!("")));
        row.insert("execution".into(), validation.and_then(|v| v.get(&vkey)).cloned().unwrap_or(Value::Null));
        row.extend(extra);
        if let Some(ms) = measure(vrows.and_then(|v| v.get(&vkey)), minimum) {
            if ms.as_object().map_or(false, |o| !o.is_empty()) {
                row.insert("measure".into(), ms);
            }
        }
        let row = Value::Object(row);
        match rank {
            2 => rows.alias_unexamined.push(row),
            1 => rows.gated.push(row),
            _ if rel == "exact" => rows.duplicates.push(row),
            _ => rows.overlaps.push(row),
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_values_equal() {
        assert!(values_equal("true", "1"));
        assert!(values_equal("a;b", "b; a"));
        assert!(!values_equal("camelBack", "CamelCase"));
    }

    #[test]
    fn test_requirement_met_set_and_inert() {
        let set = json!("set");
        assert!(requirement_met(&set, Some("x"), None));
        assert!(!requirement_met(&set, Some("none"), None));
        assert!(!requirement_met(&set, Some("0"), Some("0")));
        assert!(!requirement_met(&json!("true"), None, None));
    }
}
