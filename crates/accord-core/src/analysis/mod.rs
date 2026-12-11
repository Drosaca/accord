//! Analysis of a Sonar profile and a `.clang-tidy` against the knowledge base: port of
//! `rulemap.analyze.analyze` (the `conflicts` and `params` sections come from sibling modules).
pub mod conflicts;
pub mod effective;
pub mod pairs;
pub mod params;

use crate::config::{self, SonarMeta, TidyMeta};
use crate::{Ctx, Enabled, Kb, SonarProfile, TidyConfig};
use effective::{is_sonar, kb_map, option_owner, pystr, Effective};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Full analysis: same JSON as the Python `analyze` on the same bundle and inputs.
pub fn analyze(sonar: &SonarProfile, tidy: &TidyConfig, kb: &Kb) -> Value {
    let tmeta = TidyMeta { checks_present: !tidy.checks.is_empty(), inherit_error: None };
    analyze_full(sonar, &SonarMeta::default(), tidy, &tmeta, kb)
}

/// `analyze` with what the readers know beyond the profile and the config (`read_sonar_full`,
/// `read_tidy_full`): template rules, duplicated rules, parent profile, absent Checks, InheritParentConfig error.
pub fn analyze_full(sonar: &SonarProfile, smeta: &SonarMeta, tidy: &TidyConfig, tmeta: &TidyMeta, kb: &Kb) -> Value {
    build(sonar, smeta, tidy, tmeta, kb, &conflicts::section, &params::section)
}

type Section<'a> = &'a dyn Fn(&Ctx) -> Value;

fn arr(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn vstr<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

// ---------------------------------------------------------------------------------------------
// difflib.get_close_matches (n=1, cutoff=0.75) and option-name words
// ---------------------------------------------------------------------------------------------

fn longest_match(a: &[char], b2j: &BTreeMap<char, Vec<usize>>, alo: usize, ahi: usize, blo: usize, bhi: usize) -> (usize, usize, usize) {
    let (mut besti, mut bestj, mut bestsize) = (alo, blo, 0);
    let mut j2len: BTreeMap<usize, usize> = BTreeMap::new();
    for i in alo..ahi {
        let mut newj2len = BTreeMap::new();
        for &j in b2j.get(&a[i]).map_or(&[][..], Vec::as_slice) {
            if j < blo {
                continue;
            }
            if j >= bhi {
                break;
            }
            let k = if j > 0 { j2len.get(&(j - 1)).copied().unwrap_or(0) } else { 0 } + 1;
            newj2len.insert(j, k);
            if k > bestsize {
                besti = i + 1 - k;
                bestj = j + 1 - k;
                bestsize = k;
            }
        }
        j2len = newj2len;
    }
    (besti, bestj, bestsize)
}

/// SequenceMatcher(None, a, b).ratio() (no junk heuristics: names are short).
fn ratio(a: &[char], b: &[char]) -> f64 {
    let mut b2j: BTreeMap<char, Vec<usize>> = BTreeMap::new();
    for (j, c) in b.iter().enumerate() {
        b2j.entry(*c).or_default().push(j);
    }
    let mut matched = 0;
    let mut queue = vec![(0, a.len(), 0, b.len())];
    while let Some((alo, ahi, blo, bhi)) = queue.pop() {
        let (i, j, k) = longest_match(a, &b2j, alo, ahi, blo, bhi);
        if k > 0 {
            matched += k;
            if alo < i && blo < j {
                queue.push((alo, i, blo, j));
            }
            if i + k < ahi && j + k < bhi {
                queue.push((i + k, ahi, j + k, bhi));
            }
        }
    }
    let total = a.len() + b.len();
    if total == 0 {
        1.0
    } else {
        2.0 * matched as f64 / total as f64
    }
}

fn close_match(word: &str, options: &[String]) -> Option<String> {
    let w: Vec<char> = word.chars().collect();
    let mut best: Option<(f64, &String)> = None;
    for x in options {
        let r = ratio(&x.chars().collect::<Vec<_>>(), &w);
        if r >= 0.75 && best.map_or(true, |(bs, bx)| r > bs || (r == bs && x > bx)) {
            best = Some((r, x));
        }
    }
    best.map(|(_, x)| x.clone())
}

/// sorted(re.findall(r"[A-Z]+(?![a-z])|[A-Z]?[a-z0-9]+", name))
fn words(name: &str) -> Vec<String> {
    let c: Vec<char> = name.chars().collect();
    let low = |ch: char| ch.is_ascii_lowercase();
    let low_digit = |ch: char| ch.is_ascii_lowercase() || ch.is_ascii_digit();
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let mut end = None;
        if c[i].is_ascii_uppercase() {
            let mut n = 0;
            while i + n < c.len() && c[i + n].is_ascii_uppercase() {
                n += 1;
            }
            if !(i + n < c.len() && low(c[i + n])) {
                end = Some(i + n);
            } else if n >= 2 {
                end = Some(i + n - 1);
            } else if i + 1 < c.len() && low_digit(c[i + 1]) {
                let mut e = i + 1;
                while e < c.len() && low_digit(c[e]) {
                    e += 1;
                }
                end = Some(e);
            }
        } else if low_digit(c[i]) {
            let mut e = i;
            while e < c.len() && low_digit(c[e]) {
                e += 1;
            }
            end = Some(e);
        }
        match end {
            Some(e) => {
                out.push(c[i..e].iter().collect::<String>());
                i = e;
            }
            None => i += 1,
        }
    }
    out.sort();
    out
}

