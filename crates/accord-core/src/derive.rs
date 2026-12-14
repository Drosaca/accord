//! Derivation of the missing side, conflict resolution with user decisions, and exports.
//!
//! Port of the policy of `rulemap/configgen.py`: Sonar leads, proven conflicts are resolved by options
//! when known else the tidy side is dropped, deprecated Sonar rules stay out of a derived `.clang-tidy`,
//! and only measured thresholds are written (the bundle `extras.tidy_options` are already measured).
use crate::config::{escape, El, SonarMeta, SEVERITIES};
use crate::*;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const PROVEN: [&str; 4] = ["conflict_no_witness", "exclusive", "fix_conflict", "fix_breaks_build"];

pub(crate) fn is_sonar(r: &str) -> bool {
    r.contains(':')
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn vstr(v: &Value) -> String {
    match v {
        Value::String(x) => x.clone(),
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    }
}

fn str_map(v: &Value) -> BTreeMap<String, String> {
    v.as_object().map(|o| o.iter().map(|(k, x)| (k.clone(), vstr(x))).collect()).unwrap_or_default()
}

// ---- option value semantics (configgen.py: parse_bool, values_equal, _reproduces) ----

fn tokens(v: &str) -> BTreeSet<String> {
    v.split(';').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect()
}

fn parse_bool(v: &str, word_only: bool) -> Option<bool> {
    let t = v.trim().to_lowercase();
    match t.as_str() {
        "true" | "yes" | "on" => return Some(true),
        "false" | "no" | "off" => return Some(false),
        _ => {}
    }
    if !word_only {
        if let Ok(n) = t.parse::<i64>() {
            return Some(n != 0);
        }
    }
    None
}

fn values_equal(want: &str, have: &str) -> bool {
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

fn reproduces(key: &str, want: &str, have: &str) -> Option<bool> {
    let opt = key.rsplit('.').next().unwrap_or(key);
    if want.contains(';') || have.contains(';') || opt.ends_with("Operators") {
        return Some(tokens(want).intersection(&tokens(have)).next().is_some());
    }
    if opt.ends_with("Case") {
        return Some(want.trim() == have.trim());
    }
    let w = parse_bool(want, true)?;
    parse_bool(have, false).map(|h| h == w)
}

fn options_reproduce(options: &BTreeMap<String, String>, lookup: &dyn Fn(&str) -> Option<String>) -> bool {
    if options.is_empty() {
        return true;
    }
    for (k, want) in options {
        match lookup(k) {
            None => return true,
            Some(have) => {
                if reproduces(k, want, &have) != Some(false) {
                    return true;
                }
            }
        }
    }
    false
}

fn resolve_satisfied(resolve: &BTreeMap<String, String>, lookup: &dyn Fn(&str) -> Option<String>) -> bool {
    if resolve.is_empty() {
        return false;
    }
    resolve.iter().all(|(k, want)| lookup(k).map_or(false, |h| values_equal(want, &h)))
}

// ---- knowledge helpers ----

fn glob_match(pat: &str, name: &str) -> bool {
    let parts: Vec<&str> = pat.split('*').collect();
    if parts.len() == 1 {
        return pat == name;
    }
    let mut rest = name;
    for (i, p) in parts.iter().enumerate() {
        if i == 0 {
            match rest.strip_prefix(p) {
                Some(r) => rest = r,
                None => return false,
            }
        } else if i == parts.len() - 1 {
            return rest.ends_with(p);
        } else {
            match rest.find(p) {
                Some(at) => rest = &rest[at + p.len()..],
                None => return false,
            }
        }
    }
    true
}

fn check_tokens(checks: &str) -> Vec<String> {
    checks
        .split(|c| c == ',' || c == '\n')
        .map(|t| t.trim())
        .filter(|t| !t.is_empty() && !t.starts_with('#'))
        .map(|t| t.to_string())
        .collect()
}

struct Know<'a> {
    kb: &'a Kb,
    alias: BTreeMap<String, String>,
    names: Vec<String>,
}

impl<'a> Know<'a> {
    fn new(kb: &'a Kb) -> Self {
        let mut alias = BTreeMap::new();
        let mut names = Vec::new();
        if let Some(t) = kb.kb["tidy"].as_object() {
            for (n, v) in t {
                names.push(n.clone());
                if let Some(a) = v["alias_of"].as_str() {
                    alias.insert(n.clone(), a.to_string());
                }
            }
        }
        Know { kb, alias, names }
    }

    fn primary(&self, n: &str) -> String {
        self.alias.get(n).cloned().unwrap_or_else(|| n.to_string())
    }

    /// Primary names of the known checks enabled by a Checks string.
    fn expand(&self, checks: &str) -> BTreeSet<String> {
        let mut on: BTreeSet<&str> = BTreeSet::new();
        for t in check_tokens(checks) {
            let (neg, pat) = match t.strip_prefix('-') {
                Some(p) => (true, p),
                None => (false, t.as_str()),
            };
            for n in self.names.iter().filter(|n| glob_match(pat, n)) {
                if neg {
                    on.remove(n.as_str());
                } else {
                    on.insert(n.as_str());
                }
            }
        }
        on.into_iter().map(|n| self.primary(n)).collect()
    }

    fn deprecated(&self) -> BTreeSet<&str> {
        self.kb.sonar_rules_ui.iter().filter(|r| r.status == "DEPRECATED").map(|r| r.key.as_str()).collect()
    }

    fn extras(&self, name: &str) -> &Value {
        &self.kb.kb["extras"][name]
    }
}

fn default_profile(kb: &Kb) -> SonarProfile {
    SonarProfile {
        name: "Sonar way core".into(),
        rules: kb.profile("default").into_iter().map(|k| (k, BTreeMap::new())).collect(),
    }
}

/// `.clang-tidy` derived from the active Sonar rules through confirmed exact/partial mapping rows.
fn derive_tidy(sonar: &SonarProfile, k: &Know) -> TidyConfig {
    let dep = k.deprecated();
    let mut checks: BTreeSet<String> = BTreeSet::new();
    for m in k.kb.kb["mapping"].as_array().into_iter().flatten() {
        let (so, ti) = (s(&m["sonar"]), s(&m["tidy"]));
        let rel = m["relation"].as_str().unwrap_or("exact");
        if s(&m["status"]) == "confirmed"
            && !ti.is_empty()
            && sonar.rules.contains_key(so)
            && !dep.contains(so)
            && (rel == "exact" || rel == "partial")
        {
            checks.insert(k.primary(ti));
        }
    }
    let mut options = BTreeMap::new();
    if let Some(all) = k.extras("tidy_options").as_object() {
        for (check, opts) in all {
            if checks.contains(&k.primary(check)) || checks.contains(check) {
                for (o, v) in str_map(opts) {
                    options.insert(format!("{check}.{o}"), v);
                }
            }
        }
    }
    let list: Vec<String> = std::iter::once("-*".to_string()).chain(checks).collect();
    TidyConfig { checks: list.join(","), options, inherit: false, warnings: vec![] }
}

/// Name of a Sonar profile derived from a `.clang-tidy` (the same as `rulemap.parity.DERIVED_SONAR_NAME`).
pub const DERIVED_SONAR_NAME: &str = "Dérivé du .clang-tidy";

/// Sonar profile derived from the checks a `.clang-tidy` enables (those whose diagnostics are shown, aliases
/// resolved to primary): the Sonar rules of the confirmed exact/partial mapping rows of those checks,
/// DEPRECATED rules left out. Port of `rulemap.parity.derive_sonar`.
fn derive_sonar(tidy: &TidyConfig, k: &Know) -> SonarProfile {
    let on: BTreeSet<String> = config::enabled_checks_full(Some(&tidy.checks), &k.names)
        .reporting
        .iter()
        .map(|n| k.primary(n))
        .collect();
    let dep = k.deprecated();
    let mut rules: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for m in k.kb.kb["mapping"].as_array().into_iter().flatten() {
        let (so, ti) = (s(&m["sonar"]), s(&m["tidy"]));
        let rel = m["relation"].as_str().unwrap_or("exact");
        if s(&m["status"]) == "confirmed"
            && !ti.is_empty()
            && on.contains(&k.primary(ti))
            && !dep.contains(so)
            && (rel == "exact" || rel == "partial")
        {
            rules.insert(so.to_string(), BTreeMap::new());
        }
    }
    SonarProfile { name: DERIVED_SONAR_NAME.into(), rules }
}

fn find_conflicts(sonar: &SonarProfile, tidy: &TidyConfig, enabled: &BTreeSet<String>, k: &Know) -> Vec<Conflict> {
    let live = |r: &str| if is_sonar(r) { sonar.rules.contains_key(r) } else { enabled.contains(r) };
    let norm = |r: &str| if is_sonar(r) { r.to_string() } else { k.primary(r) };
    let fixes = k.extras("conflict_fixes");
    let fix_of = |a: &str, b: &str| -> BTreeMap<String, String> {
        for key in [format!("{a}|{b}"), format!("{b}|{a}")] {
            if fixes.get(&key).is_some() {
                return str_map(&fixes[&key]["tidy_options"]);
            }
        }
        BTreeMap::new()
    };
    let lookup = |key: &str| -> Option<String> {
        if is_sonar(key) {
            return None;
        }
        let (check, opt) = key.split_once('.')?;
        let p = k.primary(check);
        let mut found = None;
        for n in std::iter::once(check.to_string()).chain(k.names.iter().filter(|n| k.primary(n) == p).cloned()) {
            if let Some(v) = tidy.options.get(&format!("{n}.{opt}")) {
                found = Some(v.clone());
            }
        }
        found
    };
    let mut out: BTreeMap<(String, String), Conflict> = BTreeMap::new();
    let mut add = |a: String, b: String, kind: &str, reason: String, extra: BTreeMap<String, String>| {
        let (a, b) = if !is_sonar(&a) && is_sonar(&b) { (b, a) } else { (a, b) };
        let mut fix = fix_of(&a, &b);
        if fix.is_empty() {
            fix = extra;
        }
        let entry = out.entry((a.clone(), b.clone())).or_insert_with(|| Conflict {
            pair: format!("{a}|{b}"),
            a: a.clone(),
            b: b.clone(),
            kind: kind.into(),
            reason,
            fix_options: BTreeMap::new(),
            // between two Sonar rules neither side leads: both stay until the user decides
            default_choice: if is_sonar(&a) && is_sonar(&b) { "both" } else { "sonar" }.into(),
        });
        if entry.fix_options.is_empty() && !fix.is_empty() {
            entry.fix_options = fix;
            entry.default_choice = "option".into();
        }
    };
    // reviewed contradictions (a = Sonar, b = tidy)
    for m in k.kb.kb["mapping"].as_array().into_iter().flatten() {
        if s(&m["relation"]) == "contradicts" && s(&m["status"]) == "confirmed" && !s(&m["tidy"]).is_empty() {
            let (a, b) = (s(&m["sonar"]).to_string(), k.primary(s(&m["tidy"])));
            if live(&a) && live(&b) {
                add(a.clone(), b.clone(), "semantic", format!("contradiction examinée entre {a} et {b}"), BTreeMap::new());
            }
        }
    }
    // proven executed cases
    for c in k.kb.kb["cases"].as_array().into_iter().flatten() {
        let id = s(&c["id"]);
        if !PROVEN.contains(&s(&c["verdict"])) || id.starts_with("param-") {
            continue;
        }
        let (a, b) = (norm(s(&c["a"])), norm(s(&c["b"])));
        if a == b || !live(&a) || !live(&b) {
            continue;
        }
        let resolve = str_map(&c["resolve"]);
        if !options_reproduce(&str_map(&c["options"]), &lookup) || resolve_satisfied(&resolve, &lookup) {
            continue;
        }
        let settable = !resolve.is_empty()
            && resolve.keys().all(|key| !is_sonar(key) && live(&k.primary(key.split('.').next().unwrap_or(key))));
        let extra = if c["resolved"].as_bool() == Some(true) && settable { resolve } else { BTreeMap::new() };
        let why = match s(&c["verdict"]) {
            "fix_conflict" => "conflit prouvé",
            "fix_breaks_build" => "correctif automatique qui ne compile plus",
            _ => "conflit, aucun exemple satisfaisant les deux règles n'a été fourni",
        };
        add(a, b, "proven", format!("{why} {id}"), extra);
    }
    out.into_values().collect()
}

/// The proven conflicts between two Sonar rules, whatever the profile.
pub fn sonar_conflicts(kb: &Kb) -> Vec<Conflict> {
    let all = SonarProfile { rules: kb.sonar_rules_ui.iter().map(|r| (r.key.clone(), BTreeMap::new())).collect(), ..Default::default() };
    find_conflicts(&all, &TidyConfig::default(), &Default::default(), &Know::new(kb))
}

/// Complete the workspace. Configs are optional: with none, the built-in "Sonar way core" and the `.clang-tidy`
/// derived from it; when only one side is missing, it is derived from the other through the knowledge base
/// (a missing `.clang-tidy` from the active Sonar rules, a missing Sonar profile from the enabled checks).
/// Decisions start empty; Sonar still leads the conflicts afterwards.
pub fn complete(sonar: Option<SonarProfile>, tidy: Option<TidyConfig>, kb: &Kb) -> Workspace {
    let k = Know::new(kb);
    let (tidy, tidy_origin, sonar, sonar_origin) = match (sonar, tidy) {
        (Some(p), Some(t)) => (t, Origin::Loaded, p, Origin::Loaded),
        (Some(p), None) => (derive_tidy(&p, &k), Origin::Derived, p, Origin::Loaded),
        (None, Some(t)) => {
            let p = derive_sonar(&t, &k);
            (t, Origin::Loaded, p, Origin::Derived)
        }
        (None, None) => {
            let p = default_profile(kb);
            (derive_tidy(&p, &k), Origin::Derived, p, Origin::Default)
        }
    };
    let enabled = k.expand(&tidy.checks);
    let conflicts = find_conflicts(&sonar, &tidy, &enabled, &k);
    Workspace {
        sonar,
        tidy,
        sonar_origin,
        tidy_origin,
        decisions: vec![],
        conflicts,
        tidy_enabled: enabled.into_iter().collect(),
    }
}

/// Final selection once the decisions (or the defaults) are applied to the conflicts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Resolution {
    pub sonar: Vec<String>,
    pub tidy_dropped: Vec<String>,
    pub options: BTreeMap<String, String>,
    /// (rule, reason) for each rule dropped by a conflict.
    pub dropped: Vec<(String, String)>,
}

