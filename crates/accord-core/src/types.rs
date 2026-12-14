use crate::kb::Kb;
use std::collections::BTreeMap;

/// Sonar profile: rule key -> parameters.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SonarProfile {
    pub name: String,
    pub rules: BTreeMap<String, BTreeMap<String, String>>,
}

/// Parsed `.clang-tidy`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TidyConfig {
    pub checks: String,
    pub options: BTreeMap<String, String>,
    pub inherit: bool,
    pub warnings: Vec<String>,
}

/// Result of expanding Checks globs against known check names.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Enabled {
    pub enabled: Vec<String>,
    pub unmatched: Vec<String>,
}

/// Analysis context shared by the analysis sections.
pub struct Ctx<'a> {
    pub kb: &'a Kb,
    pub sonar: &'a SonarProfile,
    pub tidy: &'a TidyConfig,
    pub enabled: &'a Enabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Loaded,
    Derived,
    Default,
}

/// User decision on a pair "a|b" (choice: "sonar" | "tidy" | "option" | "both").
/// sonar = keep the Sonar rule (drop the tidy check); tidy = keep the tidy check (drop the Sonar rule);
/// option = keep both and apply the conflict's resolving options; both = keep both as they are.
#[derive(Debug, Clone, PartialEq)]
pub struct Decision {
    pub pair: String,
    pub choice: String,
}

/// A conflict between two live rules, found by `derive::complete`.
/// `a` is the Sonar rule when the pair mixes tools (then `b` is the tidy check); for two rules of the
/// same tool, choice "sonar" keeps `a` (drops `b`) and "tidy" keeps `b` (drops `a`).
#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    pub pair: String,
    pub a: String,
    pub b: String,
    pub kind: String,
    pub reason: String,
    /// Tidy options that make both rules compatible (empty: none known).
    pub fix_options: BTreeMap<String, String>,
    /// "option" when `fix_options` is known, "both" between two Sonar rules (the user decides), else
    /// "sonar" (Sonar leads).
    pub default_choice: String,
}

/// Harmonisation workspace.
#[derive(Debug, Clone)]
pub struct Workspace {
    pub sonar: SonarProfile,
    pub tidy: TidyConfig,
    pub sonar_origin: Origin,
    pub tidy_origin: Origin,
    pub decisions: Vec<Decision>,
    /// Conflicts among the live rules (set by `derive::complete`; decisions refer to their `pair`).
    pub conflicts: Vec<Conflict>,
    /// Primary names of the tidy checks enabled by `tidy.checks` (set by `derive::complete`).
    pub tidy_enabled: Vec<String>,
}

/// Search hit for a Sonar rule.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub key: String,
    /// Normalised relevance, 0..=1.
    pub score: f64,
    /// "forte" | "moyenne" | "faible".
    pub confidence: String,
    pub matched_terms: Vec<String>,
    pub deprecated: bool,
    pub title_fr: String,
    pub name: String,
}

/// One row of the linter builder.
#[derive(Debug, Clone, PartialEq)]
pub struct LinterRow {
    pub mine: String,
    pub sonar: Option<String>,
    pub status: String,
    pub confidence: String,
    pub note: String,
    /// Severity the rule has in the exported profile; empty: Sonar's default.
    pub severity: String,
}

/// Columns of an imported table to put in the Excel export, already renamed, filtered and ordered.
/// `cells` follows the linter rows; a short or missing row is completed with empty cells.
#[derive(Debug, Clone, Default)]
pub struct LinterTable {
    pub columns: Vec<String>,
    pub cells: Vec<Vec<String>>,
}
