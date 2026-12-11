//! Knowledge model: the rulemap bundle (schema_version 1).
//!
//! `Kb::embedded()` loads `knowledge/bundle/accord-knowledge.json` (compiled in).
//! Unit tests use the small hand-made `tests/fixtures/mini-bundle.json` via `from_json`.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

const EMBEDDED: &str = include_str!("../../../knowledge/bundle/accord-knowledge.json");

#[derive(Debug, Clone, Deserialize, Default)]
pub struct SonarRuleUi {
    pub key: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub title_fr: Option<String>,
    #[serde(default)]
    pub repo: String,
    #[serde(default)]
    pub severity: String,
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub keywords_en: Vec<String>,
    #[serde(default)]
    pub keywords_fr: Vec<String>,
    #[serde(default)]
    pub params: Vec<Value>,
    #[serde(default)]
    pub refs: Value,
    /// Code examples from the Sonar rule page, in page order.
    #[serde(default)]
    pub examples: Vec<RuleExample>,
}

/// One code example of a Sonar rule: `kind` is "noncompliant" or "compliant".
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct RuleExample {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub code: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct TidyCheckUi {
    pub name: String,
    #[serde(default)]
    pub module: String,
    #[serde(default)]
    pub alias_of: Option<String>,
    #[serde(default)]
    pub summary: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ProfileEntry {
    /// Alias to another profile name (e.g. "default" -> "sonar-way-core").
    Alias(String),
    Keys(Vec<String>),
}

#[derive(Debug, Clone, Deserialize)]
pub struct Kb {
    pub schema_version: u32,
    #[serde(default)]
    pub generated: String,
    #[serde(default)]
    pub versions: Value,
    /// Analysis knowledge (`analyze.load_kb` shape), kept untyped.
    pub kb: Value,
    pub profiles: BTreeMap<String, ProfileEntry>,
    pub sonar_rules_ui: Vec<SonarRuleUi>,
    pub tidy_checks_ui: Vec<TidyCheckUi>,
    pub labels: Value,
    pub coverage: Value,
    pub configgen: Value,
}

impl Kb {
    pub fn embedded() -> Kb {
        Kb::from_json(EMBEDDED).expect("embedded knowledge bundle is valid")
    }

    pub fn from_json(text: &str) -> Result<Kb, String> {
        let kb: Kb = serde_json::from_str(text).map_err(|e| format!("bundle invalide: {e}"))?;
        if kb.schema_version != 1 {
            return Err(format!("schema_version {} non supportée (attendu 1)", kb.schema_version));
        }
        Ok(kb)
    }

    /// Rule keys of a profile; aliases ("default") are followed. Empty if unknown.
    pub fn profile(&self, name: &str) -> Vec<String> {
        let mut cur = name;
        for _ in 0..4 {
            match self.profiles.get(cur) {
                Some(ProfileEntry::Keys(k)) => return k.clone(),
                Some(ProfileEntry::Alias(a)) => cur = a,
                None => return Vec::new(),
            }
        }
        Vec::new()
    }
}
