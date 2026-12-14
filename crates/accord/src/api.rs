//! JSON HTTP API of Accord. Errors are always `{"erreur": "..."}`.
#![allow(dead_code)]

use accord_core::config::{SonarMeta, TidyMeta};
use accord_core::{analysis, config, derive, links, search, xlsx, Decision, Kb, LinterRow, LinterTable, Origin, SonarProfile, TidyConfig};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

#[derive(Default)]
struct Data {
    /// Loaded profile with what the reader knows beyond it (templates, duplicates, parent).
    sonar: Option<(SonarProfile, SonarMeta)>,
    /// Loaded config with what the reader knows beyond it (absent Checks, InheritParentConfig error).
    tidy: Option<(TidyConfig, TidyMeta)>,
    decisions: Vec<Decision>,
    rows: Vec<LinterRow>,
    /// Columns of the imported CSV, when the rows come from one.
    table: Option<LinterTable>,
}

struct Shared {
    kb: Kb,
    index: OnceLock<search::Index>,
    data: Mutex<Data>,
}

/// Shared server state (cheap to clone).
#[derive(Clone)]
pub struct AppState(Arc<Shared>);

impl AppState {
    pub fn new(kb: Kb) -> Self {
        AppState(Arc::new(Shared { kb, index: OnceLock::new(), data: Mutex::new(Data::default()) }))
    }
    pub fn embedded() -> Self {
        Self::new(Kb::embedded())
    }
    fn data(&self) -> MutexGuard<'_, Data> {
        self.0.data.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn workspace(&self) -> accord_core::Workspace {
        self.snapshot().0
    }
    /// Workspace (decisions applied) plus the readers' meta; an unloaded side has the default meta.
    fn snapshot(&self) -> (accord_core::Workspace, SonarMeta, TidyMeta) {
        let (s, t, d) = {
            let g = self.data();
            (g.sonar.clone(), g.tidy.clone(), g.decisions.clone())
        };
        let smeta = s.as_ref().map(|x| x.1.clone()).unwrap_or_default();
        let tmeta = t.as_ref().map(|x| x.1.clone()).unwrap_or(TidyMeta { checks_present: true, inherit_error: None });
        let mut ws = derive::complete(s.map(|x| x.0), t.map(|x| x.0), &self.0.kb);
        ws.decisions = d;
        (ws, smeta, tmeta)
    }
}

struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "erreur": self.1 }))).into_response()
    }
}

fn bad(msg: impl Into<String>) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, msg.into())
}

type Res<T> = Result<T, ApiError>;

fn text(body: &Bytes) -> Res<String> {
    String::from_utf8(body.to_vec()).map_err(|_| bad("The content is not valid UTF-8 text."))
}

fn parse_json<T: serde::de::DeserializeOwned>(body: &Bytes) -> Res<T> {
    serde_json::from_slice(body).map_err(|e| bad(format!("Invalid JSON: {e}")))
}

/// Body limit of the routes that receive a whole imported table.
const TABLE_LIMIT: usize = 64 * 1024 * 1024;

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/api/state", get(get_state))
        .route("/api/sonar", post(post_sonar))
        .route("/api/tidy", post(post_tidy))
        .route("/api/analysis", get(get_analysis))
        .route("/api/resolution", get(get_resolution))
        .route("/api/decision", post(post_decision))
        .route("/api/linter/split", post(linter_split))
        .route("/api/linter/search", get(linter_search))
        .route("/api/linter/match", post(linter_match).layer(DefaultBodyLimit::max(TABLE_LIMIT)))
        .route("/api/sonar/rules", get(sonar_rules))
        .route("/api/sonar/profile", get(sonar_profile))
        .route("/api/sonar/conflicts", get(sonar_conflicts))
        .route("/api/linter/profile", post(linter_profile))
        .route("/api/linter/rows", put(linter_rows).layer(DefaultBodyLimit::max(TABLE_LIMIT)))
        .route("/api/links", get(get_links))
        .route("/api/export/clang-tidy", get(export_tidy))
        .route("/api/export/sonar", get(export_sonar))
        .route("/api/export/xlsx", get(export_xlsx))
        .layer(axum::middleware::from_fn(local_only))
        .with_state(state)
}