fn closest(local: &str, options: &[String]) -> Option<String> {
    let w = words(local);
    options.iter().find(|o| *o != local && words(o) == w).cloned().or_else(|| close_match(local, options))
}

// ---------------------------------------------------------------------------------------------
// unknown entries and their French reasons
// ---------------------------------------------------------------------------------------------

fn versions(kb: &Value) -> (String, String) {
    let v = &kb["versions"];
    let truthy = |x: &Value| x.as_str().filter(|s| !s.is_empty()).map(String::from);
    let ver = truthy(&kb["tidy_options"]["clang-tidy"]).or_else(|| truthy(&v["clang-tidy"])).unwrap_or_else(|| "inconnue".into());
    let cf = truthy(&v["cfamily"]).unwrap_or_else(|| "inconnue".into());
    (ver, cf.split_whitespace().next().unwrap_or("").to_string())
}

fn sonar_reason(key: &str, template: Option<&String>, known: &BTreeSet<&str>, kb: &Value, cf: &str) -> String {
    if let Some(new) = kb.pointer("/sonar_meta/renamed").and_then(|r| r.get(key)) {
        return format!(
            "ancienne clé, renommée en {} (CFamily {cf}) : ses paires ne sont pas examinées, ni sous cette clé ni sous la nouvelle",
            pystr(new)
        );
    }
    if let Some(t) = template {
        return format!("règle personnalisée créée depuis le modèle {t}, absente du catalogue (CFamily {cf}) : à recréer sur le serveur cible");
    }
    let repo = key.split(':').next().unwrap_or("");
    let repos: BTreeSet<&str> = known.iter().map(|k| k.split(':').next().unwrap_or("")).collect();
    if !repos.is_empty() && !repos.contains(repo) {
        return format!(
            "dépôt « {repo} » absent du catalogue (importés : {}) : règle non vérifiée, peut-être présente sur le serveur",
            repos.into_iter().collect::<Vec<_>>().join(", ")
        );
    }
    format!("règle Sonar absente du serveur (catalogue CFamily {cf})")
}

fn glob_reason(item: &str, removed: &Map<String, Value>, ver: &str, catalog_names: &[String]) -> String {
    let neg = item.starts_with('-');
    let text = if neg { &item[1..] } else { item };
    let tail = if neg { " ; cette désactivation est sans effet" } else { "" };
    if text.is_empty() {
        return format!("entrée vide dans Checks (virgule en trop){tail}");
    }
    let ws: Vec<&str> = text.split_whitespace().collect();
    if ws.len() > 1 && ws.iter().all(|w| !config::enabled_checks_full(Some(w), catalog_names).enabled.is_empty()) {
        return format!("virgule manquante : plusieurs checks lus comme un seul nom, aucun n'est appliqué{tail}");
    }
    if text.chars().any(|c| c.is_whitespace() || c == '#' || c == '\'') {
        return format!("texte libre dans Checks (commentaire non pris en charge), lu comme un nom de check absent de clang-tidy {ver}{tail}");
    }
    if text.contains('*') {
        return format!("motif ne correspondant à aucun check de clang-tidy {ver}{tail}");
    }
    if let Some(r) = removed.get(text) {
        let by: Vec<String> = arr(r).iter().map(pystr).collect();
        return format!(
            "check absent de clang-tidy {ver}, la version du catalogue (retiré, remplacé par {}) ; une version plus ancienne peut encore le fournir{tail}",
            by.join(", ")
        );
    }
    format!("check absent de clang-tidy {ver}{tail}")
}

