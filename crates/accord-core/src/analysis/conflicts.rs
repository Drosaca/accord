//! Conflicts between Sonar rules and clang-tidy checks (port of the conflict part of rulemap
//! `analyze.py`): executed cases grouped per canonical pair, judged on the names the user enabled
//! with their effective options, plus the reviewed contradictions that have no executed case.
//!
//! `section(ctx)` returns the `conflicts` array of the analysis.
use super::params::{self, is_sonar, truthy, vstr, Env, OptFn};
use crate::Ctx;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

const FIGHTING: [&str; 4] = ["conflict_no_witness", "fix_conflict", "friction", "fix_breaks_build"];

/// Verdict name, an old verdicts file read with today's names.
fn canonical(v: &Value) -> Option<String> {
    match v.as_str() {
        Some("exclusive") => Some("conflict_no_witness".into()),
        Some(s) => Some(s.to_string()),
        None => None,
    }
}

fn status_order(s: &str) -> u8 {
    match s {
        "sans témoin compatible" | "prouvé" => 0,
        "correctif cassant" | "friction" => 1,
        "probable" => 2,
        _ => 3,
    }
}

/// not_reproduced because A already fires on before.cpp: not tested as written, not refuted.
fn not_tested(c: &Value) -> bool {
    c["verdict"] == "not_reproduced" && truthy(&c["observed"]["before"]["a"])
}

/// (strength, status) of an executed case.
fn verdict_status(c: &Value) -> (u8, &'static str) {
    let v = canonical(&c["verdict"]);
    let fighting = v.as_deref().map_or(false, |v| FIGHTING.contains(&v));
    if !fighting && truthy(&c["fix_breaks_build"]) {
        return (1, "correctif cassant");
    }
    if not_tested(c) {
        return (3, "non testé tel qu'écrit");
    }
    match v.as_deref() {
        Some("conflict_no_witness") => (0, "sans témoin compatible"),
        Some("fix_conflict") => (1, "prouvé"),
        Some("fix_breaks_build") => (1, "correctif cassant"),
        Some("friction") => (2, "friction"),
        Some("not_reproduced") => (3, "non reproduit"),
        Some("unproven") => (3, "non prouvé"),
        _ => (4, "non reproduit"),
    }
}

// ---- configgen helpers ------------------------------------------------------------------------

fn tokens(v: &str) -> BTreeSet<String> {
    v.split(';').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect()
}

fn parse_bool(v: &str, word_only: bool) -> Option<bool> {
    let s = v.trim().to_lowercase();
    match s.as_str() {
        "true" | "yes" | "on" => return Some(true),
        "false" | "no" | "off" => return Some(false),
        _ => {}
    }
    if !word_only {
        let body = s.strip_prefix(['+', '-']).unwrap_or(&s);
        if !body.is_empty() && body.bytes().all(|b| b.is_ascii_digit()) {
            return Some(body.bytes().any(|b| b != b'0'));
        }
    }
    None
}

/// The user's value `have` is the value `want`: booleans by meaning, lists by token set, else exact.
fn values_equal(want: &str, have: &str) -> bool {
    let (w, h) = (want.trim(), have.trim());
    if w == h {
        return true;
    }
    if let (Some(a), Some(b)) = (parse_bool(w, true), parse_bool(h, false)) {
        return a == b;
    }
    if w.contains(';') || h.contains(';') {
        return tokens(w) == tokens(h);
    }
    false
}

/// Would `have` reproduce a case that set `want`? None: cannot be told.
fn reproduces(key: &str, want: &str, have: &str) -> Option<bool> {
    let opt = key.rsplit('.').next().unwrap_or(key);
    if want.contains(';') || have.contains(';') || opt.ends_with("Operators") {
        return Some(!tokens(want).is_disjoint(&tokens(have)));
    }
    if opt.ends_with("Case") {
        return Some(want.trim() == have.trim());
    }
    let w = parse_bool(want, true)?;
    parse_bool(have, false).map(|h| w == h)
}