/// Host of an authority such as `127.0.0.1:8080` or `localhost`.
fn is_local_host(authority: &str) -> bool {
    let host = authority.rsplit_once(':').map_or(authority, |(h, p)| if p.chars().all(|c| c.is_ascii_digit()) { h } else { authority });
    host == "127.0.0.1" || host.eq_ignore_ascii_case("localhost")
}

/// Refuse requests whose Host or Origin is not the local server (DNS rebinding, cross-site POST).
pub fn is_local_request(host: Option<&str>, origin: Option<&str>) -> bool {
    if let Some(h) = host {
        if !is_local_host(h) {
            return false;
        }
    }
    match origin {
        None => true,
        Some(o) => o.strip_prefix("http://").is_some_and(is_local_host),
    }
}

pub async fn local_only(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let (host, origin) = {
        let h = req.headers();
        let get = |n: header::HeaderName| h.get(n).and_then(|v| v.to_str().ok()).map(str::to_owned);
        (get(header::HOST), get(header::ORIGIN))
    };
    if is_local_request(host.as_deref(), origin.as_deref()) {
        next.run(req).await
    } else {
        ApiError(StatusCode::FORBIDDEN, "Request refused: only the local address is allowed.".into()).into_response()
    }
}

fn origin_str(o: Origin) -> &'static str {
    match o {
        Origin::Loaded => "loaded",
        Origin::Default => "default",
        Origin::Derived => "derived",
    }
}

/// What each side is: loaded from a file, the built-in default, or derived from the other side
/// (`derived_from` names that side: "tidy" for a Sonar profile derived from the `.clang-tidy`, "sonar" for a
/// `.clang-tidy` derived from the Sonar profile).
async fn get_state(State(st): State<AppState>) -> Json<Value> {
    let (ws, _, _) = st.snapshot();
    let warnings = st.data().tidy.as_ref().map(|(t, _)| t.warnings.clone());
    let mut sonar = json!({"origin": origin_str(ws.sonar_origin), "name": ws.sonar.name, "rules": ws.sonar.rules.len()});
    if ws.sonar_origin == Origin::Derived {
        sonar["derived_from"] = json!("tidy");
    }
    let mut tidy = json!({"origin": origin_str(ws.tidy_origin)});
    if let Some(w) = warnings {
        tidy["warnings"] = json!(w);
    }
    if ws.tidy_origin == Origin::Derived {
        tidy["derived_from"] = json!("sonar");
    }
    Json(json!({"sonar": sonar, "tidy": tidy}))
}

async fn post_sonar(State(st): State<AppState>, body: Bytes) -> Res<Json<Value>> {
    let t = text(&body)?;
    let parsed = if t.trim().is_empty() { None } else { Some(config::read_sonar_full(&t).map_err(bad)?) };
    st.data().sonar = parsed;
    Ok(Json(json!({"ok": true})))
}

async fn post_tidy(State(st): State<AppState>, body: Bytes) -> Res<Json<Value>> {
    let t = text(&body)?;
    let parsed = if t.trim().is_empty() { None } else { Some(config::read_tidy_full(&t).map_err(bad)?) };
    st.data().tidy = parsed;
    Ok(Json(json!({"ok": true})))
}

async fn get_analysis(State(st): State<AppState>) -> Json<Value> {
    let (ws, smeta, tmeta) = st.snapshot();
    Json(analysis::analyze_full(&ws.sonar, &smeta, &ws.tidy, &tmeta, &st.0.kb))
}

/// The decision the user took on a conflict (either order of the pair; the last one wins).
fn explicit_choice<'a>(decisions: &'a [Decision], pair: &str) -> Option<&'a str> {
    let rev = reverse_pair(pair);
    decisions.iter().rev().find(|d| d.pair == pair || d.pair == rev).map(|d| d.choice.as_str())
}

fn reverse_pair(pair: &str) -> String {
    match pair.split_once('|') {
        Some((a, b)) => format!("{b}|{a}"),
        None => pair.to_string(),
    }
}

/// What the exports will keep or drop: the conflicts with their choice, then the final selection.
async fn get_resolution(State(st): State<AppState>) -> Json<Value> {
    let ws = st.workspace();
    let r = derive::resolve(&ws);
    let conflicts: Vec<Value> = ws
        .conflicts
        .iter()
        .map(|c| {
            let decision = explicit_choice(&ws.decisions, &c.pair);
            json!({
                "pair": c.pair,
                "a": c.a,
                "b": c.b,
                "kind": c.kind,
                "reason": c.reason,
                "fix_options": c.fix_options,
                "default_choice": c.default_choice,
                "decision": decision,
                "choice": decision.unwrap_or(&c.default_choice),
            })
        })
        .collect();
    let dropped: Vec<Value> = r.dropped.iter().map(|(rule, reason)| json!({"rule": rule, "reason": reason})).collect();
    Json(json!({
        "conflicts": conflicts,
        "sonar": r.sonar,
        "tidy_dropped": r.tidy_dropped,
        "options": r.options,
        "dropped": dropped,
    }))
}

