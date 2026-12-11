//! Links between Sonar rule parameters and clang-tidy options (port of rulemap `params.py` and the
//! parameter part of `analyze.py`), plus the analysis environment shared with `conflicts`.
//!
//! `section(ctx)` returns `{"params": [...], "params_uncompared": [...]}` (the two keys of the Python
//! analysis). Effective option values come from `effective::option`; every function also has a
//! `*_with` variant taking the option function, so tests can inject their own.
use crate::Ctx;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Effective option value: tidy `check.option` (user, else clang-tidy default) or Sonar `rule.param`.
pub type OptFn<'a> = &'a dyn Fn(&Ctx, &str) -> Option<String>;

pub const NO_CONSTRAINT: &str = "aNy_CasE";
const SAMPLES: [&str; 14] = [
    "foo", "fooBar", "fooBarBaz", "x", "xY", "x_y", "a1", "vec2Norm", "get2D", "getURL", "parseHTTPRequest",
    "HTTP", "XMLHttpRequest", "Foo_bar",
];
const POSIX: [(&str, &str); 7] = [
    ("[:alpha:]", "a-zA-Z"),
    ("[:digit:]", "0-9"),
    ("[:alnum:]", "a-zA-Z0-9"),
    ("[:upper:]", "A-Z"),
    ("[:lower:]", "a-z"),
    ("[:space:]", r"\s"),
    ("[:punct:]", r"!-/:-@\[-`{-~"),
];

pub fn is_sonar(rule: &str) -> bool {
    rule.contains(':')
}

/// Python `str(v)` for the JSON scalars of the knowledge base.
pub fn vstr(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Null => "None".into(),
        other => other.to_string(),
    }
}

/// Python truthiness of a JSON value.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(true),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

pub fn style(words: &[&str], case: &str) -> Option<String> {
    let cap: Vec<String> = words
        .iter()
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
                None => String::new(),
            }
        })
        .collect();
    Some(match case {
        "lower_case" => words.join("_"),
        "UPPER_CASE" => words.iter().map(|w| w.to_uppercase()).collect::<Vec<_>>().join("_"),
        "camelBack" => format!("{}{}", words[0], cap[1..].concat()),
        "CamelCase" => cap.concat(),
        "camel_Snake_Back" => std::iter::once(words[0].to_string()).chain(cap[1..].iter().cloned()).collect::<Vec<_>>().join("_"),
        "Camel_Snake_Case" => cap.join("_"),
        _ => return None,
    })
}

#[derive(Debug, Clone)]
pub struct StyleSet {
    pub produced: Vec<String>,
    pub kept: Vec<String>,
}

fn fallback_styles() -> BTreeMap<String, StyleSet> {
    let words: [&[&str]; 8] = [
        &["foo"], &["foo", "bar"], &["foo", "bar", "baz"], &["x"], &["x", "y"], &["a1"], &["vec2", "norm"],
        &["get", "url"],
    ];
    ["lower_case", "UPPER_CASE", "camelBack", "CamelCase", "camel_Snake_Back", "Camel_Snake_Case"]
        .iter()
        .map(|c| (c.to_string(), StyleSet { produced: words.iter().filter_map(|w| style(w, c)).collect(), kept: vec![] }))
        .collect()
}

/// Measured styles of knowledge `params.naming_styles`; the fallback when it has none.
pub fn styles_of(kb: &Value) -> BTreeMap<String, StyleSet> {
    let mut out = BTreeMap::new();
    if let Some(m) = kb["params"]["naming_styles"].as_object() {
        for (k, v) in m {
            let list = |f: &str| -> Vec<String> {
                v[f].as_array().map(|a| a.iter().map(vstr).collect()).unwrap_or_default()
            };
            out.insert(k.clone(), StyleSet { produced: list("produced"), kept: list("kept") });
        }
    }
    if out.is_empty() { fallback_styles() } else { out }
}

