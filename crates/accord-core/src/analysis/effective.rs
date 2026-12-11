//! The user's effective configuration (port of analyze.py `_Effective`): their values, else the
//! clang-tidy defaults of the very name they enabled (an alias reads its own defaults), else the
//! Sonar defaults.
use crate::{Ctx, Kb};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub fn is_sonar(rule: &str) -> bool {
    rule.contains(':')
}

/// Python `str(v)` of a JSON value (enough for the shapes the knowledge base holds).
pub fn pystr(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Null => "None".into(),
        other => other.to_string(),
    }
}

const LLVM_TRUE: [&str; 11] = ["y", "Y", "yes", "Yes", "YES", "true", "True", "TRUE", "on", "On", "ON"];
const LLVM_FALSE: [&str; 11] = ["n", "N", "no", "No", "NO", "false", "False", "FALSE", "off", "Off", "OFF"];

fn is_base10(s: &str) -> bool {
    let d = s.strip_prefix('-').unwrap_or(s);
    !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())
}

/// A boolean check option as clang-tidy reads it: LLVM spellings, then a base-10 integer.
pub fn option_bool(text: &str) -> Option<bool> {
    let t = text.trim();
    if LLVM_TRUE.contains(&t) {
        return Some(true);
    }
    if LLVM_FALSE.contains(&t) {
        return Some(false);
    }
    if is_base10(t) {
        let d = t.trim_start_matches('-');
        return Some(d.bytes().any(|b| b != b'0'));
    }
    None
}

/// (check, local option) of a CheckOptions key: the longest catalog check followed by '.' (or ':').
pub fn option_owner<'a>(key: &'a str, catalog: &Map<String, Value>) -> Option<(&'a str, &'a str)> {
    let mut best = None;
    for (i, ch) in key.char_indices() {
        if (ch == '.' || ch == ':') && catalog.contains_key(&key[..i]) {
            best = Some(i);
        }
    }
    best.map(|i| (&key[..i], &key[i + 1..]))
}

/// Like `option_owner`, else the text before the first '.'.
pub fn split_option<'a>(key: &'a str, catalog: &Map<String, Value>) -> (&'a str, &'a str) {
    option_owner(key, catalog).unwrap_or_else(|| match key.split_once('.') {
        Some((a, b)) => (a, b),
        None => (key, ""),
    })
}

pub struct Effective<'a> {
    pub tidy_opts: &'a BTreeMap<String, String>,
    pub sonar_rules: &'a BTreeMap<String, BTreeMap<String, String>>,
    pub catalog: &'a Map<String, Value>,
    pub defaults: Option<&'a Map<String, Value>>,
    pub glob: BTreeSet<String>,
    pub sonar_default: Option<&'a Map<String, Value>>,
}

static EMPTY: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();

pub fn kb_map<'a>(kb: &'a Kb, key: &str) -> &'a Map<String, Value> {
    kb.kb.get(key).and_then(Value::as_object).unwrap_or_else(|| EMPTY.get_or_init(Map::new))
}

impl<'a> Effective<'a> {
    pub fn new(ctx: &'a Ctx<'a>) -> Self {
        Effective {
            tidy_opts: &ctx.tidy.options,
            sonar_rules: &ctx.sonar.rules,
            catalog: kb_map(ctx.kb, "tidy"),
            defaults: ctx.kb.kb.get("tidy_defaults").and_then(Value::as_object),
            glob: ctx.kb.kb.get("tidy_global").and_then(Value::as_array).map_or_else(BTreeSet::new, |a| {
                a.iter().filter_map(|v| v.as_str().map(String::from)).collect()
            }),
            sonar_default: ctx.kb.kb.get("sonar_defaults").and_then(Value::as_object),
        }
    }