/// The choice that applies to a conflict, and whether the user made it.
pub fn choice_of<'a>(ws: &'a Workspace, c: &'a Conflict) -> (&'a str, bool) {
    let rev = format!("{}|{}", c.b, c.a);
    for d in ws.decisions.iter().rev() {
        if (d.pair == c.pair || d.pair == rev) && ["sonar", "tidy", "option", "both"].contains(&d.choice.as_str()) {
            return (d.choice.as_str(), true);
        }
    }
    (c.default_choice.as_str(), false)
}

/// Apply decisions (default: Sonar leads clang-tidy, two Sonar rules both stay, or the resolving options when known) to the conflicts.
pub fn resolve(ws: &Workspace) -> Resolution {
    let mut live_s: BTreeSet<String> = ws.sonar.rules.keys().cloned().collect();
    let mut live_t: BTreeSet<String> = ws.tidy_enabled.iter().cloned().collect();
    let is_live = |r: &str, ls: &BTreeSet<String>, lt: &BTreeSet<String>| if is_sonar(r) { ls.contains(r) } else { lt.contains(r) };
    let mut dropped: Vec<(String, String)> = vec![];
    let mut opponents: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for _ in 0..50 {
        for c in &ws.conflicts {
            if !(is_live(&c.a, &live_s, &live_t) && is_live(&c.b, &live_s, &live_t)) {
                continue;
            }
            let (choice, explicit) = choice_of(ws, c);
            let (gone, other) = match choice {
                "sonar" => (&c.b, &c.a),
                "tidy" => (&c.a, &c.b),
                _ => continue,
            };
            if is_sonar(gone) {
                live_s.remove(gone);
            } else {
                live_t.remove(gone);
            }
            dropped.push((gone.clone(), format!("{} avec {other}", c.reason)));
            if !explicit {
                opponents.entry(gone.clone()).or_default().insert(other.clone());
            }
        }
        // a rule dropped only for rules that are gone too comes back (configgen.py, audit R4 K-1)
        let back: Vec<String> = opponents
            .iter()
            .filter(|(r, opp)| !is_live(r, &live_s, &live_t) && !opp.iter().any(|o| is_live(o, &live_s, &live_t)))
            .map(|(r, _)| r.clone())
            .collect();
        if back.is_empty() {
            break;
        }
        for r in back {
            if is_sonar(&r) {
                live_s.insert(r.clone());
            } else {
                live_t.insert(r.clone());
            }
            opponents.remove(&r);
            dropped.retain(|(d, _)| *d != r);
        }
    }
    let tidy_dropped: Vec<String> = ws.tidy_enabled.iter().filter(|t| !live_t.contains(*t)).cloned().collect();
    let mut options: BTreeMap<String, String> = ws
        .tidy
        .options
        .iter()
        .filter(|(key, _)| {
            let check = key.rsplit_once('.').map_or("", |(c, _)| c);
            !tidy_dropped.iter().any(|d| d == check)
        })
        .map(|(a, b)| (a.clone(), b.clone()))
        .collect();
    for c in &ws.conflicts {
        if choice_of(ws, c).0 == "option" && is_live(&c.a, &live_s, &live_t) && is_live(&c.b, &live_s, &live_t) {
            options.extend(c.fix_options.clone());
        }
    }
    dropped.sort();
    Resolution {
        sonar: ws.sonar.rules.keys().filter(|r| live_s.contains(*r)).cloned().collect(),
        tidy_dropped,
        options,
        dropped,
    }
}