type Get<'a> = &'a dyn Fn(&str) -> Option<String>;

/// False only when every option of the case is set to a value that cannot reproduce it.
fn options_reproduce(options: &[(String, String)], get: Get) -> bool {
    if options.is_empty() {
        return true;
    }
    for (key, want) in options {
        match get(key) {
            None => return true,
            Some(have) => {
                if reproduces(key, want, &have) != Some(false) {
                    return true;
                }
            }
        }
    }
    false
}

fn resolve_satisfied(resolve: &[(String, String)], matches: &BTreeMap<String, String>, get: Get) -> bool {
    if resolve.is_empty() {
        return false;
    }
    for (key, want) in resolve {
        let Some(have) = get(key) else { return false };
        match matches.get(key) {
            Some(pat) => {
                if params::fullmatch(pat, &have) != Some(true) {
                    return false;
                }
            }
            None => {
                if !values_equal(want, &have) {
                    return false;
                }
            }
        }
    }
    true
}

fn pairs_of(v: &Value) -> Vec<(String, String)> {
    v.as_object().map(|o| o.iter().map(|(k, x)| (k.clone(), vstr(x))).collect()).unwrap_or_default()
}

// ---- evaluation -------------------------------------------------------------------------------

struct Tried {
    on: bool,
    na: String,
    nb: String,
    why: Option<String>,
    notes: BTreeMap<String, Vec<String>>,
    kind: Option<&'static str>,
}

struct Ev<'a> {
    env: &'a Env<'a>,
    naming_links: BTreeMap<(String, String), &'a Value>,
    styles: BTreeMap<String, params::StyleSet>,
    bad_params: BTreeSet<String>,
}

impl<'a> Ev<'a> {
    fn candidates(&self, x: &str) -> Vec<String> {
        if is_sonar(x) {
            return vec![x.to_string()];
        }
        self.env.names_of.get(x).cloned().unwrap_or_else(|| vec![x.to_string()])
    }

    fn naming_fmt(&self, link: &Value) -> Option<String> {
        let key = format!("{}.{}", vstr(&link["sonar"]), vstr(&link["param"]));
        if self.bad_params.contains(&key) {
            return None;
        }
        self.env.sonar(&key)
    }

    /// Is option `key` written in the user's files (else its value is a default)?
    fn user_set(&self, key: &str, chosen: &BTreeMap<String, String>) -> bool {
        if is_sonar(key.split('.').next().unwrap_or("")) {
            let (rule, param) = key.rsplit_once('.').unwrap_or((key, ""));
            return self.env.ctx.sonar.rules.get(rule).and_then(|p| p.get(param)).map_or(false, |v| !v.trim().is_empty());
        }
        let (check, o) = self.env.split_option(key);
        let name = chosen.get(&self.env.canon(&check)).cloned().unwrap_or(check);
        self.env.is_user(&name, &o)
    }