/// Compiled Sonar format (POSIX classes translated); None when it cannot be read.
pub fn regex(fmt: &str) -> Option<Regex> {
    let mut f = fmt.to_string();
    for (k, v) in POSIX {
        f = f.replace(k, v);
    }
    Regex::new(&f).ok()
}

/// Python `re.fullmatch`.
pub fn fullmatch(pat: &str, text: &str) -> Option<bool> {
    Regex::new(&format!("^(?:{pat})$")).ok().map(|r| r.is_match(text))
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Integer of a Sonar parameter value (optional sign, decimal digits).
pub fn num(v: Option<&str>) -> Option<i128> {
    let t = v?.trim();
    let body = t.strip_prefix(['+', '-']).unwrap_or(t);
    if all_digits(body) { t.parse().ok() } else { None }
}

/// Integer option as clang-tidy reads it (`-?[0-9]+`).
pub fn tidy_int(v: Option<&str>) -> Option<i128> {
    let t = v?.trim();
    let body = t.strip_prefix('-').unwrap_or(t);
    if all_digits(body) { t.parse().ok() } else { None }
}

fn unset(v: &Option<String>) -> bool {
    match v {
        None => true,
        Some(s) => {
            let l = s.trim().to_lowercase();
            l.is_empty() || l == "none"
        }
    }
}

fn val(v: Option<String>) -> String {
    if unset(&v) { String::new() } else { v.unwrap() }
}

// ---------------------------------------------------------------------------------------------
// Environment shared by conflicts and params
// ---------------------------------------------------------------------------------------------

pub struct Env<'a> {
    pub ctx: &'a Ctx<'a>,
    pub opt: OptFn<'a>,
    pub kb: &'a Value,
    pub catalog: &'a Value,
    /// primary check -> enabled names, the primary itself first
    pub names_of: BTreeMap<String, Vec<String>>,
    pub tidy_set: BTreeSet<String>,
    pub sonar_set: BTreeSet<String>,
    pub pairable: BTreeSet<String>,
}