fn yq(v: &str) -> String {
    format!("'{}'", v.replace('\'', "''"))
}

/// The single `.clang-tidy` (`-*` first), decisions applied.
pub fn export_tidy(ws: &Workspace) -> String {
    let r = resolve(ws);
    let mut toks: Vec<String> = check_tokens(&ws.tidy.checks);
    if toks.first().map(|t| t.as_str()) != Some("-*") {
        toks.insert(0, "-*".into());
    }
    toks.retain(|t| !r.tidy_dropped.contains(t));
    if ws.tidy_origin != Origin::Derived {
        toks.extend(r.tidy_dropped.iter().map(|d| format!("-{d}")));
    }
    let mut text = format!("Checks: {}\nWarningsAsErrors: ''\nHeaderFilterRegex: '.*'\n", yq(&toks.join(",")));
    if ws.tidy.inherit {
        text.push_str("InheritParentConfig: true\n");
    }
    if !r.options.is_empty() {
        text.push_str("CheckOptions:\n");
        for (k, v) in &r.options {
            text.push_str(&format!("  {k}: {}\n", yq(v)));
        }
    }
    text
}

/// Severity of a rule: the level chosen by the user, else the one of the loaded profile, else Sonar's default.
pub fn severity(rule: &str, levels: &BTreeMap<String, String>, meta: &SonarMeta, kb: &Kb) -> String {
    let known = |v: &str| SEVERITIES.contains(&v);
    levels
        .get(rule)
        .filter(|v| known(v))
        .or_else(|| meta.rules.get(rule).map(|r| &r.severity).filter(|v| known(v)))
        .or_else(|| kb.sonar_rules_ui.iter().find(|r| r.key == rule).map(|r| &r.severity).filter(|v| known(v)))
        .cloned()
        .unwrap_or_else(|| "MAJOR".into())
}