    #[allow(clippy::too_many_arguments)]
    fn evaluate(
        &self,
        a: &str,
        b: &str,
        options: &[(String, String)],
        resolve: &[(String, String)],
        case_keys: &[String],
        trigger: &[String],
        matches: &BTreeMap<String, String>,
    ) -> Tried {
        let env = self.env;
        let mut tried: Vec<Tried> = vec![];
        let link = self.naming_links.get(&(a.to_string(), b.to_string())).or_else(|| self.naming_links.get(&(b.to_string(), a.to_string())));
        for na in self.candidates(a) {
            for nb in self.candidates(b) {
                let mut chosen = BTreeMap::new();
                for (x, y) in [(a, &na), (b, &nb)] {
                    if !is_sonar(x) {
                        chosen.insert(x.to_string(), y.clone());
                    }
                }
                let get = |k: &str| env.lookup(&chosen, k);
                let mut notes = BTreeMap::new();
                for n in chosen.values() {
                    let own: Vec<String> = env
                        .own_defaults(n)
                        .into_iter()
                        .filter(|o| !case_keys.iter().any(|k| k.ends_with(&format!(".{o}"))))
                        .collect();
                    if !own.is_empty() {
                        notes.insert(n.clone(), own);
                    }
                }
                let mk = |on, why: Option<&str>, kind, notes| Tried {
                    on,
                    na: na.clone(),
                    nb: nb.clone(),
                    why: why.map(String::from),
                    notes,
                    kind,
                };
                if resolve_satisfied(resolve, matches, &get) {
                    let mine = resolve.iter().all(|(k, _)| self.user_set(k, &chosen));
                    tried.push(mk(false, Some("résolution déjà appliquée"), Some(if mine { "resolved" } else { "resolved_default" }), notes));
                    continue;
                }
                let fmt = link.and_then(|l| self.naming_fmt(l)).filter(|f| !f.is_empty());
                if let (Some(link), Some(fmt)) = (link, fmt.as_ref().filter(|f| params::regex(f).is_some())) {
                    let tidy_name = vstr(&link["tidy"]);
                    let tname = chosen.get(&tidy_name).cloned().unwrap_or(tidy_name);
                    let found = params::naming(link, fmt, &|o| env.tidy(&tname, o), &self.styles)
                        .iter()
                        .any(|x| x["refused"].as_array().map_or(false, |r| !r.is_empty()));
                    if found {
                        tried.push(mk(true, None, None, notes));
                    } else {
                        tried.push(mk(
                            false,
                            Some("nommage harmonisé : la regex Sonar accepte les noms que le correctif clang-tidy produit"),
                            Some("resolved"),
                            notes,
                        ));
                    }
                } else if !options_reproduce(options, &get) {
                    tried.push(mk(false, Some("la configuration effective ne reproduit pas les options du cas"), Some("not_applicable"), notes));
                } else if !trigger.iter().filter_map(|k| options.iter().find(|(o, _)| o == k)).all(|o| options_reproduce(std::slice::from_ref(o), &get)) {
                    let why = format!("la configuration effective ne reproduit pas l'option que le code du cas exerce ({})", trigger.join(", "));
                    tried.push(mk(false, Some(&why), Some("not_applicable"), notes));
                } else {
                    tried.push(mk(true, None, None, notes));
                }
            }
        }
        let i = tried.iter().position(|t| t.on).unwrap_or(0);
        tried.swap_remove(i)
    }
}

/// (trigger options, resolve_match) of a case: its own fields, else knowledge `params.case_semantics`.
fn case_semantics(c: &Value, kb: &Value) -> (Vec<String>, BTreeMap<String, String>) {
    let known = &kb["params"]["case_semantics"][vstr(&c["id"])];
    let trigger = if truthy(&c["trigger"]) { &c["trigger"] } else { &known["trigger"] };
    let rm = if truthy(&c["resolve_match"]) { &c["resolve_match"] } else { &known["resolve_match"] };
    (
        trigger.as_array().map(|a| a.iter().map(vstr).collect()).unwrap_or_default(),
        pairs_of(rm).into_iter().collect(),
    )
}

fn set_inactive(row: &mut Map<String, Value>, t: &Tried) {
    row.insert("why".into(), json!(t.why));
    row.insert("inactive".into(), json!(if t.kind == Some("resolved_default") { Some("resolved") } else { t.kind }));
    if t.kind == Some("resolved_default") {
        row.insert("resolved_by_default".into(), json!(true));
    }
}

fn pair_key(a: &str, b: &str) -> (String, String) {
    if a <= b { (a.to_string(), b.to_string()) } else { (b.to_string(), a.to_string()) }
}

/// Canonical pairs grouped as the analysis does (`true`: the group holds executed cases), in
/// discovery order. Needed by the coverage counts.
pub fn groups(ctx: &Ctx) -> Vec<((String, String), bool)> {
    groups_with(ctx, &super::effective::option).into_iter().map(|(k, items)| (k, !items.is_empty())).collect()
}

type Group<'v> = ((String, String), Vec<(String, String, &'v Value)>);