#[derive(Deserialize)]
struct DecisionIn {
    pair: String,
    choice: String,
}

async fn post_decision(State(st): State<AppState>, body: Bytes) -> Res<Json<Value>> {
    let d: DecisionIn = parse_json(&body)?;
    if !d.pair.contains('|') {
        return Err(bad("Invalid pair: expected \"a|b\"."));
    }
    if !["sonar", "tidy", "option", "both"].contains(&d.choice.as_str()) {
        return Err(bad(format!("Unknown choice: {}", d.choice)));
    }
    let mut g = st.data();
    let rev = reverse_pair(&d.pair);
    g.decisions.retain(|x| x.pair != d.pair && x.pair != rev);
    g.decisions.push(Decision { pair: d.pair, choice: d.choice });
    Ok(Json(json!({"ok": true})))
}

async fn linter_split(body: Bytes) -> Res<Json<Vec<String>>> {
    let t = text(&body)?;
    if t.trim().is_empty() {
        return Ok(Json(vec![]));
    }
    Ok(Json(search::split_rules(&t)))
}

async fn linter_search(State(st): State<AppState>, Query(q): Query<HashMap<String, String>>) -> Json<Value> {
    let query = q.get("q").map(|s| s.trim()).unwrap_or("");
    if query.is_empty() {
        return Json(json!([]));
    }
    let kb = &st.0.kb;
    let index = st.0.index.get_or_init(|| search::Index::build(kb));
    let limit = q.get("limit").and_then(|l| l.parse::<usize>().ok()).unwrap_or(8).clamp(1, 100);
    Json(index.query(query, limit).into_iter().map(hit_json).collect())
}

fn hit_json(h: accord_core::Hit) -> Value {
    json!({
        "key": h.key,
        "title_fr": h.title_fr,
        "name": h.name,
        "score": h.score,
        "confidence": h.confidence,
        "matched_terms": h.matched_terms,
        "deprecated": h.deprecated,
    })
}

#[derive(Deserialize)]
struct MatchIn {
    /// One entry per rule: its cells, only the columns to search with.
    rows: Vec<Vec<String>>,
    #[serde(default)]
    limit: Option<usize>,
}

/// Best Sonar rules for every row of an imported table, in row order.
async fn linter_match(State(st): State<AppState>, body: Bytes) -> Res<Json<Vec<Vec<Value>>>> {
    let m: MatchIn = parse_json(&body)?;
    let limit = m.limit.unwrap_or(5).clamp(1, 100);
    let hits = tokio::task::spawn_blocking(move || {
        st.0.index.get_or_init(|| search::Index::build(&st.0.kb)).query_rows(&m.rows, limit)
    })
    .await
    .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("Search failed: {e}")))?;
    Ok(Json(hits.into_iter().map(|r| r.into_iter().map(hit_json).collect()).collect()))
}

/// Whole Sonar C++ catalogue (not only the loaded profile), for the rule picker.
/// `in_profile` says whether the rule is active in the current Sonar profile.
async fn sonar_rules(State(st): State<AppState>) -> Json<Value> {
    let (ws, _, _) = st.snapshot();
    let out: Vec<Value> = st
        .0
        .kb
        .sonar_rules_ui
        .iter()
        .map(|r| {
            json!({
                "key": r.key,
                "title_fr": r.title_fr,
                "name": r.name,
                "type": r.kind,
                "severity": r.severity,
                "status": r.status,
                "deprecated": r.status == "DEPRECATED",
                "tags": r.tags,
                "summary": r.summary,
                "refs": r.refs,
                "params": r.params,
                "examples": r.examples,
                "in_profile": ws.sonar.rules.contains_key(&r.key),
            })
        })
        .collect();
    Json(Value::Array(out))
}