/// `<impacts>` (SonarQube 10 and later) moved to a new severity: the impact on the quality the rule type stands
/// for, or every impact when none matches.
fn impacts_at(extra: &mut [El], severity: &str) {
    let level = match severity {
        "CRITICAL" => "HIGH",
        "MAJOR" => "MEDIUM",
        "MINOR" => "LOW",
        other => other, // BLOCKER, INFO
    };
    let quality = match extra.iter().find(|e| e.name == "type").map(|e| e.text.trim()) {
        Some("BUG") => "RELIABILITY",
        Some("VULNERABILITY") => "SECURITY",
        _ => "MAINTAINABILITY",
    };
    let on_quality = |i: &El| i.children.iter().any(|c| c.name == "softwareQuality" && c.text.trim() == quality);
    for impacts in extra.iter_mut().filter(|e| e.name == "impacts") {
        let matched = impacts.children.iter().any(on_quality);
        for i in impacts.children.iter_mut().filter(|i| !matched || on_quality(i)) {
            for s in i.children.iter_mut().filter(|c| c.name == "severity") {
                s.text = level.into();
            }
        }
    }
}

/// Sonar quality profile backup XML: the rules kept after the decisions, with their parameters, their severity
/// (see `severity`) and everything else the loaded profile says about them.
pub fn export_sonar(ws: &Workspace, name: &str, meta: &SonarMeta, levels: &BTreeMap<String, String>, kb: &Kb) -> String {
    let r = resolve(ws);
    let mut body = String::new();
    for rule in &r.sonar {
        let (repo, key) = rule.split_once(':').unwrap_or((rule.as_str(), ""));
        let params: String = ws.sonar.rules[rule]
            .iter()
            .map(|(k, v)| format!("<parameter><key>{}</key><value>{}</value></parameter>", escape(k), escape(v)))
            .collect();
        let params = if params.is_empty() { "<parameters/>".to_string() } else { format!("<parameters>{params}</parameters>") };
        let level = severity(rule, levels, meta, kb);
        let info = meta.rules.get(rule).cloned().unwrap_or_default();
        let mut extra = info.extra;
        if level != info.severity {
            impacts_at(&mut extra, &level);
        }
        let extra: String = extra.iter().map(El::to_xml).collect();
        body.push_str(&format!(
            "<rule><repositoryKey>{}</repositoryKey><key>{}</key>{extra}<priority>{level}</priority>{params}</rule>",
            escape(repo),
            escape(key)
        ));
    }
    let language = if meta.language.is_empty() { "cpp" } else { &meta.language };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><profile><name>{}</name><language>{language}</language><rules>{body}</rules></profile>",
        escape(name)
    )
}