fn groups_with<'v>(ctx: &'v Ctx, opt: OptFn<'v>) -> Vec<Group<'v>> {
    let env = Env::new(ctx, opt);
    case_groups(&env, ctx.kb.kb["cases"].as_array().map(|a| a.iter().collect()).unwrap_or_default())
}

fn case_groups<'v>(env: &Env, cases: Vec<&'v Value>) -> Vec<Group<'v>> {
    let active = |x: &str| if is_sonar(x) { env.pairable.contains(x) } else { env.tidy_set.contains(x) };
    let mut out: Vec<Group<'v>> = vec![];
    for c in cases {
        let id = vstr(&c["id"]);
        if id.starts_with("param-") || matches!(c["kind"].as_str(), Some("measure") | Some("param")) || c["verdict"] == "invalid" {
            continue;
        }
        let canon = |x: &Value| {
            let x = vstr(x);
            if is_sonar(&x) { x } else { env.canon(&x) }
        };
        let (a, b) = (canon(&c["a"]), canon(&c["b"]));
        if a == b || !(active(&a) && active(&b)) {
            continue;
        }
        let key = pair_key(&a, &b);
        match out.iter_mut().find(|g| g.0 == key) {
            Some(g) => g.1.push((a, b, c)),
            None => out.push((key, vec![(a, b, c)])),
        }
    }
    out
}