    pub fn canon(&self, n: &str) -> String {
        self.catalog
            .get(n)
            .and_then(|c| c.get("alias_of"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(n)
            .to_string()
    }

    fn default_of(&self, key: &str) -> Option<&'a Value> {
        self.defaults.and_then(|d| d.get(key))
    }

    /// Effective value of option `opt` for the enabled check `name`: "" when clang-tidy leaves it
    /// unset, None when the defaults are unknown.
    pub fn tidy(&self, name: &str, opt: &str) -> Option<String> {
        let k = format!("{name}.{opt}");
        let v = if let Some(v) = self.tidy_opts.get(&k) {
            v
        } else if self.glob.contains(opt) && self.tidy_opts.contains_key(opt) {
            &self.tidy_opts[opt]
        } else if self.defaults.is_none() {
            return None;
        } else {
            return Some(self.default_of(&k).map(pystr).unwrap_or_default());
        };
        Some(self.as_read(&k, v))
    }

    fn as_read(&self, key: &str, v: &str) -> String {
        let dflt = self.default_of(key).and_then(Value::as_str);
        match dflt {
            Some(d @ ("true" | "false")) => match option_bool(v) {
                None => d.to_string(),
                Some(b) => b.to_string(),
            },
            _ => v.to_string(),
        }
    }

    pub fn is_user(&self, name: &str, opt: &str) -> bool {
        self.tidy_opts.contains_key(&format!("{name}.{opt}")) || (self.glob.contains(opt) && self.tidy_opts.contains_key(opt))
    }

    /// Effective value of a Sonar parameter key "cpp:S123.param": the profile's, else the default.
    pub fn sonar(&self, key: &str) -> Option<String> {
        let (rule, param) = key.rsplit_once('.').unwrap_or(("", key));
        let v = self.sonar_rules.get(rule).and_then(|p| p.get(param)).filter(|v| !v.trim().is_empty());
        if let Some(v) = v {
            return Some(v.clone());
        }
        self.sonar_default.and_then(|d| d.get(rule)).and_then(|d| d.get(param)).map(pystr)
    }

    /// Options whose clang-tidy default differs between the alias `name` and its primary check and
    /// that the user does not set on the alias.
    pub fn own_defaults(&self, name: &str) -> Vec<String> {
        let primary = self.canon(name);
        let defaults = match self.defaults {
            Some(d) if primary != name && !d.is_empty() => d,
            _ => return Vec::new(),
        };
        let mut opts = BTreeSet::new();
        for k in defaults.keys() {
            if let Some(o) = k.strip_prefix(&format!("{name}.")) {
                opts.insert(o.to_string());
            }
            if let Some(o) = k.strip_prefix(&format!("{primary}.")) {
                opts.insert(o.to_string());
            }
        }
        opts.into_iter()
            .filter(|o| !self.tidy_opts.contains_key(&format!("{name}.{o}")) && defaults.get(&format!("{name}.{o}")) != defaults.get(&format!("{primary}.{o}")))
            .collect()
    }

    /// key -> effective value, tidy options read under the enabled name chosen for their check.
    pub fn get(&self, chosen: &BTreeMap<String, String>, key: &str) -> Option<String> {
        if is_sonar(key.split('.').next().unwrap_or("")) {
            return self.sonar(key);
        }
        let (check, opt) = split_option(key, self.catalog);
        let canon = self.canon(check);
        let name = chosen.get(&canon).map(String::as_str).unwrap_or(check);
        self.tidy(name, opt)
    }
}

/// Effective value of `key` (a Sonar "rule.param" or a clang-tidy "check.Option") under the
/// configuration of `ctx`; a tidy option is read under the enabled name of its check (the primary
/// first), else under the check itself.
pub fn option(ctx: &Ctx, key: &str) -> Option<String> {
    let eff = Effective::new(ctx);
    let mut chosen = BTreeMap::new();
    if !is_sonar(key.split('.').next().unwrap_or("")) {
        let (check, _) = split_option(key, eff.catalog);
        let canon = eff.canon(check);
        let mut names: Vec<&String> = ctx.enabled.enabled.iter().filter(|n| eff.canon(n) == canon).collect();
        names.sort_by_key(|n| (**n != canon, (*n).clone()));
        if let Some(n) = names.first() {
            chosen.insert(canon, (*n).clone());
        }
    }
    eff.get(&chosen, key)
}