impl<'a> Env<'a> {
    pub fn new(ctx: &'a Ctx<'a>, opt: OptFn<'a>) -> Env<'a> {
        let kb = &ctx.kb.kb;
        let catalog = &kb["tidy"];
        let mut env = Env {
            ctx,
            opt,
            kb,
            catalog,
            names_of: BTreeMap::new(),
            tidy_set: BTreeSet::new(),
            sonar_set: ctx.sonar.rules.keys().cloned().collect(),
            pairable: BTreeSet::new(),
        };
        let mut names: Vec<String> = ctx.enabled.enabled.clone();
        names.sort();
        names.dedup();
        names.sort_by_key(|n| (*n != env.canon(n), n.clone()));
        for n in &names {
            let c = env.canon(n);
            env.names_of.entry(c.clone()).or_default().push(n.clone());
            env.tidy_set.insert(c);
        }
        let templates: BTreeSet<&str> =
            kb["sonar_meta"]["templates"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
        env.pairable = env.sonar_set.iter().filter(|k| !templates.contains(k.as_str())).cloned().collect();
        env
    }

    pub fn canon(&self, n: &str) -> String {
        self.catalog[n]["alias_of"].as_str().map(String::from).unwrap_or_else(|| n.to_string())
    }

    pub fn tidy_opts(&self) -> &BTreeMap<String, String> {
        &self.ctx.tidy.options
    }

    /// Effective value of option `o` for the enabled check name `name`.
    pub fn tidy(&self, name: &str, o: &str) -> Option<String> {
        (self.opt)(self.ctx, &format!("{name}.{o}"))
    }

    /// Effective value of a Sonar `rule.param` key (profile value, else the default).
    pub fn sonar(&self, key: &str) -> Option<String> {
        (self.opt)(self.ctx, key)
    }

    pub fn is_user(&self, name: &str, o: &str) -> bool {
        let opts = self.tidy_opts();
        opts.contains_key(&format!("{name}.{o}"))
            || (self.kb["tidy_global"].as_array().map_or(false, |g| g.iter().any(|x| x.as_str() == Some(o))) && opts.contains_key(o))
    }

    /// (check, option) of a tidy option key: the longest catalog check followed by '.' or ':'.
    pub fn split_option(&self, key: &str) -> (String, String) {
        let mut best = None;
        for (i, ch) in key.char_indices() {
            if (ch == '.' || ch == ':') && !self.catalog[&key[..i]].is_null() {
                best = Some(i);
            }
        }
        match best {
            Some(i) => (key[..i].to_string(), key[i + 1..].to_string()),
            None => match key.split_once('.') {
                Some((a, b)) => (a.to_string(), b.to_string()),
                None => (key.to_string(), String::new()),
            },
        }
    }

    /// Option values of any key: Sonar `rule.param`, or tidy options read under the name `chosen` picks.
    pub fn lookup(&self, chosen: &BTreeMap<String, String>, key: &str) -> Option<String> {
        if is_sonar(key.split('.').next().unwrap_or("")) {
            return self.sonar(key);
        }
        let (check, o) = self.split_option(key);
        let c = self.canon(&check);
        let name = chosen.get(&c).cloned().unwrap_or(check);
        self.tidy(&name, &o)
    }

    /// Options whose clang-tidy default differs between the alias `name` and its primary check and
    /// that the user does not set on the alias.
    pub fn own_defaults(&self, name: &str) -> Vec<String> {
        let primary = self.canon(name);
        let defaults = match self.kb["tidy_defaults"].as_object() {
            Some(d) if !d.is_empty() => d,
            _ => return vec![],
        };
        if primary == name {
            return vec![];
        }
        let (pn, pp) = (format!("{name}."), format!("{primary}."));
        let mut opts = BTreeSet::new();
        for k in defaults.keys() {
            if let Some(o) = k.strip_prefix(&pn) {
                opts.insert(o.to_string());
            }
            if let Some(o) = k.strip_prefix(&pp) {
                opts.insert(o.to_string());
            }
        }
        opts.into_iter()
            .filter(|o| {
                !self.tidy_opts().contains_key(&format!("{name}.{o}"))
                    && defaults.get(&format!("{name}.{o}")) != defaults.get(&format!("{primary}.{o}"))
            })
            .collect()
    }

    /// `rule.param` keys of the profile whose value is unusable (listed under unknown sonar_params).
    pub fn bad_params(&self) -> BTreeSet<String> {
        let known: BTreeSet<&str> =
            self.kb["sonar_keys"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect()).unwrap_or_default();
        let mut out = BTreeSet::new();
        for (k, rule) in &self.ctx.sonar.rules {
            if !known.contains(k.as_str()) {
                continue;
            }
            let Some(types) = self.kb["sonar_meta"]["params"][k].as_object() else { continue };
            for (param, value) in rule {
                let v = value.trim();
                let bad = if !types.contains_key(param) {
                    true
                } else if v.is_empty() {
                    false
                } else {
                    let t = types[param].as_str().unwrap_or("").to_uppercase();
                    (t == "INTEGER" && num(Some(v)).is_none())
                        || (t == "BOOLEAN" && !matches!(v.to_lowercase().as_str(), "true" | "false"))
                        || (param == "format" && regex(v).is_none())
                };
                if bad {
                    out.insert(format!("{k}.{param}"));
                }
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------------------------
// Links
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Situation {
    pub id: String,
    pub label: String,
    pub kinds: Vec<String>,
}

pub fn situations(link: &Value) -> Vec<Situation> {
    let strs = |v: &Value| -> Vec<String> { v.as_array().map(|a| a.iter().map(vstr).collect()).unwrap_or_default() };
    if let Some(s) = link["situations"].as_array().filter(|s| !s.is_empty()) {
        return s
            .iter()
            .map(|x| Situation { id: vstr(&x["id"]), label: vstr(&x["label"]), kinds: strs(&x["kinds"]) })
            .collect();
    }
    strs(&link["kinds"]).into_iter().map(|k| Situation { id: k.clone(), label: k.clone(), kinds: vec![k] }).collect()
}

/// clang-tidy uses a kind as soon as one of its style options is given.
fn kind_set(get: &dyn Fn(&str) -> Option<String>, kind: &str) -> bool {
    ["Case", "Prefix", "Suffix", "IgnoredRegexp", "HungarianPrefix"].iter().any(|p| !unset(&get(&format!("{kind}{p}"))))
}

fn hungarian_on(h: &Option<String>) -> bool {
    !unset(h) && h.as_ref().unwrap().trim().to_lowercase() != "off"
}

/// Kind clang-tidy applies to the situation when it checks names there, else None.
pub fn checked_kind(sit: &Situation, get: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let kind = sit.kinds.iter().find(|k| kind_set(get, k))?;
    let case = get(&format!("{kind}Case"));
    let checks = (!unset(&case) && case.as_ref().unwrap().trim() != NO_CONSTRAINT)
        || !unset(&get(&format!("{kind}Prefix")))
        || !unset(&get(&format!("{kind}Suffix")))
        || hungarian_on(&get(&format!("{kind}HungarianPrefix")));
    checks.then(|| kind.clone())
}

/// Naming mismatches of one link; `get(option)` is the effective readability-identifier-naming option.
pub fn naming(link: &Value, fmt: &str, get: &dyn Fn(&str) -> Option<String>, styles: &BTreeMap<String, StyleSet>) -> Vec<Value> {
    let rx = if fmt.is_empty() { None } else { regex(fmt) };
    let Some(rx) = rx else { return vec![] };
    struct G {
        key: (String, String, String, String, String),
        entry: Map<String, Value>,
        sits: Vec<String>,
        skip: bool,
    }
    let mut groups: Vec<G> = vec![];
    let link_tidy = vstr(&link["tidy"]);
    for sit in situations(link) {
        let Some(kind) = sit.kinds.iter().find(|k| kind_set(get, k)).cloned() else { continue };
        let case = val(get(&format!("{kind}Case"))).trim().to_string();
        let prefix = val(get(&format!("{kind}Prefix")));
        let suffix = val(get(&format!("{kind}Suffix")));
        let ignored = val(get(&format!("{kind}IgnoredRegexp")));
        let hungarian = get(&format!("{kind}HungarianPrefix"));
        let key = (kind.clone(), case.clone(), prefix.clone(), suffix.clone(), ignored.clone());
        if let Some(g) = groups.iter_mut().find(|g| g.key == key) {
            g.sits.push(sit.label);
            continue;
        }
        let mut entry = Map::new();
        entry.insert("type".into(), json!("naming"));
        entry.insert("sonar".into(), link["sonar"].clone());
        entry.insert("tidy".into(), json!(format!("{link_tidy}.{kind}")));
        entry.insert("style".into(), json!(if case.is_empty() { NO_CONSTRAINT } else { &case }));
        entry.insert("prefix".into(), json!(prefix));
        entry.insert("suffix".into(), json!(suffix));
        entry.insert("regex".into(), json!(fmt));
        entry.insert("refused".into(), json!([]));
        entry.insert("refused_kept".into(), json!([]));
        let mut g = G { key, entry, sits: vec![sit.label.clone()], skip: false };
        if hungarian_on(&hungarian) {
            g.entry.insert("unchecked".into(), json!("notation hongroise non modélisée : noms non comparés"));
            groups.push(g);
            continue;
        }
        if !case.is_empty() && case != NO_CONSTRAINT && !styles.contains_key(&case) {
            g.entry.insert("unchecked".into(), json!(format!("style {case} non modélisé : noms non comparés")));
            groups.push(g);
            continue;
        }
        let (produced, kept): (Vec<String>, Vec<String>) = if case.is_empty() || case == NO_CONSTRAINT {
            if prefix.is_empty() && suffix.is_empty() {
                g.skip = true;
                groups.push(g);
                continue;
            }
            (SAMPLES.iter().map(|s| s.to_string()).collect(), vec![])
        } else {
            (styles[&case].produced.clone(), styles[&case].kept.clone())
        };
        let ign = if ignored.is_empty() { None } else { Regex::new(&format!("^(?:{ignored})$")).ok() };
        let build = |xs: &Vec<String>| -> Vec<String> {
            xs.iter().map(|n| format!("{prefix}{n}{suffix}")).filter(|n| ign.as_ref().map_or(true, |r| !r.is_match(n))).collect()
        };
        let refused: BTreeSet<String> = build(&produced).into_iter().filter(|n| !rx.is_match(n)).collect();
        let refused_kept: BTreeSet<String> =
            build(&kept).into_iter().filter(|n| !rx.is_match(n)).filter(|n| !refused.contains(n)).collect();
        g.entry.insert("refused".into(), json!(refused));
        g.entry.insert("refused_kept".into(), json!(refused_kept));
        groups.push(g);
    }
    groups
        .into_iter()
        .filter(|g| {
            !g.skip
                && (g.entry["refused"].as_array().map_or(false, |a| !a.is_empty())
                    || g.entry["refused_kept"].as_array().map_or(false, |a| !a.is_empty())
                    || g.entry.contains_key("unchecked"))
        })
        .map(|mut g| {
            g.entry.insert("situations".into(), json!(g.sits));
            Value::Object(g.entry)
        })
        .collect()
}

fn links(kb: &Value) -> Vec<&Value> {
    kb["params"]["links"].as_array().map(|a| a.iter().collect()).unwrap_or_default()
}

pub fn sonar_param(env: &Env, rule: &str, param: &str) -> Option<String> {
    env.ctx.sonar.rules.get(rule).and_then(|p| p.get(param)).cloned()
}

pub fn sonar_default(kb: &Value, rule: &str, param: &str) -> Option<String> {
    kb["sonar_defaults"][rule][param].as_str().map(String::from)
}

fn param_value(env: &Env, link: &Value) -> Option<String> {
    let (rule, param) = (vstr(&link["sonar"]), vstr(&link["param"]));
    match sonar_param(env, &rule, &param) {
        Some(v) if !v.trim().is_empty() => Some(v),
        _ => sonar_default(env.kb, &rule, &param),
    }
}

fn threshold(env: &Env, link: &Value, get: &dyn Fn(&str) -> Option<String>, obs: &BTreeMap<String, String>) -> Option<Value> {
    let (rule, param) = (vstr(&link["sonar"]), vstr(&link["param"]));
    let raw = sonar_param(env, &rule, &param);
    let sval = match raw {
        Some(v) if !v.trim().is_empty() => {
            if num(Some(&v)).is_none() {
                return None; // invalid Sonar value: listed under the unknown entries, never compared
            }
            Some(v)
        }
        _ => sonar_default(env.kb, &rule, &param),
    };
    let option = vstr(&link["option"]);
    let tidy_default = link["tidy_default"].as_str().map(String::from);
    let mut tval = get(&option);
    if tval.is_none() {
        tval = tidy_default.clone();
    }
    let mut invalid = None;
    if !unset(&tval) && tidy_int(tval.as_deref()).is_none() {
        invalid = tval.clone();
        tval = tidy_default;
    }
    if unset(&tval) {
        tval = None;
    }
    let (s, t) = (num(sval.as_deref()), tidy_int(tval.as_deref()));
    let offset = link["offset"].as_i64().unwrap_or(0) as i128;
    let equivalent = s.map(|s| s + offset);
    if t.is_some() && equivalent.is_some() && t == equivalent {
        return None;
    }
    let case = link["case"].as_str().map(String::from);
    let mut out = json!({
        "type": "threshold", "sonar": rule, "param": param,
        "sonar_value": sval, "tidy": format!("{}.{}", vstr(&link["tidy"]), option),
        "tidy_value": tval, "equivalent_tidy": equivalent.map(|e| e.to_string()),
        "same_values": s.is_some() && s == t,
        "condition": link["condition"].as_str().unwrap_or(""),
        "observation": case.as_ref().and_then(|c| obs.get(c)).cloned().unwrap_or_default(),
        "case": case,
    });
    if let Some(i) = invalid {
        out["tidy_invalid"] = json!(i);
    }
    Some(out)
}

/// Mismatches for every link whose Sonar rule and tidy check are both enabled.
pub fn mismatches(env: &Env) -> Vec<Value> {
    let obs: BTreeMap<String, String> = env.kb["cases"]
        .as_array()
        .map(|a| a.iter().map(|c| (vstr(&c["id"]), c["note"].as_str().unwrap_or("").to_string())).collect())
        .unwrap_or_default();
    let styles = styles_of(env.kb);
    let mut res = vec![];
    for link in links(env.kb) {
        let (sonar, tidy) = (vstr(&link["sonar"]), vstr(&link["tidy"]));
        if !env.ctx.sonar.rules.contains_key(&sonar) || !env.tidy_set.contains(&tidy) {
            continue;
        }
        let names = env.names_of.get(&tidy).cloned().unwrap_or_else(|| vec![tidy.clone()]);
        let get = |o: &str| -> Option<String> {
            let found = names.iter().filter_map(|n| env.tidy_opts().get(&format!("{n}.{o}"))).last();
            found.cloned().or_else(|| env.tidy(&names[0], o))
        };
        if link["type"] == "threshold" {
            if let Some(m) = threshold(env, link, &get, &obs) {
                res.push(m);
            }
        } else {
            // an unreadable format makes `naming` return nothing, so no bad-value check is needed here
            if let Some(fmt) = param_value(env, link).filter(|f| !f.is_empty()) {
                res.extend(naming(link, &fmt, &get, &styles));
            }
        }
    }
    res
}

/// Sonar parameters of a rule paired with an enabled check, with no measured link: said, not hidden.
pub fn uncompared(env: &Env) -> Vec<Value> {
    let kb = env.kb;
    let linked: BTreeSet<(String, String)> = links(kb)
        .iter()
        .filter(|l| matches!(l["type"].as_str(), Some("threshold") | Some("naming")))
        .map(|l| (vstr(&l["sonar"]), vstr(&l["param"])))
        .collect();
    let mut counterpart: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for m in kb["mapping"].as_array().into_iter().flatten() {
        let Some(t) = m["tidy"].as_str().filter(|t| !t.is_empty()) else { continue };
        let t = env.canon(t);
        let sonar = vstr(&m["sonar"]);
        if m["status"] == "confirmed"
            && matches!(m["relation"].as_str(), Some("exact") | Some("partial"))
            && env.pairable.contains(&sonar)
            && env.tidy_set.contains(&t)
        {
            counterpart.entry(sonar).or_default().insert(t);
        }
    }
    let mut out = vec![];
    for (k, tidy) in &counterpart {
        let Some(types) = kb["sonar_meta"]["params"][k].as_object() else { continue };
        let mut params: Vec<(&String, &Value)> = types.iter().collect();
        params.sort_by(|a, b| a.0.cmp(b.0));
        for (param, typ) in params {
            if linked.contains(&(k.clone(), param.clone())) {
                continue;
            }
            let cand = &kb["params"]["uncompared_candidates"][format!("{k}.{param}")];
            let reason = if cand.is_object() {
                format!(
                    "non comparé (aucun équivalent clang-tidy mesuré ; candidat non mesuré : {} : {})",
                    vstr(&cand["tidy_option"]),
                    vstr(&cand["why"])
                )
            } else {
                "non comparé (aucun équivalent clang-tidy mesuré)".to_string()
            };
            let ptype = typ.as_str().unwrap_or("").to_uppercase();
            out.push(json!({
                "type": "uncompared", "sonar": k, "param": param,
                "param_type": if ptype.is_empty() { Value::Null } else { json!(ptype) },
                "sonar_value": env.sonar(&format!("{k}.{param}")),
                "tidy": tidy, "reason": reason,
            }));
        }
    }
    out
}

pub fn section_with(ctx: &Ctx, opt: OptFn) -> Value {
    let env = Env::new(ctx, opt);
    json!({ "params": mismatches(&env), "params_uncompared": uncompared(&env) })
}

/// `{"params": [...], "params_uncompared": [...]}` of the analysis.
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

    fn run(kbv: Value, sonar_params: &[(&str, &str)], user: &[(&str, &str)], enabled: &[&str]) -> Value {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/mini-bundle.json")).unwrap();
        let mut kb = Kb::from_json(&text).unwrap();
        kb.kb = kbv;
        let rules = [("cpp:S1".to_string(), sonar_params.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect())].into();
        let sonar = SonarProfile { name: "p".into(), rules };
        let tidy = TidyConfig { options: user.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), ..Default::default() };
        let en = Enabled { enabled: enabled.iter().map(|s| s.to_string()).collect(), unmatched: vec![] };
        let ctx = Ctx { kb: &kb, sonar: &sonar, tidy: &tidy, enabled: &en };
        section_with(&ctx, &local_option)
    }

    fn naming_kb() -> Value {
        json!({
            "tidy": {"readability-identifier-naming": {"alias_of": null, "options": []}},
            "tidy_defaults": {}, "tidy_global": [],
            "sonar_defaults": {"cpp:S1": {"format": "^[a-z]+$"}},
            "sonar_meta": {"templates": [], "params": {"cpp:S1": {"format": "STRING", "max": "INTEGER", "other": "STRING"}}},
            "sonar_keys": ["cpp:S1"], "cases": [], "extras": {},
            "mapping": [{"sonar": "cpp:S1", "tidy": "readability-identifier-naming", "relation": "exact", "status": "confirmed"}],
            "params": {"links": [
                {"type": "naming", "sonar": "cpp:S1", "param": "format", "tidy": "readability-identifier-naming",
                 "situations": [{"id": "class", "label": "classe", "kinds": ["Class", "Default"]}]},
                {"type": "threshold", "sonar": "cpp:S1", "param": "max", "tidy": "readability-identifier-naming",
                 "option": "Limit", "offset": 1, "condition": "cond", "case": "param-x"}],
                "uncompared_candidates": {"cpp:S1.other": {"tidy_option": "X.Y", "why": "mesure manquante"}}},
        })
    }

    const ID: &str = "readability-identifier-naming";

    #[test]
    fn test_naming_suffix_mismatch() {
        let case = format!("{ID}.ClassCase");
        let suffix = format!("{ID}.ClassSuffix");
        let r = run(naming_kb(), &[], &[(&case, "lower_case"), (&suffix, "_t")], &[ID]);
        let p = r["params"].as_array().unwrap();
        let n: Vec<&Value> = p.iter().filter(|x| x["type"] == "naming").collect();
        assert_eq!(n.len(), 1);
        assert_eq!(n[0]["tidy"], format!("{ID}.Class"));
        assert_eq!(n[0]["suffix"], "_t");
        assert_eq!(n[0]["style"], "lower_case");
        assert_eq!(n[0]["situations"], json!(["classe"]));
        // lower_case + _t: the fix-it names (foo_t, foo_bar_t, ...) have '_' which ^[a-z]+$ refuses
        let refused: Vec<&str> = n[0]["refused"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
        assert!(refused.contains(&"foo_t") && refused.contains(&"foo_bar_t"));
        // no suffix: lower_case names with '_' still refused, but plain "foo" is not
        let r = run(naming_kb(), &[], &[(&case, "camelBack")], &[ID]);
        let n = r["params"].as_array().unwrap().iter().find(|x| x["type"] == "naming").cloned().unwrap();
        let refused: Vec<&str> = n["refused"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
        assert!(refused.contains(&"fooBar") && !refused.contains(&"foo"));
        // aNy_CasE and no prefix/suffix: nothing imposed, nothing reported
        let r = run(naming_kb(), &[], &[(&case, "aNy_CasE")], &[ID]);
        assert!(r["params"].as_array().unwrap().iter().all(|x| x["type"] != "naming"));
        // style that is not modelled is said, not hidden
        let r = run(naming_kb(), &[], &[(&case, "weird_Style")], &[ID]);
        let n = r["params"].as_array().unwrap().iter().find(|x| x["type"] == "naming").cloned().unwrap();
        assert!(n["unchecked"].as_str().unwrap().contains("weird_Style"));
    }

    #[test]
    fn test_kind_chain_and_ignored_regexp() {
        let (dflt, ign, case) = (format!("{ID}.DefaultCase"), format!("{ID}.ClassIgnoredRegexp"), format!("{ID}.ClassCase"));
        // Default kind applies when Class is unset
        let r = run(naming_kb(), &[], &[(&dflt, "CamelCase")], &[ID]);
        let n = r["params"].as_array().unwrap().iter().find(|x| x["type"] == "naming").cloned().unwrap();
        assert_eq!(n["tidy"], format!("{ID}.Default"));
        // an ignored regexp alone overrides Default and imposes nothing
        let r = run(naming_kb(), &[], &[(&dflt, "CamelCase"), (&ign, "x.*")], &[ID]);
        assert!(r["params"].as_array().unwrap().iter().all(|x| x["type"] != "naming"));
        // IgnoredRegexp drops matching names
        let r = run(naming_kb(), &[], &[(&case, "camelBack"), (&ign, "fooBar.*")], &[ID]);
        let n = r["params"].as_array().unwrap().iter().find(|x| x["type"] == "naming").cloned().unwrap();
        let refused: Vec<&str> = n["refused"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
        assert!(!refused.contains(&"fooBar") && refused.contains(&"xY"));
    }

    #[test]
    fn test_threshold_offset_and_uncompared() {
        let opt = format!("{ID}.Limit");
        let find = |r: &Value| r["params"].as_array().unwrap().iter().find(|x| x["type"] == "threshold").cloned();
        // max=7, offset 1 -> tidy must be 8
        let r = run(naming_kb(), &[("max", "7")], &[(&opt, "8")], &[ID]);
        assert!(find(&r).is_none());
        let r = run(naming_kb(), &[("max", "7")], &[(&opt, "7")], &[ID]);
        let m = find(&r).unwrap();
        assert_eq!((m["equivalent_tidy"].clone(), m["same_values"].clone(), m["tidy_value"].clone()), (json!("8"), json!(true), json!("7")));
        assert_eq!(m["condition"], "cond");
        // invalid clang-tidy value: reported, default (unset) kept
        let r = run(naming_kb(), &[("max", "7")], &[(&opt, "0x10")], &[ID]);
        let m = find(&r).unwrap();
        assert_eq!((m["tidy_invalid"].clone(), m["tidy_value"].clone()), (json!("0x10"), Value::Null));
        // invalid Sonar value is never compared
        let r = run(naming_kb(), &[("max", "abc")], &[(&opt, "7")], &[ID]);
        assert!(find(&r).is_none());
        // check not enabled: no link is judged; uncompared lists the unlinked param
        let r = run(naming_kb(), &[("max", "7")], &[], &[]);
        assert!(r["params"].as_array().unwrap().is_empty() && r["params_uncompared"].as_array().unwrap().is_empty());
        let r = run(naming_kb(), &[], &[], &[ID]);
        let u = r["params_uncompared"].as_array().unwrap();
        assert_eq!(u.len(), 1);
        assert_eq!(u[0]["param"], "other");
        assert_eq!(u[0]["param_type"], "STRING");
        assert!(u[0]["reason"].as_str().unwrap().contains("X.Y : mesure manquante"));
    }
}