pub fn section_with(ctx: &Ctx, opt: OptFn) -> Value {
    let env = Env::new(ctx, opt);
    let kb = env.kb;
    let ev = Ev {
        env: &env,
        naming_links: kb["params"]["links"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|l| l["type"] == "naming")
            .map(|l| ((vstr(&l["sonar"]), vstr(&l["tidy"])), l))
            .collect(),
        styles: params::styles_of(kb),
        bad_params: env.bad_params(),
    };
    let active = |x: &str| if is_sonar(x) { env.pairable.contains(x) } else { env.tidy_set.contains(x) };
    let cases: Vec<&Value> = kb["cases"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    let mut groups = case_groups(&env, cases);
    let mut conflicts: Vec<(u8, String, String, Value)> = vec![];

    for (_, items) in groups.iter_mut() {
        items.sort_by(|x, y| (verdict_status(x.2).0, vstr(&x.2["id"])).cmp(&(verdict_status(y.2).0, vstr(&y.2["id"]))));
        let mut rows = vec![];
        for (a, b, c) in items.iter() {
            // a case that showed no conflict suggests no resolution
            let fighting = canonical(&c["verdict"]).map_or(false, |v| FIGHTING.contains(&v.as_str()));
            let resolve_v = if fighting && c["resolve"].is_object() { c["resolve"].clone() } else { json!({}) };
            let resolve = pairs_of(&resolve_v);
            let options = pairs_of(&c["options"]);
            let keys: Vec<String> = options.iter().chain(resolve.iter()).map(|(k, _)| k.clone()).collect();
            let (trigger, matches) = case_semantics(c, kb);
            let t = ev.evaluate(a, b, &options, &resolve, &keys, &trigger, &matches);
            rows.push((t, *c, resolve_v, matches));
        }
        let i = rows.iter().position(|r| r.0.on).unwrap_or(0);
        let (t, best, resolve_v, matches) = rows.swap_remove(i);
        let (_, status) = verdict_status(best);
        let verdict = canonical(&best["verdict"]);
        let mut row = Map::new();
        row.insert("a".into(), json!(t.na));
        row.insert("b".into(), json!(t.nb));
        row.insert("status".into(), json!(status));
        row.insert("verdict".into(), json!(verdict));
        row.insert("active".into(), json!(t.on));
        row.insert("resolve".into(), resolve_v);
        row.insert("cases".into(), json!(items.iter().map(|it| it.2["id"].clone()).collect::<Vec<_>>()));
        row.insert("controlled".into(), json!(truthy(&best["controlled"])));
        if !matches.is_empty() {
            row.insert("resolve_match".into(), json!(matches));
        }
        if not_tested(best) {
            row.insert("not_tested_as_written".into(), json!(true));
        }
        let obs = &best["observed"];
        if matches!(verdict.as_deref(), Some("fix_conflict") | Some("conflict_no_witness")) {
            if obs.get("fixed").is_some() || obs.get("after").is_some() {
                row.insert("fix".into(), json!(if obs.get("fixed").is_some() { "auto" } else { "manual" }));
            }
            let both = &obs["both"];
            row.insert("both".into(), json!(truthy(both) && both["a"] == false && both["b"] == false));
            if !best["converges"].is_null() {
                row.insert("converges".into(), json!(truthy(&best["converges"])));
            }
        }
        if !t.on {
            set_inactive(&mut row, &t);
        }
        if !t.notes.is_empty() {
            row.insert("alias_own_defaults".into(), json!(t.notes));
        }
        if truthy(&best["fix_breaks_build"]) {
            row.insert("fix_breaks_build".into(), json!(true));
            let by = if truthy(&best["fix_breaks_build_by"]) { best["fix_breaks_build_by"].clone() } else { json!(["b"]) };
            row.insert("fix_breaks_build_by".into(), by);
        }
        conflicts.push((status_order(status), t.na.clone(), t.nb.clone(), Value::Object(row)));
    }

    // reviewed contradictions without an executed case
    let fixes = &kb["extras"]["conflict_fixes"];
    for m in kb["mapping"].as_array().into_iter().flatten() {
        let tidy = vstr(&m["tidy"]);
        if m["relation"] != "contradicts" || m["status"] != "confirmed" || m["tidy"].as_str().map_or(true, str::is_empty) {
            continue;
        }
        let (a, b) = (vstr(&m["sonar"]), env.canon(&tidy));
        let key = pair_key(&a, &b);
        if groups.iter().any(|g| g.0 == key) || !(active(&a) && active(&b)) {
            continue;
        }
        groups.push((key, vec![]));
        let resolve_v = fixes[format!("{a}|{tidy}")]["tidy_options"].clone();
        let resolve_v = if resolve_v.is_object() { resolve_v } else { json!({}) };
        let resolve = pairs_of(&resolve_v);
        let keys: Vec<String> = resolve.iter().map(|(k, _)| k.clone()).collect();
        let t = ev.evaluate(&a, &b, &[], &resolve, &keys, &[], &BTreeMap::new());
        let mut row = Map::new();
        row.insert("a".into(), json!(t.na));
        row.insert("b".into(), json!(t.nb));
        row.insert("status".into(), json!("probable"));
        row.insert("verdict".into(), Value::Null);
        row.insert("active".into(), json!(t.on));
        row.insert("resolve".into(), resolve_v);
        row.insert("cases".into(), json!([]));
        row.insert("controlled".into(), Value::Null);
        if !t.on {
            set_inactive(&mut row, &t);
        }
        if !t.notes.is_empty() {
            row.insert("alias_own_defaults".into(), json!(t.notes));
        }
        conflicts.push((status_order("probable"), t.na.clone(), t.nb.clone(), Value::Object(row)));
    }
    conflicts.sort_by(|x, y| (x.0, &x.1, &x.2).cmp(&(y.0, &y.1, &y.2)));
    Value::Array(conflicts.into_iter().map(|c| c.3).collect())
}

/// The `conflicts` array of the analysis.
pub fn section(ctx: &Ctx) -> Value {
    section_with(ctx, &super::effective::option)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Enabled, Kb, SonarProfile, TidyConfig};

    /// Same semantics as effective::option: user value, else tidy defaults, else Sonar defaults.
    fn local_option(ctx: &Ctx, key: &str) -> Option<String> {
        let kb = &ctx.kb.kb;
        if is_sonar(key.split('.').next().unwrap_or("")) {
            let (rule, param) = key.rsplit_once('.')?;
            let v = ctx.sonar.rules.get(rule).and_then(|p| p.get(param)).filter(|v| !v.trim().is_empty());
            return v.cloned().or_else(|| kb["sonar_defaults"][rule][param].as_str().map(String::from));
        }
        if let Some(v) = ctx.tidy.options.get(key) {
            return Some(v.clone());
        }
        Some(kb["tidy_defaults"][key].as_str().unwrap_or("").to_string())
    }

    fn mini_kb(kb: Value) -> Kb {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/mini-bundle.json")).unwrap();
        let mut k = Kb::from_json(&text).unwrap();
        k.kb = kb;
        k
    }

    fn base_kb(case: Value) -> Value {
        json!({
            "tidy": {"chk-b": {"alias_of": null, "options": []}, "chk-b-alias": {"alias_of": "chk-b", "options": []}},
            "tidy_defaults": {"chk-b.Fix": "false", "chk-b.Opt": "true", "chk-b-alias.Fix": "true", "chk-b-alias.Opt": "true"},
            "tidy_global": [], "sonar_defaults": {}, "sonar_meta": {"templates": [], "params": {}},
            "sonar_keys": ["cpp:S1"], "mapping": [], "extras": {}, "params": {},
            "cases": [case],
        })
    }

    fn case(verdict: &str) -> Value {
        json!({"id": "c1", "a": "cpp:S1", "b": "chk-b", "verdict": verdict, "controlled": true,
               "options": {"chk-b.Opt": "true"}, "resolve": {"chk-b.Fix": "true"},
               "observed": {"fixed": {}, "both": {"a": false, "b": false}}})
    }

    fn run(kbv: Value, user: &[(&str, &str)], enabled: &[&str]) -> Vec<Value> {
        let kb = mini_kb(kbv);
        let sonar = SonarProfile { name: "p".into(), rules: [("cpp:S1".to_string(), BTreeMap::new())].into() };
        let tidy = TidyConfig { options: user.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), ..Default::default() };
        let en = Enabled { enabled: enabled.iter().map(|s| s.to_string()).collect(), unmatched: vec![] };
        let ctx = Ctx { kb: &kb, sonar: &sonar, tidy: &tidy, enabled: &en };
        section_with(&ctx, &local_option).as_array().unwrap().clone()
    }

    #[test]
    fn test_option_satisfied_inactive() {
        // user wrote the resolving value: resolved, not by default
        let r = run(base_kb(case("fix_conflict")), &[("chk-b.Fix", "true")], &["chk-b"]);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0]["active"], false);
        assert_eq!(r[0]["inactive"], "resolved");
        assert_eq!(r[0]["why"], "résolution déjà appliquée");
        assert!(r[0].get("resolved_by_default").is_none());
        assert_eq!(r[0]["status"], "prouvé");
        assert_eq!(r[0]["fix"], "auto");
        assert_eq!(r[0]["both"], true);
        // value only comes from the tidy default
        let mut kb = base_kb(case("fix_conflict"));
        kb["tidy_defaults"]["chk-b.Fix"] = json!("true");
        let r = run(kb, &[], &["chk-b"]);
        assert_eq!((r[0]["active"].clone(), r[0]["inactive"].clone(), r[0]["resolved_by_default"].clone()), (json!(false), json!("resolved"), json!(true)));
        // resolving value not applied: conflict stays active
        let r = run(base_kb(case("fix_conflict")), &[], &["chk-b"]);
        assert_eq!(r[0]["active"], true);
        assert!(r[0].get("inactive").is_none());
        // the case options are not reproduced
        let r = run(base_kb(case("fix_conflict")), &[("chk-b.Opt", "false")], &["chk-b"]);
        assert_eq!((r[0]["active"].clone(), r[0]["inactive"].clone()), (json!(false), json!("not_applicable")));
    }

    #[test]
    fn test_trigger_and_statuses() {
        let mut c = case("fix_conflict");
        c["options"] = json!({"chk-b.Opt": "true", "chk-b.Other": "true"});
        c["trigger"] = json!(["chk-b.Opt"]);
        let mut kb = base_kb(c);
        kb["tidy_defaults"]["chk-b.Other"] = json!("true");
        let r = run(kb.clone(), &[("chk-b.Opt", "false")], &["chk-b"]);
        assert_eq!(r[0]["inactive"], "not_applicable");
        assert!(r[0]["why"].as_str().unwrap().contains("exerce (chk-b.Opt)"));
        // not tested as written, and a non-fighting build break
        let mut nt = case("not_reproduced");
        nt["observed"] = json!({"before": {"a": true}});
        let r = run(base_kb(nt), &[], &["chk-b"]);
        assert_eq!(r[0]["status"], "non testé tel qu'écrit");
        assert_eq!(r[0]["not_tested_as_written"], true);
        assert_eq!(r[0]["resolve"], json!({}));
        let mut fb = case("unproven");
        fb["fix_breaks_build"] = json!(true);
        let r = run(base_kb(fb), &[], &["chk-b"]);
        assert_eq!((r[0]["status"].clone(), r[0]["fix_breaks_build_by"].clone()), (json!("correctif cassant"), json!(["b"])));
        // inactive rule: no row
        assert!(run(base_kb(case("friction")), &[], &[]).is_empty());
    }

    #[test]
    fn test_alias_and_contradiction() {
        // alias enabled: the row names the alias and reports its own defaults
        let mut kb = base_kb(case("fix_conflict"));
        kb["tidy_defaults"]["chk-b.Zed"] = json!("true");
        kb["tidy_defaults"]["chk-b-alias.Zed"] = json!("false");
        let r = run(kb, &[], &["chk-b-alias"]);
        assert_eq!(r[0]["b"], "chk-b-alias");
        // Fix is a case option (filtered out); Zed differs and is reported
        assert_eq!(r[0]["alias_own_defaults"], json!({"chk-b-alias": ["Zed"]}));
        // reviewed contradiction without case: probable
        let mut kb = base_kb(case("fix_conflict"));
        kb["cases"] = json!([]);
        kb["mapping"] = json!([{"sonar": "cpp:S1", "tidy": "chk-b", "relation": "contradicts", "status": "confirmed"}]);
        kb["extras"] = json!({"conflict_fixes": {"cpp:S1|chk-b": {"tidy_options": {"chk-b.Fix": "true"}}}});
        let r = run(kb, &[], &["chk-b"]);
        assert_eq!((r[0]["status"].clone(), r[0]["active"].clone(), r[0]["verdict"].clone()), (json!("probable"), json!(true), Value::Null));
        assert_eq!(r[0]["resolve"], json!({"chk-b.Fix": "true"}));
    }

    #[test]
    fn test_resolve_match_regex() {
        let mut c = case("fix_conflict");
        c["resolve"] = json!({"chk-b.Free": "x"});
        c["resolve_match"] = json!({"chk-b.Free": "a.*z"});
        c["options"] = json!({});
        let r = run(base_kb(c), &[("chk-b.Free", "abcz")], &["chk-b"]);
        assert_eq!((r[0]["active"].clone(), r[0]["resolve_match"].clone()), (json!(false), json!({"chk-b.Free": "a.*z"})));
    }

    #[test]
    fn test_embedded_kb_smoke() {
        // every Sonar rule and every tidy check enabled: runs end to end on the real bundle
        let kb = Kb::embedded();
        let sonar = SonarProfile {
            name: "all".into(),
            rules: kb.kb["sonar_keys"].as_array().unwrap().iter().map(|k| (vstr(k), BTreeMap::new())).collect(),
        };
        let tidy = TidyConfig::default();
        let en = Enabled { enabled: kb.kb["tidy"].as_object().unwrap().keys().cloned().collect(), unmatched: vec![] };
        let ctx = Ctx { kb: &kb, sonar: &sonar, tidy: &tidy, enabled: &en };
        let rows = section_with(&ctx, &local_option);
        assert!(rows.as_array().unwrap().len() >= 54);
        let p = params::section_with(&ctx, &local_option);
        assert!(p["params"].is_array() && p["params_uncompared"].is_array());
    }
}