fn option_reason(key: &str, owner: Option<(&str, &str)>, catalog: &Map<String, Value>, removed: &Map<String, Value>, ver: &str) -> String {
    if let Some((check, local)) = owner {
        let opts: Vec<String> = arr(&catalog[check]["options"]).iter().map(pystr).collect();
        let near = closest(local, &opts);
        return format!("option non lue par ce check ({check}, clang-tidy {ver})") + &near.map_or(String::new(), |n| format!(" ; option voisine : {n}"));
    }
    if !key.contains('.') && !key.contains(':') {
        let what = if catalog.contains_key(key) { " (c'est un nom de check, pas une option)" } else { "" };
        return format!("clé sans nom de check : pas une option globale lue par clang-tidy {ver}{what}");
    }
    let prefix = key.split(['.', ':']).next().unwrap_or("");
    if let Some(r) = removed.get(prefix) {
        let by: Vec<String> = arr(r).iter().map(pystr).collect();
        return format!(
            "check {prefix} absent de clang-tidy {ver}, la version du catalogue (retiré, remplacé par {}) ; une version plus ancienne peut encore le lire : option ignorée",
            by.join(", ")
        );
    }
    format!("check {prefix} absent de clang-tidy {ver} : option ignorée")
}

const POSIX: [(&str, &str); 7] = [
    ("[:alpha:]", "a-zA-Z"), ("[:digit:]", "0-9"), ("[:alnum:]", "a-zA-Z0-9"), ("[:upper:]", "A-Z"), ("[:lower:]", "a-z"),
    ("[:space:]", r"\s"), ("[:punct:]", r"!-/:-@\[-`{-~"),
];

fn regex_ok(fmt: &str) -> bool {
    let mut f = fmt.to_string();
    for (k, v) in POSIX {
        f = f.replace(k, v);
    }
    Regex::new(&f).is_ok()
}

fn num(v: &str) -> Option<i64> {
    let t = v.trim();
    let d = t.strip_prefix(['+', '-']).unwrap_or(t);
    if d.is_empty() || !d.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    t.parse().ok().or(Some(i64::MAX))
}

fn sonar_param_reason(rule: &str, param: &str, value: &str, types: &Map<String, Value>, cf: &str) -> Option<String> {
    let Some(t) = types.get(param) else {
        let known = if types.is_empty() { "aucun".to_string() } else { types.keys().cloned().collect::<Vec<_>>().join(", ") };
        return Some(format!("paramètre absent de la règle {rule} (CFamily {cf} ; paramètres connus : {known}) : non comparé"));
    };
    let v = value.trim();
    let t = t.as_str().unwrap_or("").to_uppercase();
    if v.is_empty() {
        return None;
    }
    if t == "INTEGER" && num(v).is_none() {
        return Some(format!("valeur « {v} » non entière pour un paramètre INTEGER : non comparée"));
    }
    if t == "BOOLEAN" && !matches!(v.to_lowercase().as_str(), "true" | "false") {
        return Some(format!("valeur « {v} » non booléenne : non comparée"));
    }
    if param == "format" && !regex_ok(v) {
        return Some(format!("expression régulière « {v} » illisible : nommage non comparé"));
    }
    None
}

struct Unknown {
    unknown: Value,
    reasons: Value,
    suspects_sonar: BTreeMap<String, String>,
    bad_params: BTreeSet<String>,
}

fn unknown(sonar_on: &[String], sonar: &SonarProfile, smeta: &SonarMeta, unmatched: &[String], tidy_opts: &BTreeMap<String, String>, kb: &Value, catalog: &Map<String, Value>) -> Unknown {
    let empty = Map::new();
    let removed = kb.get("tidy_removed").and_then(Value::as_object).unwrap_or(&empty);
    let (ver, cf) = versions(kb);
    let known: BTreeSet<&str> = arr(&kb["sonar_keys"]).iter().filter_map(Value::as_str).collect();
    let meta = &kb["sonar_meta"];
    let templates: BTreeSet<&str> = arr(&meta["templates"]).iter().filter_map(Value::as_str).collect();
    let mut r_sonar: Vec<(String, String)> = Vec::new();
    let mut r_params: Vec<(String, String)> = Vec::new();
    let mut suspects = BTreeMap::new();
    for k in sonar_on {
        if !known.contains(k.as_str()) {
            r_sonar.push((k.clone(), sonar_reason(k, smeta.templates.get(k), &known, kb, &cf)));
            continue;
        }
        if templates.contains(k.as_str()) {
            suspects.insert(k.clone(), "modèle de règle : SonarQube n'active pas un modèle, seulement les règles personnalisées créées à partir de lui".to_string());
        } else if meta["status"][k.as_str()].as_str() == Some("DEPRECATED") {
            suspects.insert(k.clone(), format!("règle Sonar dépréciée (CFamily {cf}) : sera retirée"));
        }
        let Some(types) = meta["params"].get(k.as_str()).and_then(Value::as_object) else { continue };
        for (param, value) in &sonar.rules[k] {
            if let Some(why) = sonar_param_reason(k, param, value, types, &cf) {
                r_params.push((format!("{k}.{param}"), why));
            }
        }
    }
    let names: Vec<String> = catalog.keys().cloned().collect();
    let mut sorted_unmatched = unmatched.to_vec();
    sorted_unmatched.sort();
    let r_globs: Vec<(String, String)> = sorted_unmatched.iter().map(|i| (i.clone(), glob_reason(i, removed, &ver, &names))).collect();
    let valid: Option<BTreeSet<&str>> = kb["tidy_options"].get("keys").filter(|k| !k.is_null()).map(|k| arr(k).iter().filter_map(Value::as_str).collect());
    let mut r_opts = Vec::new();
    for key in tidy_opts.keys() {
        let owner = option_owner(key, catalog);
        let ok = if let Some(v) = &valid {
            v.contains(key.as_str())
        } else if let Some((check, local)) = owner {
            let has = |c: &str| arr(&catalog[c]["options"]).iter().any(|o| o.as_str() == Some(local));
            let primary = catalog[check].get("alias_of").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(check);
            has(check) || (catalog.contains_key(primary) && has(primary))
        } else {
            false
        };
        if !ok {
            r_opts.push((key.clone(), option_reason(key, owner, catalog, removed, &ver)));
        }
    }
    let keys = |v: &Vec<(String, String)>| json!(v.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>());
    let map = |v: &Vec<(String, String)>| Value::Object(v.iter().map(|(k, r)| (k.clone(), json!(r))).collect());
    Unknown {
        unknown: json!({"sonar": keys(&r_sonar), "sonar_params": keys(&r_params), "globs": keys(&r_globs), "options": keys(&r_opts)}),
        reasons: json!({"sonar": map(&r_sonar), "sonar_params": map(&r_params), "globs": map(&r_globs), "options": map(&r_opts)}),
        suspects_sonar: suspects,
        bad_params: r_params.into_iter().map(|(k, _)| k).collect(),
    }
}