/// Every known link between rules, for the Data panel. `active`: the rule is enabled in the current config.
/// `coverage` says how many pairs were examined, so that a missing link is not read as "no conflict".
async fn get_links(State(st): State<AppState>) -> Json<Value> {
    let kb = &st.0.kb;
    let ws = st.workspace();
    let tidy: std::collections::HashSet<&str> = ws.tidy_enabled.iter().map(|t| t.as_str()).collect();
    let all = links::links(kb);
    let nodes: Vec<Value> = links::nodes(kb, &all)
        .into_iter()
        .map(|n| {
            let active = if n.sonar { ws.sonar.rules.contains_key(&n.key) } else { tidy.contains(n.key.as_str()) };
            json!({"key": n.key, "title": n.title, "sonar": n.sonar, "group": n.group, "active": active})
        })
        .collect();
    let c = &kb.coverage;
    let pair = |done: &Value, total: &Value| json!({"examined": done, "possible": total});
    Json(json!({
        "nodes": nodes,
        "links": all,
        "totals": {"sonar": kb.sonar_rules_ui.len(), "tidy": kb.tidy_checks_ui.len()},
        "coverage": {
            "cross": pair(&c["paires_croisees_examinees"], &c["paires_croisees_total"]),
            "sonar": pair(&c["paires_meme_outil_examinees"]["sonar-sonar"], &c["paires_meme_outil_total"]["sonar-sonar"]),
            "tidy": pair(&c["paires_meme_outil_examinees"]["tidy-tidy"], &c["paires_meme_outil_total"]["tidy-tidy"]),
        },
    }))
}

#[derive(Deserialize)]
struct RowIn {
    mine: String,
    #[serde(default)]
    sonar: Option<String>,
    #[serde(default)]
    status: String,
    #[serde(default)]
    confidence: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    cells: Vec<String>,
    /// Severity chosen by the user for the Sonar rule; empty: the one of the config.
    #[serde(default)]
    level: String,
}

/// Either the rows alone (pasted rules) or the rows of an imported table with its kept columns.
#[derive(Deserialize)]
#[serde(untagged)]
enum RowsIn {
    Rows(Vec<RowIn>),
    Table { columns: Vec<String>, rows: Vec<RowIn> },
}

/// The rules of the current Sonar profile, with the severity the export gives them.
async fn sonar_profile(State(st): State<AppState>) -> Json<Value> {
    let (ws, smeta, _) = st.snapshot();
    let none = BTreeMap::new();
    let rules: Vec<Value> = ws
        .sonar
        .rules
        .iter()
        .map(|(k, params)| json!({"key": k, "severity": derive::severity(k, &none, &smeta, &st.0.kb), "params": params}))
        .collect();
    Json(json!({"name": ws.sonar.name, "origin": origin_str(ws.sonar_origin), "rules": rules}))
}

/// The proven conflicts between two Sonar rules, so that My linter can point at them.
async fn sonar_conflicts(State(st): State<AppState>) -> Json<Value> {
    Json(derive::sonar_conflicts(&st.0.kb).iter().map(conflict_json).collect())
}

fn conflict_json(c: &accord_core::Conflict) -> Value {
    json!({"a": c.a, "b": c.b, "reason": c.reason})
}

#[derive(Deserialize)]
struct ProfileIn {
    /// "complete": the current profile plus `rules`. "only": `rules` alone.
    mode: String,
    /// Sonar rules validated in My linter.
    rules: Vec<String>,
    /// Severity chosen per rule; a rule left out keeps the one of the config, else Sonar's default.
    #[serde(default)]
    levels: BTreeMap<String, String>,
}

/// Name of an exported profile; exporting twice does not stack the suffix.
fn accord_name(name: &str) -> String {
    match name {
        "" => "Accord".into(),
        n if n.ends_with(" (Accord)") => n.into(),
        n => format!("{n} (Accord)"),
    }
}