// ---------------------------------------------------------------------------------------------
// coverage
// ---------------------------------------------------------------------------------------------

const PROOF_BUCKETS: [&str; 6] =
    ["confirmees_par_execution", "mesurees_sous_le_seuil", "mesurees_sans_conclusion", "cas_execute_seulement", "relues_seulement", "jamais_examinees"];

fn proof_bucket(status: Option<&str>, has_case: bool, reviewed: bool) -> &'static str {
    match status {
        Some("confirmé") => "confirmees_par_execution",
        Some("sous le seuil") => "mesurees_sous_le_seuil",
        Some("échantillon insuffisant" | "dépend d'un seuil" | "un seul côté mesuré" | "non observé") => "mesurees_sans_conclusion",
        _ if has_case => "cas_execute_seulement",
        _ if reviewed => "relues_seulement",
        _ => "jamais_examinees",
    }
}

fn pairs_of(n: usize) -> usize {
    n * n.saturating_sub(1) / 2
}

// ---------------------------------------------------------------------------------------------
// analyze
// ---------------------------------------------------------------------------------------------

/// `analyze` with the `conflicts` and `params` sections injectable (tests feed reference sections).
/// A section may return the array itself, or an object holding it under its own key.
pub(crate) fn build(sonar: &SonarProfile, smeta: &SonarMeta, tidy: &TidyConfig, tmeta: &TidyMeta, kb: &Kb, conflicts_fn: Section, params_fn: Section) -> Value {
    let kbv = &kb.kb;
    let catalog = kb_map(kb, "tidy");
    let names: Vec<String> = catalog.keys().cloned().collect();
    let canon = |n: &str| -> String {
        catalog.get(n).and_then(|c| c.get("alias_of")).and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(n).to_string()
    };
    let sonar_on: Vec<String> = sonar.rules.keys().cloned().collect();
    // an absent Checks (empty text) holds no item, like Python's None
    let checks = tmeta.checks_present.then_some(tidy.checks.as_str());
    let ec = config::enabled_checks_full(checks, &names);
    let mut tidy_names = ec.enabled.clone();
    tidy_names.sort();
    let mut reporting = ec.reporting.clone();
    reporting.sort();
    let forced = tidy_names.iter().filter(|n| !reporting.contains(n)).count();
    let tidy_on: Vec<String> = reporting.iter().map(|n| canon(n)).collect::<BTreeSet<_>>().into_iter().collect();
    let mut names_of: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut by_primary = reporting.clone();
    by_primary.sort_by_key(|n| (*n != canon(n), n.clone()));
    for n in by_primary {
        names_of.entry(canon(&n)).or_default().push(n);
    }
    let tidy_opts = &tidy.options;
    let sonar_set: BTreeSet<String> = sonar_on.iter().cloned().collect();
    let tidy_set: BTreeSet<String> = tidy_on.iter().cloned().collect();
    let enabled = Enabled { enabled: ec.enabled.clone(), unmatched: ec.unmatched.clone() };
    let ctx = Ctx { kb, sonar, tidy, enabled: &enabled };
    let eff = Effective::new(&ctx);

    let unk = unknown(&sonar_on, sonar, smeta, &ec.unmatched, tidy_opts, kbv, catalog);
    let (ver, _) = versions(kbv);
    let mut suspects_sonar = unk.suspects_sonar.clone();
    for (k, n) in &smeta.duplicates {
        let why = format!("présente plusieurs fois ({n}) dans le profil : la dernière entrée est utilisée ici, ce que fait SonarQube n'est pas mesuré");
        let v = match suspects_sonar.get(k) {
            Some(old) => format!("{old} ; {why}"),
            None => why,
        };
        suspects_sonar.insert(k.clone(), v);
    }
    let mut suspects_tidy = Map::new();
    let deprecated: BTreeMap<&str, &str> =
        kbv.pointer("/params/tidy_deprecated").and_then(Value::as_object).map_or_else(BTreeMap::new, |o| o.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.as_str(), s))).collect());
    for n in &tidy_names {
        if let Some(rep) = deprecated.get(n.as_str()) {
            if !tidy_names.iter().any(|x| x == rep) {
                suspects_tidy.insert(
                    n.clone(),
                    json!(format!(
                        "check déprécié (clang-tidy {ver} : « check is deprecated », remplacé par {rep}) : avertissement [clang-tidy-config] à chaque lancement, erreur si WarningsAsErrors le couvre"
                    )),
                );
            }
        }
    }
    // SonarQube never activates a template rule itself: it has no pair
    let templates: BTreeSet<&str> = arr(&kbv["sonar_meta"]["templates"]).iter().filter_map(Value::as_str).collect();
    let pairable: BTreeSet<String> = sonar_set.iter().filter(|k| !templates.contains(k.as_str())).cloned().collect();

    let mut rows = pairs::compute(&pairs::PairInput { kb: kbv, eff: &eff, pairable: &pairable, tidy_set: &tidy_set, names_of: &names_of });

    // conflicts section (T10); the groups of cases are rebuilt here only for the coverage counts
    let cs = conflicts_fn(&ctx);
    let conflicts: Vec<Value> = if cs.is_array() { arr(&cs).to_vec() } else { arr(&cs["conflicts"]).to_vec() };
    let pair_key = |a: &str, b: &str| -> (String, String) {
        let f = |x: &str| if is_sonar(x) { x.to_string() } else { canon(x) };
        let (a, b) = (f(a), f(b));
        if a <= b { (a, b) } else { (b, a) }
    };
    const NOT_SHOWN: [&str; 3] = ["non reproduit", "non prouvé", "non testé tel qu'écrit"];
    let fighting: BTreeSet<(String, String)> = conflicts
        .iter()
        .filter(|c| c["active"].as_bool() == Some(true) && !NOT_SHOWN.contains(&vstr(c, "status")))
        .map(|c| pair_key(vstr(c, "a"), vstr(c, "b")))
        .collect();
    for list in [&mut rows.duplicates, &mut rows.overlaps, &mut rows.gated, &mut rows.alias_unexamined] {
        list.retain(|d| !fighting.contains(&pair_key(vstr(d, "a"), vstr(d, "b"))));
    }

    // coverage
    let mapping = arr(&kbv["mapping"]);
    let cases = arr(&kbv["cases"]);
    let active = |x: &str| if is_sonar(x) { pairable.contains(x) } else { tidy_set.contains(x) };
    let mut related: BTreeSet<String> = BTreeSet::new();
    let mut reviewed_rules: BTreeSet<String> = BTreeSet::new();
    let mut pairs: BTreeSet<(String, String)> = BTreeSet::new();
    for m in mapping {
        let t = if vstr(m, "tidy").is_empty() { String::new() } else { canon(vstr(m, "tidy")) };
        let s = vstr(m, "sonar").to_string();
        reviewed_rules.insert(s.clone());
        if !t.is_empty() {
            reviewed_rules.insert(t.clone());
        }
        if !t.is_empty() && sonar_set.contains(&s) && tidy_set.contains(&t) {
            pairs.insert((s.clone(), t.clone()));
            if vstr(m, "status") == "confirmed" && matches!(vstr(m, "relation"), "exact" | "partial" | "related") {
                related.insert(s);
                related.insert(t);
            }
        }
    }
    let (mut same_tidy, mut same_sonar) = (0usize, 0usize);
    let mut seen_groups: BTreeSet<(String, String)> = BTreeSet::new();
    for c in cases {
        for x in [vstr(c, "a"), vstr(c, "b")] {
            reviewed_rules.insert(if is_sonar(x) { x.to_string() } else { canon(x) });
        }
    }
    for c in cases {
        let id = vstr(c, "id");
        if id.starts_with("param-") || matches!(vstr(c, "kind"), "measure" | "param") || vstr(c, "verdict") == "invalid" {
            continue;
        }
        let f = |x: &str| if is_sonar(x) { x.to_string() } else { canon(x) };
        let (a, b) = (f(vstr(c, "a")), f(vstr(c, "b")));
        if a == b || !(active(&a) && active(&b)) {
            continue;
        }
        let key = if a <= b { (a, b) } else { (b, a) };
        if !seen_groups.insert(key.clone()) {
            continue;
        }
        match (is_sonar(&key.0), is_sonar(&key.1)) {
            (true, true) => same_sonar += 1,
            (false, false) => same_tidy += 1,
            (x, _) => {
                // sorted(key, key=_is_sonar, reverse=True): the Sonar rule first
                pairs.insert(if x { (key.0, key.1) } else { (key.1, key.0) });
            }
        }
    }
    let sonar_keys: BTreeSet<&str> = arr(&kbv["sonar_keys"]).iter().filter_map(Value::as_str).collect();
    let known_sonar: Vec<&String> = sonar_on.iter().filter(|k| sonar_keys.is_empty() || sonar_keys.contains(k.as_str())).collect();
    let countable: BTreeSet<&String> = known_sonar.iter().copied().filter(|k| pairable.contains(*k)).collect();
    let mut with_case: BTreeSet<(String, String)> = BTreeSet::new();
    for c in cases {
        let (a, b) = (vstr(c, "a"), vstr(c, "b"));
        if is_sonar(a) != is_sonar(b) {
            let (s, t) = if is_sonar(a) { (a.to_string(), canon(b)) } else { (b.to_string(), canon(a)) };
            if countable.contains(&s) && tidy_set.contains(&t) {
                with_case.insert((s, t));
            }
        }
    }
    let reviewed_pairs: BTreeSet<(String, String)> = mapping
        .iter()
        .filter(|m| !vstr(m, "tidy").is_empty())
        .map(|m| (vstr(m, "sonar").to_string(), canon(vstr(m, "tidy"))))
        .filter(|(s, t)| countable.contains(s) && tidy_set.contains(t))
        .collect();
    let validation = kbv.get("validation").and_then(Value::as_object);
    let mut by_evidence: BTreeMap<&str, i64> = PROOF_BUCKETS.iter().map(|k| (*k, 0)).collect();
    for p in reviewed_pairs.union(&with_case) {
        let st = validation.and_then(|v| v.get(&format!("{}|{}", p.0, p.1))).and_then(Value::as_str);
        *by_evidence.get_mut(proof_bucket(st, with_case.contains(p), reviewed_pairs.contains(p))).unwrap() += 1;
    }
    let ever = (countable.len() * tidy_on.len()) as i64 - by_evidence.values().sum::<i64>();
    by_evidence.insert("jamais_examinees", ever);
    let coverage = json!({
        "cross_pairs_reviewed": pairs.len(),
        "cross_pairs_possible": known_sonar.iter().filter(|k| pairable.contains(**k)).count() * tidy_on.len(),
        "cross_pairs_by_evidence": by_evidence,
        "compiler_diagnostics": config::diagnostic_globs(checks),
        "sonar_never_reviewed": sonar_on.iter().filter(|k| !reviewed_rules.contains(*k)).count(),
        "tidy_never_reviewed": tidy_on.iter().filter(|k| !reviewed_rules.contains(*k)).count(),
        "same_tool_pairs_with_case": same_tidy + same_sonar,
        "same_tool_pairs_examined": {"tidy": same_tidy, "sonar": same_sonar},
        "same_tool_pairs_possible": {"tidy": pairs_of(tidy_on.len()), "sonar": pairs_of(known_sonar.len())},
    });

    // params section (T10)
    let ps = params_fn(&ctx);
    let mismatches = if ps.is_array() { ps } else { ps.get("params").cloned().unwrap_or_else(|| json!([])) };

    // Sonar parameters of a rule paired with an enabled check, with no measured link: said, not hidden
    let links = arr(&kbv["params"]["links"]);
    let linked: BTreeSet<(String, String)> = links
        .iter()
        .filter(|l| matches!(vstr(l, "type"), "threshold" | "naming"))
        .map(|l| (vstr(l, "sonar").to_string(), vstr(l, "param").to_string()))
        .collect();
    let cand = kbv.pointer("/params/uncompared_candidates").and_then(Value::as_object);
    let uncompared_reason = |k: &str, param: &str| -> String {
        match cand.and_then(|c| c.get(&format!("{k}.{param}"))).filter(|v| v.is_object() && !v.as_object().unwrap().is_empty()) {
            Some(c) => format!(
                "non comparé (aucun équivalent clang-tidy mesuré ; candidat non mesuré : {} : {})",
                pystr(&c["tidy_option"]),
                pystr(&c["why"])
            ),
            None => "non comparé (aucun équivalent clang-tidy mesuré)".to_string(),
        }
    };
    let mut counterpart: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for m in mapping {
        let t = if vstr(m, "tidy").is_empty() { String::new() } else { canon(vstr(m, "tidy")) };
        if vstr(m, "status") == "confirmed" && matches!(vstr(m, "relation"), "exact" | "partial") && pairable.contains(vstr(m, "sonar")) && tidy_set.contains(&t) {
            counterpart.entry(vstr(m, "sonar").to_string()).or_default().insert(t);
        }
    }
    let mut uncompared = Vec::new();
    for (k, tidys) in &counterpart {
        let Some(types) = kbv["sonar_meta"]["params"].get(k.as_str()).and_then(Value::as_object) else { continue };
        for (param, typ) in types {
            if linked.contains(&(k.clone(), param.clone())) {
                continue;
            }
            let pt = typ.as_str().unwrap_or("").to_uppercase();
            uncompared.push(json!({
                "type": "uncompared", "sonar": k, "param": param,
                "param_type": if pt.is_empty() { Value::Null } else { json!(pt) },
                "sonar_value": eff.sonar(&format!("{k}.{param}")),
                "tidy": tidys, "reason": uncompared_reason(k, param),
            }));
        }
    }

    // an alias enabled next to its primary check: one check under two names, options read under each name
    let mut alias_duplicates = Vec::new();
    for (primary, ns) in &names_of {
        if ns.len() < 2 {
            continue;
        }
        let mut opts: BTreeSet<String> = BTreeSet::new();
        for n in ns {
            let p = format!("{n}.");
            opts.extend(eff.defaults.into_iter().flat_map(|d| d.keys()).chain(tidy_opts.keys()).filter_map(|k| k.strip_prefix(&p)).map(String::from));
        }
        let mut differing = Map::new();
        for o in &opts {
            let vals: Vec<(&String, Option<String>)> = ns.iter().map(|n| (n, eff.tidy(n, o))).collect();
            let distinct: BTreeSet<String> = vals.iter().map(|(_, v)| v.clone().unwrap_or_else(|| "None".into())).collect();
            if distinct.len() > 1 {
                differing.insert(o.clone(), Value::Object(vals.into_iter().map(|(n, v)| (n.clone(), json!(v))).collect()));
            }
        }
        alias_duplicates.push(json!({"check": primary, "names": ns, "differing_options": differing}));
    }

    let versions_v = &kbv["versions"];
    let only_sonar: Vec<&String> = sonar_on.iter().filter(|k| !related.contains(*k)).collect();
    let only_tidy: Vec<&String> = tidy_on.iter().filter(|k| !related.contains(*k)).collect();
    let mut extra = Map::new();
    if let Some(e) = &tmeta.inherit_error {
        extra.insert("inherit_error".into(), json!(e));
    }
    if let Some(p) = &smeta.parent {
        extra.insert("sonar_parent".into(), json!(p));
    }
    let mut out = json!({
        "inherit": tidy.inherit,
        "meta": {"profile": sonar.name, "clang-tidy": versions_v["clang-tidy"], "cfamily": versions_v["cfamily"],
                 "date": kbv["date"], "cases": cases.len()},
        "sonar": {"enabled": sonar_on.len()},
        "tidy": {"enabled": tidy_names.len(), "primary": tidy_names.iter().map(|n| canon(n)).collect::<BTreeSet<_>>().len(),
                 "forced_silent": forced},
        "unknown": unk.unknown,
        "unknown_reasons": unk.reasons,
        "suspects": {"sonar": suspects_sonar, "tidy": suspects_tidy},
        "duplicates": rows.duplicates,
        "overlaps": rows.overlaps,
        "gated": rows.gated,
        "alias_unexamined": rows.alias_unexamined,
        "alias_duplicates": alias_duplicates,
        "conflicts": conflicts,
        "params": mismatches,
        "params_uncompared": uncompared,
        "only_sonar": only_sonar,
        "only_tidy": only_tidy,
        "coverage": coverage,
    });
    out.as_object_mut().unwrap().extend(extra);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config;
    use std::path::PathBuf;

    fn root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    /// (name, our analysis, golden) for every parity case; conflicts and params come from the golden.
    fn cases() -> Vec<(String, Value, Value)> {
        let kb = Kb::embedded();
        let dir = root().join("tests/parity");
        let mut out = Vec::new();
        let mut dirs: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
        dirs.sort();
        for d in dirs {
            let input: Value = serde_json::from_str(&std::fs::read_to_string(d.join("input.json")).unwrap()).unwrap();
            let golden: Value = serde_json::from_str(&std::fs::read_to_string(d.join("analysis.json")).unwrap()).unwrap();
            let (sonar, smeta) = {
                // a Sonar side derived from the .clang-tidy is a file of the golden directory
                let s = vstr(&input, "sonar_effective");
                let path = if s == "derived.sonar.xml" { d.join(s) } else { root().join(s) };
                config::read_sonar_full(&std::fs::read_to_string(path).unwrap()).unwrap()
            };
            let t = vstr(&input, "tidy_effective");
            let tpath = if t == "derived.clang-tidy" { d.join(t) } else { root().join(t) };
            let (tidy, tmeta) = config::read_tidy_full(&std::fs::read_to_string(tpath).unwrap()).unwrap();
            let (gc, gp) = (golden["conflicts"].clone(), golden["params"].clone());
            let got = build(&sonar, &smeta, &tidy, &tmeta, &kb, &move |_| gc.clone(), &move |_| gp.clone());
            out.push((d.file_name().unwrap().to_string_lossy().into_owned(), got, golden));
        }
        out
    }

    fn check_keys(keys: &[&str]) {
        let mut bad = Vec::new();
        let all = cases();
        assert!(all.len() >= 70);
        for (name, got, golden) in &all {
            for k in keys {
                if got[*k] != golden[*k] {
                    bad.push(format!("{name}:{k}"));
                }
            }
        }
        assert!(bad.is_empty(), "{} mismatches, first: {:?}", bad.len(), &bad[..bad.len().min(5)]);
    }

    #[test]
    fn test_unknown_reasons_match_python() {
        check_keys(&["unknown", "unknown_reasons", "suspects"]);
    }

    #[test]
    fn test_gated_when_default_inert() {
        check_keys(&["gated", "duplicates", "overlaps", "alias_unexamined", "alias_duplicates"]);
    }

    #[test]
    fn test_coverage_and_inventory_match_python() {
        check_keys(&["coverage", "meta", "sonar", "tidy", "inherit", "only_sonar", "only_tidy", "params_uncompared", "conflicts", "params"]);
    }

    /// Seam: the real conflicts and params sections, all cases.
    #[test]
    fn test_full_analyze_matches_python() {
        let kb = Kb::embedded();
        let dir = root().join("tests/parity");
        let mut bad = Vec::new();
        for e in std::fs::read_dir(&dir).unwrap() {
            let d = e.unwrap().path();
            let input: Value = serde_json::from_str(&std::fs::read_to_string(d.join("input.json")).unwrap()).unwrap();
            let golden: Value = serde_json::from_str(&std::fs::read_to_string(d.join("analysis.json")).unwrap()).unwrap();
            let (sonar, smeta) = {
                // a Sonar side derived from the .clang-tidy is a file of the golden directory
                let s = vstr(&input, "sonar_effective");
                let path = if s == "derived.sonar.xml" { d.join(s) } else { root().join(s) };
                config::read_sonar_full(&std::fs::read_to_string(path).unwrap()).unwrap()
            };
            let t = vstr(&input, "tidy_effective");
            let tpath = if t == "derived.clang-tidy" { d.join(t) } else { root().join(t) };
            let (tidy, tmeta) = config::read_tidy_full(&std::fs::read_to_string(tpath).unwrap()).unwrap();
            let got = analyze_full(&sonar, &smeta, &tidy, &tmeta, &kb);
            for k in golden.as_object().unwrap().keys() {
                if got[k] != golden[k] {
                    bad.push(format!("{}:{k}", d.file_name().unwrap().to_string_lossy()));
                }
            }
        }
        assert!(bad.is_empty(), "{} mismatches, first: {:?}", bad.len(), &bad[..bad.len().min(5)]);
    }

    #[test]
    fn test_words_and_closest() {
        assert_eq!(words("WarnOnMissingElse"), ["Else", "Missing", "On", "Warn"]);
        assert_eq!(words("getURLValue"), ["URL", "Value", "get"]);
        let opts: Vec<String> = ["WarnOnMissingElse", "StrictMode"].map(String::from).to_vec();
        assert_eq!(closest("WarnOnMissingEls", &opts).as_deref(), Some("WarnOnMissingElse"));
        assert_eq!(closest("ElseMissingOnWarn", &opts).as_deref(), Some("WarnOnMissingElse"));
        assert_eq!(closest("Zzz", &opts), None);
    }

    #[test]
    fn test_effective_option_default() {
        let kb = Kb::embedded();
        let (sonar, tidy) = (SonarProfile::default(), TidyConfig::default());
        let en = Enabled::default();
        let ctx = Ctx { kb: &kb, sonar: &sonar, tidy: &tidy, enabled: &en };
        let v = effective::option(&ctx, "bugprone-unhandled-code-paths.WarnOnMissingElse");
        assert_eq!(v.as_deref(), Some("false"));
    }
}