/// Profile made from My linter, and the `.clang-tidy` that goes with it. Nothing is stored: the current
/// config does not change. The rules added go through the same conflicts and decisions as the others.
async fn linter_profile(State(st): State<AppState>, body: Bytes) -> Res<Json<Value>> {
    let q: ProfileIn = parse_json(&body)?;
    if let Some(v) = q.levels.values().find(|v| !config::SEVERITIES.contains(&v.as_str())) {
        return Err(bad(format!("Unknown severity: {v}")));
    }
    let (ws, smeta, _) = st.snapshot();
    let (mut profile, name) = match q.mode.as_str() {
        "complete" => (ws.sonar.clone(), accord_name(&ws.sonar.name)),
        "only" => (SonarProfile::default(), "My linter".to_string()),
        m => return Err(bad(format!("Unknown mode: {m}"))),
    };
    let mut unknown = vec![];
    for k in &q.rules {
        if let Some(params) = ws.sonar.rules.get(k) {
            profile.rules.insert(k.clone(), params.clone());
        } else if st.0.kb.sonar_rules_ui.iter().any(|r| &r.key == k) {
            profile.rules.insert(k.clone(), BTreeMap::new());
        } else {
            unknown.push(k.clone()); // SonarQube would refuse the whole profile
        }
    }
    profile.name = name.clone();
    let tidy = if ws.tidy_origin == Origin::Loaded { Some(ws.tidy) } else { None };
    let mut out = derive::complete(Some(profile), tidy, &st.0.kb);
    out.decisions = ws.decisions;
    let r = derive::resolve(&out);
    let dropped: Vec<Value> = r.dropped.iter().map(|(rule, reason)| json!({"rule": rule, "reason": reason})).collect();
    let kept = |k: &String| r.sonar.contains(k);
    let conflicts: Vec<Value> = out.conflicts.iter().filter(|c| kept(&c.a) && kept(&c.b)).map(|c| {
        let mut v = conflict_json(c);
        v["decided"] = json!(derive::choice_of(&out, c).1);
        v
    }).collect();
    Ok(Json(json!({
        "name": name,
        "rules": r.sonar.len(),
        // pairs of Sonar rules that conflict and are both in the result
        "conflicts": conflicts,
        "dropped": dropped,
        "unknown": unknown,
        "sonar": derive::export_sonar(&out, &name, &smeta, &q.levels, &st.0.kb),
        "tidy": derive::export_tidy(&out),
    })))
}

/// Excel has 16384 columns; far fewer make a usable sheet.
const MAX_COLUMNS: usize = 1000;

async fn linter_rows(State(st): State<AppState>, body: Bytes) -> Res<Json<Value>> {
    let (columns, mut rows) = match parse_json(&body)? {
        RowsIn::Rows(rows) => (None, rows),
        RowsIn::Table { columns, .. } if columns.len() > MAX_COLUMNS => return Err(bad(format!("Too many columns (maximum {MAX_COLUMNS})."))),
        RowsIn::Table { columns, rows } => (Some(columns), rows),
    };
    let table = columns.map(|columns| LinterTable { columns, cells: rows.iter_mut().map(|r| std::mem::take(&mut r.cells)).collect() });
    let (_, smeta, _) = st.snapshot();
    let rows: Vec<LinterRow> = rows
        .into_iter()
        .map(|r| {
            let severity = match r.sonar.as_deref() {
                Some(k) => derive::severity(k, &BTreeMap::from([(k.to_string(), r.level)]), &smeta, &st.0.kb),
                None => String::new(),
            };
            LinterRow { mine: r.mine, sonar: r.sonar, status: r.status, confidence: r.confidence, note: r.note, severity }
        })
        .collect();
    let n = rows.len();
    let mut g = st.data();
    g.rows = rows;
    g.table = table;
    drop(g);
    Ok(Json(json!({"ok": true, "rows": n})))
}

fn attachment(content_type: &'static str, filename: &'static str, body: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, content_type.to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{filename}\"")),
        ],
        body,
    )
        .into_response()
}

async fn export_tidy(State(st): State<AppState>) -> Response {
    let ws = st.workspace();
    attachment("text/plain; charset=utf-8", ".clang-tidy", derive::export_tidy(&ws).into_bytes())
}

async fn export_sonar(State(st): State<AppState>) -> Response {
    let (ws, smeta, _) = st.snapshot();
    let xml = derive::export_sonar(&ws, &accord_name(&ws.sonar.name), &smeta, &BTreeMap::new(), &st.0.kb);
    attachment("application/xml; charset=utf-8", "sonar-profile.xml", xml.into_bytes())
}

async fn export_xlsx(State(st): State<AppState>) -> Response {
    let (rows, table) = {
        let g = st.data();
        (g.rows.clone(), g.table.clone())
    };
    // the live profile (loaded, default Sonar way core, or derived), so "active" is always answered
    let profile = st.workspace().sonar;
    let bytes = xlsx::linter_table(&rows, table.as_ref(), Some(&profile), &st.0.kb);
    attachment("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", "linter-rules.xlsx", bytes)
}
