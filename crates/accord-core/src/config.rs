//! Readers for the user's configurations: Sonar quality profile backups (XML) and `.clang-tidy` files
//! (YAML, read the way LLVM reads them), plus the clang-tidy `Checks` glob semantics.
//!
//! Port of `src/rulemap/userconfig.py`. The shared types are not extended (other modules build them with
//! struct literals): what Python keeps beyond them is returned by the `*_full` functions.
use crate::types::*;
use std::collections::BTreeMap;

const MAX_BYTES: usize = 20 * 1024 * 1024;
const BUILTIN_DEFAULT: &str = "clang-diagnostic-*";
const ANALYZER_CORE: &str = "clang-analyzer-core.";

// ---------------------------------------------------------------------------------------------------------
// Sonar profile
// ---------------------------------------------------------------------------------------------------------

/// What the Sonar profile holds beyond `SonarProfile` (Python `parent`, `duplicates`, `template`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SonarMeta {
    /// Name of the parent profile when the backup is an inherited one (not measured: rules may be missing).
    pub parent: Option<String>,
    /// Rule keys listed more than once, with their count (the last entry wins).
    pub duplicates: BTreeMap<String, usize>,
    /// Custom rules created from a template rule: rule key -> template key (always `repo:key`).
    pub templates: BTreeMap<String, String>,
    /// Language of the profile as written ("cpp" or "c"; empty when no file was read).
    pub language: String,
    /// What each `<rule>` says besides its key and parameters, so that an export loses nothing.
    pub rules: BTreeMap<String, RuleInfo>,
}

/// Severity of a rule in the profile, and the elements Accord does not interpret (`type`, `impacts`,
/// `name`, `templateKey`, `description`…).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RuleInfo {
    /// `<priority>` when it is one of `SEVERITIES`, else empty.
    pub severity: String,
    pub extra: Vec<El>,
}

/// Severities of a Sonar rule, highest first.
pub const SEVERITIES: [&str; 5] = ["BLOCKER", "CRITICAL", "MAJOR", "MINOR", "INFO"];

/// XML element, reduced to what profile backups use (no attributes).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct El {
    pub name: String,
    pub text: String,
    pub children: Vec<El>,
}

impl El {
    fn child(&self, name: &str) -> Option<&El> {
        self.children.iter().find(|c| c.name == name)
    }
    /// ElementTree `findtext(name) or ""`.
    fn child_text(&self, name: &str) -> &str {
        self.child(name).map(|c| c.text.as_str()).unwrap_or("")
    }
    /// The element as XML; the spacing between child elements is not kept.
    pub fn to_xml(&self) -> String {
        let inner = if self.children.is_empty() {
            escape(&self.text)
        } else {
            self.children.iter().map(El::to_xml).collect()
        };
        format!("<{0}>{inner}</{0}>", self.name)
    }
}

/// Text content escaped for XML.
pub fn escape(v: &str) -> String {
    v.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn contains_doctype(raw: &str) -> bool {
    let flat: String = raw.chars().filter(|&c| c != '\0').collect();
    let b = flat.as_bytes();
    let mut i = 0;
    while i + 1 < b.len() {
        if b[i] == b'<' && b[i + 1] == b'!' {
            let mut j = i + 2;
            while j < b.len() && (b[j] as char).is_ascii_whitespace() {
                j += 1;
            }
            let rest = &flat[j..];
            for kw in ["doctype", "entity"] {
                if rest.len() >= kw.len() && rest.as_bytes()[..kw.len()].eq_ignore_ascii_case(kw.as_bytes()) {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

fn parse_xml(raw: &str) -> Result<El, String> {
    use quick_xml::events::Event;
    let bad = |m: String| format!("Profil Sonar illisible (XML invalide) : {m}");
    let mut reader = quick_xml::Reader::from_str(raw);
    let mut stack: Vec<El> = Vec::new();
    let mut root: Option<El> = None;
    loop {
        let ev = reader.read_event().map_err(|e| bad(e.to_string()))?;
        match ev {
            Event::Start(e) => {
                if root.is_some() {
                    return Err(bad("junk after document element".into()));
                }
                stack.push(El { name: String::from_utf8_lossy(e.name().as_ref()).into_owned(), ..El::default() });
            }
            Event::Empty(e) => {
                if root.is_some() {
                    return Err(bad("junk after document element".into()));
                }
                let el = El { name: String::from_utf8_lossy(e.name().as_ref()).into_owned(), ..El::default() };
                match stack.last_mut() {
                    Some(parent) => parent.children.push(el),
                    None => root = Some(el),
                }
            }
            Event::End(_) => {
                let el = stack.pop().ok_or_else(|| bad("unbalanced end tag".into()))?;
                match stack.last_mut() {
                    Some(parent) => parent.children.push(el),
                    None => root = Some(el),
                }
            }
            Event::Text(t) => {
                let s = t.unescape().map_err(|e| bad(e.to_string()))?;
                push_text(&mut stack, &root, &s, &bad)?;
            }
            Event::CData(c) => {
                let s = String::from_utf8_lossy(&c.into_inner()).into_owned();
                push_text(&mut stack, &root, &s, &bad)?;
            }
            Event::DocType(_) => {
                return Err("Profil Sonar refusé : la déclaration DOCTYPE n'est pas autorisée".into());
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err(bad("no element found".into()));
    }
    root.ok_or_else(|| bad("no element found".into()))
}

fn push_text(
    stack: &mut [El],
    root: &Option<El>,
    s: &str,
    bad: &dyn Fn(String) -> String,
) -> Result<(), String> {
    match stack.last_mut() {
        // ElementTree `.text`: only what comes before the first child (the rest is a tail)
        Some(top) => {
            if top.children.is_empty() {
                top.text.push_str(s);
            }
        }
        None => {
            if (root.is_some() || !s.trim().is_empty()) && !s.trim().is_empty() {
                return Err(bad("syntax error: text outside the root element".into()));
            }
        }
    }
    Ok(())
}

/// Parse a SonarQube quality profile backup. French error messages.
pub fn read_sonar(xml: &str) -> Result<SonarProfile, String> {
    read_sonar_full(xml).map(|(p, _)| p)
}

/// Like `read_sonar`, with the extra information Python keeps (parent profile, duplicates, templates).
pub fn read_sonar_full(xml: &str) -> Result<(SonarProfile, SonarMeta), String> {
    if xml.len() > MAX_BYTES {
        return Err("Profil Sonar refusé : fichier trop volumineux".into());
    }
    if contains_doctype(xml) {
        return Err("Profil Sonar refusé : la déclaration DOCTYPE n'est pas autorisée".into());
    }
    let raw = xml.strip_prefix('\u{feff}').unwrap_or(xml);
    let root = parse_xml(raw)?;
    if root.name != "profile" {
        return Err(format!(
            "Ce fichier n'est pas une sauvegarde de profil Sonar (élément racine « {} »)",
            root.name
        ));
    }
    let name = root.child_text("name").trim().to_string();
    if name.is_empty() {
        return Err("Profil Sonar sans nom".into());
    }
    let language = root.child_text("language").trim();
    if language != "cpp" && language != "c" {
        return Err(format!("Langage de profil non pris en charge : « {language} » (attendu : cpp ou c)"));
    }
    let mut profile = SonarProfile { name, rules: BTreeMap::new() };
    let mut meta = SonarMeta { language: language.to_string(), ..SonarMeta::default() };
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for rules in root.children.iter().filter(|c| c.name == "rules") {
        for rule in rules.children.iter().filter(|c| c.name == "rule") {
            let repo = rule.child_text("repositoryKey").trim();
            let key = rule.child_text("key").trim();
            if repo.is_empty() || key.is_empty() {
                return Err("Règle de profil Sonar sans repositoryKey ou key".into());
            }
            let full = format!("{repo}:{key}");
            let mut params = BTreeMap::new();
            for ps in rule.children.iter().filter(|c| c.name == "parameters") {
                for p in ps.children.iter().filter(|c| c.name == "parameter") {
                    let pkey = p.child_text("key").trim();
                    if !pkey.is_empty() {
                        params.insert(pkey.to_string(), p.child_text("value").to_string());
                    }
                }
            }
            *seen.entry(full.clone()).or_insert(0) += 1;
            profile.rules.insert(full.clone(), params);
            meta.templates.remove(&full);
            let severity = rule.child_text("priority").trim().to_uppercase();
            let known = ["repositoryKey", "key", "priority", "parameters"];
            meta.rules.insert(
                full.clone(),
                RuleInfo {
                    severity: if SEVERITIES.contains(&severity.as_str()) { severity } else { String::new() },
                    extra: rule.children.iter().filter(|c| !known.contains(&c.name.as_str())).cloned().collect(),
                },
            );
            let template = rule.child_text("templateKey").trim();
            if !template.is_empty() {
                let t = if template.contains(':') { template.to_string() } else { format!("{repo}:{template}") };
                meta.templates.insert(full, t);
            }
        }
    }
    if let Some(p) = root.children.iter().find(|c| c.name.to_lowercase().starts_with("parent")) {
        let v = p.text.trim();
        meta.parent = Some(if v.is_empty() { p.name.clone() } else { v.to_string() });
    }
    meta.duplicates = seen.into_iter().filter(|(_, n)| *n > 1).collect();
    Ok((profile, meta))
}

// ---------------------------------------------------------------------------------------------------------
// YAML subset, read as LLVM reads it: every scalar stays its text
// ---------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum Y {
    Null,
    Str(String),
    Seq(Vec<Y>),
    /// (key, line of the key, value)
    Map(Vec<(String, usize, Y)>),
}

type R<T> = Result<T, String>;

struct Parser {
    c: Vec<char>,
    i: usize,
    line0: usize,
}

fn is_blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

impl Parser {
    fn new(text: &str, line0: usize) -> Self {
        Parser { c: text.chars().collect(), i: 0, line0 }
    }
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }
    fn at(&self, off: usize) -> Option<char> {
        self.c.get(self.i + off).copied()
    }
    fn col_at(&self, pos: usize) -> usize {
        let mut p = pos.min(self.c.len());
        let end = p;
        while p > 0 && self.c[p - 1] != '\n' {
            p -= 1;
        }
        end - p
    }
    fn line_at(&self, pos: usize) -> usize {
        self.line0 + self.c[..pos.min(self.c.len())].iter().filter(|&&x| x == '\n').count() + 1
    }
    fn err<T>(&self, msg: &str) -> R<T> {
        Err(format!("{} (ligne {})", msg, self.line_at(self.i)))
    }
    fn skip_inline_ws(&mut self) {
        while self.peek().is_some_and(is_blank) {
            self.i += 1;
        }
    }
    /// Skip blanks, line breaks and comments.
    fn skip_to_content(&mut self) {
        loop {
            match self.peek() {
                Some(' ') | Some('\t') | Some('\n') => self.i += 1,
                Some('#') if self.i == 0 || matches!(self.c[self.i - 1], ' ' | '\t' | '\n') => {
                    while self.peek().is_some_and(|c| c != '\n') {
                        self.i += 1;
                    }
                }
                _ => break,
            }
        }
    }
    fn is_dash(&self) -> bool {
        self.peek() == Some('-') && matches!(self.at(1), None | Some(' ') | Some('\t') | Some('\n'))
    }
    /// Only blanks and a comment may follow on the line.
    fn expect_eol(&mut self) -> R<()> {
        let save = self.i;
        self.skip_inline_ws();
        match self.peek() {
            None | Some('\n') => Ok(()),
            Some('#') if self.i > save || self.i == 0 || is_blank(self.c[self.i - 1]) => Ok(()),
            _ => self.err("did not find expected comment or line break"),
        }
    }

    fn parse_document(&mut self) -> R<Y> {
        let v = self.parse_node(-1, false, false)?;
        self.skip_to_content();
        if self.peek().is_some() {
            return self.err("did not find expected <document start>");
        }
        Ok(v)
    }

    fn parse_node(&mut self, parent: isize, seq_ok: bool, inline: bool) -> R<Y> {
        self.skip_to_content();
        let ch = match self.peek() {
            None => return Ok(Y::Null),
            Some(c) => c,
        };
        let col = self.col_at(self.i) as isize;
        let dash = self.is_dash();
        if col <= parent && !(seq_ok && col == parent && dash) {
            return Ok(Y::Null);
        }
        if dash {
            if inline {
                return self.err("block sequence entries are not allowed in this context");
            }
            return self.parse_block_seq(col as usize);
        }
        match ch {
            '[' | '{' => {
                let v = self.parse_flow_node()?;
                self.expect_eol()?;
                return Ok(v);
            }
            '|' | '>' => return self.parse_block_scalar(parent),
            '&' | '*' | '!' => return self.err("les ancres, alias et étiquettes YAML ne sont pas pris en charge"),
            '?' if matches!(self.at(1), None | Some(' ') | Some('\n')) => {
                return self.err("les clés complexes YAML ne sont pas prises en charge")
            }
            _ => {}
        }
        if !inline && self.is_map_key_start() {
            return self.parse_block_map(col as usize);
        }
        if ch == '"' || ch == '\'' {
            let s = self.parse_quoted()?;
            self.expect_eol()?;
            return Ok(Y::Str(s));
        }
        let s = self.parse_plain_block(parent)?;
        Ok(Y::Str(s))
    }

    /// Does the current line start with `key:` (plain or quoted key)?
    fn is_map_key_start(&self) -> bool {
        let n = self.c.len();
        let mut j = self.i;
        match self.c.get(j) {
            Some('\'') => {
                j += 1;
                while j < n && self.c[j] != '\n' {
                    if self.c[j] == '\'' {
                        if self.c.get(j + 1) == Some(&'\'') {
                            j += 2;
                            continue;
                        }
                        break;
                    }
                    j += 1;
                }
                if self.c.get(j) != Some(&'\'') {
                    return false;
                }
                j += 1;
            }
            Some('"') => {
                j += 1;
                while j < n && self.c[j] != '\n' {
                    if self.c[j] == '\\' {
                        j += 2;
                        continue;
                    }
                    if self.c[j] == '"' {
                        break;
                    }
                    j += 1;
                }
                if self.c.get(j) != Some(&'"') {
                    return false;
                }
                j += 1;
            }
            _ => {
                while j < n && self.c[j] != '\n' {
                    let ch = self.c[j];
                    if ch == '#' && j > self.i && is_blank(self.c[j - 1]) {
                        return false;
                    }
                    if ch == ':' && matches!(self.c.get(j + 1), None | Some(' ') | Some('\t') | Some('\n')) {
                        return true;
                    }
                    j += 1;
                }
                return false;
            }
        }
        while j < n && is_blank(self.c[j]) {
            j += 1;
        }
        self.c.get(j) == Some(&':') && matches!(self.c.get(j + 1), None | Some(' ') | Some('\t') | Some('\n'))
    }

    fn parse_map_key(&mut self) -> R<String> {
        if matches!(self.peek(), Some('"') | Some('\'')) {
            let s = self.parse_quoted()?;
            self.skip_inline_ws();
            return Ok(s);
        }
        let start = self.i;
        while let Some(ch) = self.peek() {
            if ch == ':' && matches!(self.at(1), None | Some(' ') | Some('\t') | Some('\n')) {
                break;
            }
            self.i += 1;
        }
        let s: String = self.c[start..self.i].iter().collect();
        Ok(s.trim().to_string())
    }

    fn parse_block_map(&mut self, col: usize) -> R<Y> {
        let mut entries = Vec::new();
        loop {
            let kpos = self.i;
            let key = self.parse_map_key()?;
            let line = self.line_at(kpos);
            if self.peek() != Some(':') {
                return self.err("could not find expected ':'");
            }
            self.i += 1;
            self.skip_inline_ws();
            let block = matches!(self.peek(), None | Some('\n') | Some('#'));
            let v = if block {
                self.parse_node(col as isize, true, false)?
            } else {
                self.parse_node(col as isize, false, true)?
            };
            entries.push((key, line, v));
            self.skip_to_content();
            if self.peek().is_none() {
                break;
            }
            let c2 = self.col_at(self.i);
            if c2 < col {
                break;
            }
            if c2 > col {
                return self.err("bad indentation of a mapping entry");
            }
            if self.is_dash() {
                break;
            }
            if !self.is_map_key_start() {
                return self.err("could not find expected ':'");
            }
        }
        Ok(Y::Map(entries))
    }

    fn parse_block_seq(&mut self, col: usize) -> R<Y> {
        let mut items = Vec::new();
        loop {
            self.i += 1; // '-'
            let v = self.parse_node(col as isize, false, false)?;
            items.push(v);
            self.skip_to_content();
            if self.peek().is_none() {
                break;
            }
            let c2 = self.col_at(self.i);
            if c2 < col {
                break;
            }
            if c2 > col {
                return self.err("bad indentation of a sequence entry");
            }
            if !self.is_dash() {
                break;
            }
        }
        Ok(Y::Seq(items))
    }

    /// Plain scalar of block context, possibly on several lines (folded).
    fn parse_plain_block(&mut self, parent: isize) -> R<String> {
        let n = self.c.len();
        let mut out = String::new();
        loop {
            let start = self.i;
            while let Some(ch) = self.peek() {
                if ch == '\n' || (ch == '#' && self.i > start && is_blank(self.c[self.i - 1])) {
                    break;
                }
                self.i += 1;
            }
            let seg: String = self.c[start..self.i].iter().collect();
            let seg = seg.trim_end_matches(is_blank);
            if seg.contains(": ") || seg.contains(":\t") || seg.ends_with(':') {
                return self.err("mapping values are not allowed here");
            }
            out.push_str(seg);
            if self.peek() != Some('\n') {
                break;
            }
            let ended = self.i;
            let mut j = self.i;
            let mut breaks = 0usize;
            let indent;
            loop {
                breaks += 1;
                j += 1;
                let ls = j;
                while j < n && is_blank(self.c[j]) {
                    j += 1;
                }
                if j >= n {
                    self.i = ended;
                    return Ok(out);
                }
                if self.c[j] == '\n' {
                    continue;
                }
                indent = j - ls;
                break;
            }
            if (indent as isize) <= parent || self.c[j] == '#' {
                self.i = ended;
                break;
            }
            if breaks == 1 {
                out.push(' ');
            } else {
                out.push_str(&"\n".repeat(breaks - 1));
            }
            self.i = j;
        }
        Ok(out)
    }

    fn parse_block_scalar(&mut self, parent: isize) -> R<Y> {
        let folded = self.peek() == Some('>');
        self.i += 1;
        let (mut strip, mut keep, mut explicit) = (false, false, 0usize);
        while let Some(ch) = self.peek() {
            match ch {
                '-' => strip = true,
                '+' => keep = true,
                '1'..='9' => explicit = ch.to_digit(10).unwrap() as usize,
                _ => break,
            }
            self.i += 1;
        }
        self.expect_eol()?;
        while self.peek().is_some_and(|c| c != '\n') {
            self.i += 1; // trailing comment
        }
        if self.peek() == Some('\n') {
            self.i += 1;
        }
        let n = self.c.len();
        let base = parent.max(0) as usize;
        let mut block_indent = if explicit > 0 { Some(base + explicit) } else { None };
        // (text, terminated by a line break)
        let mut lines: Vec<(String, bool)> = Vec::new();
        while self.i < n {
            let ls = self.i;
            let mut j = ls;
            while j < n && self.c[j] == ' ' {
                j += 1;
            }
            let indent = j - ls;
            let mut le = j;
            while le < n && self.c[le] != '\n' {
                le += 1;
            }
            let terminated = le < n;
            let blank = self.c[j..le].iter().all(|&c| is_blank(c));
            if blank && block_indent.is_none_or(|b| indent <= b || self.c[j..le].is_empty()) {
                lines.push((String::new(), terminated));
            } else {
                let bi = match block_indent {
                    Some(b) => b,
                    None => {
                        if (indent as isize) <= parent {
                            break;
                        }
                        block_indent = Some(indent);
                        indent
                    }
                };
                if indent < bi {
                    break;
                }
                lines.push((self.c[ls + bi..le].iter().collect(), terminated));
            }
            self.i = if terminated { le + 1 } else { le };
        }
        // trailing blank lines
        let mut trailing = 0;
        while lines.last().is_some_and(|(t, _)| t.is_empty()) {
            lines.pop();
            trailing += 1;
        }
        let mut out = String::new();
        if lines.is_empty() {
            if keep {
                out = "\n".repeat(trailing);
            }
            return Ok(Y::Str(out));
        }
        let mut pending = 0usize;
        let mut first = true;
        let mut prev_more = false;
        // leading blank lines were pushed as empty lines before the first content: recount
        for (text, _) in &lines {
            if text.is_empty() {
                pending += 1;
                continue;
            }
            let more = text.starts_with(' ') || text.starts_with('\t');
            if first {
                out.push_str(&"\n".repeat(pending));
            } else if folded && !prev_more && !more {
                if pending == 0 {
                    out.push(' ');
                } else {
                    out.push_str(&"\n".repeat(pending));
                }
            } else {
                out.push('\n');
                out.push_str(&"\n".repeat(pending));
            }
            out.push_str(text);
            pending = 0;
            prev_more = more;
            first = false;
        }
        let last_terminated = lines.last().map(|l| l.1).unwrap_or(false);
        if !strip && last_terminated {
            out.push('\n');
            if keep {
                out.push_str(&"\n".repeat(trailing));
            }
        }
        Ok(Y::Str(out))
    }

    fn parse_quoted(&mut self) -> R<String> {
        let quote = self.peek().unwrap();
        self.i += 1;
        let mut out = String::new();
        let mut protect = 0usize; // bytes of `out` whose trailing blanks are kept (escapes)
        loop {
            let ch = match self.peek() {
                None => return self.err("found unexpected end of stream while scanning a quoted scalar"),
                Some(c) => c,
            };
            if ch == quote {
                if quote == '\'' && self.at(1) == Some('\'') {
                    out.push('\'');
                    self.i += 2;
                    protect = out.len();
                    continue;
                }
                self.i += 1;
                return Ok(out);
            }
            if ch == '\n' || (ch == '\\' && quote == '"' && self.at(1) == Some('\n')) {
                let escaped = ch == '\\';
                if escaped {
                    self.i += 1;
                } else {
                    while out.len() > protect && out.ends_with(is_blank) {
                        out.pop();
                    }
                }
                // consume the break and following blank lines
                let mut breaks = 0usize;
                while self.peek() == Some('\n') {
                    breaks += 1;
                    self.i += 1;
                    self.skip_inline_ws();
                }
                if escaped {
                    out.push_str(&"\n".repeat(breaks - 1));
                } else if breaks == 1 {
                    out.push(' ');
                } else {
                    out.push_str(&"\n".repeat(breaks - 1));
                }
                protect = out.len();
                continue;
            }
            if ch == '\\' && quote == '"' {
                let e = match self.at(1) {
                    None => return self.err("found unexpected end of stream while scanning a quoted scalar"),
                    Some(e) => e,
                };
                self.i += 2;
                let simple = match e {
                    '0' => Some('\0'),
                    'a' => Some('\x07'),
                    'b' => Some('\x08'),
                    't' | '\t' => Some('\t'),
                    'n' => Some('\n'),
                    'v' => Some('\x0b'),
                    'f' => Some('\x0c'),
                    'r' => Some('\r'),
                    'e' => Some('\x1b'),
                    ' ' => Some(' '),
                    '"' => Some('"'),
                    '/' => Some('/'),
                    '\\' => Some('\\'),
                    'N' => Some('\u{85}'),
                    '_' => Some('\u{a0}'),
                    'L' => Some('\u{2028}'),
                    'P' => Some('\u{2029}'),
                    _ => None,
                };
                if let Some(s) = simple {
                    out.push(s);
                } else {
                    let len = match e {
                        'x' => 2,
                        'u' => 4,
                        'U' => 8,
                        _ => return self.err("found unknown escape character while scanning a double-quoted scalar"),
                    };
                    let hex: String = self.c[self.i..(self.i + len).min(self.c.len())].iter().collect();
                    let code = u32::from_str_radix(&hex, 16).ok().filter(|_| hex.len() == len);
                    match code.and_then(char::from_u32) {
                        Some(c) => out.push(c),
                        None => return self.err("found an invalid escape sequence in a double-quoted scalar"),
                    }
                    self.i += len;
                }
                protect = out.len();
                continue;
            }
            out.push(ch);
            self.i += 1;
        }
    }

    // ---- flow context -------------------------------------------------------------------------------

    fn flow_indicator(c: char) -> bool {
        matches!(c, ',' | '[' | ']' | '{' | '}')
    }

    fn parse_flow_node(&mut self) -> R<Y> {
        self.skip_to_content();
        match self.peek() {
            None => self.err("found unexpected end of stream in a flow collection"),
            Some('[') => self.parse_flow_seq(),
            Some('{') => self.parse_flow_map(),
            Some('"') | Some('\'') => Ok(Y::Str(self.parse_quoted()?)),
            Some('&') | Some('*') | Some('!') => {
                self.err("les ancres, alias et étiquettes YAML ne sont pas pris en charge")
            }
            Some(_) => {
                let s = self.parse_plain_flow();
                if s.is_empty() {
                    self.err("expected a node in a flow collection")
                } else {
                    Ok(Y::Str(s))
                }
            }
        }
    }

    fn parse_plain_flow(&mut self) -> String {
        let mut out = String::new();
        loop {
            let start = self.i;
            while let Some(ch) = self.peek() {
                if ch == '\n' || Self::flow_indicator(ch) {
                    break;
                }
                if ch == ':'
                    && matches!(self.at(1), None | Some(' ') | Some('\t') | Some('\n'))
                    || ch == ':' && self.at(1).is_some_and(Self::flow_indicator)
                {
                    break;
                }
                if ch == '#' && self.i > start && is_blank(self.c[self.i - 1]) {
                    break;
                }
                self.i += 1;
            }
            let seg: String = self.c[start..self.i].iter().collect();
            out.push_str(seg.trim_end_matches(is_blank));
            if self.peek() != Some('\n') {
                break;
            }
            let mut j = self.i;
            let mut breaks = 0usize;
            while j < self.c.len() && (self.c[j] == '\n' || is_blank(self.c[j])) {
                if self.c[j] == '\n' {
                    breaks += 1;
                }
                j += 1;
            }
            match self.c.get(j) {
                None => break,
                Some(&c) if Self::flow_indicator(c) || c == '#' => break,
                Some(&c)
                    if c == ':' && matches!(self.c.get(j + 1), None | Some(' ') | Some('\t') | Some('\n')) =>
                {
                    break
                }
                _ => {}
            }
            if breaks == 1 {
                out.push(' ');
            } else {
                out.push_str(&"\n".repeat(breaks - 1));
            }
            self.i = j;
        }
        out.trim().to_string()
    }

    fn parse_flow_seq(&mut self) -> R<Y> {
        self.i += 1;
        let mut items = Vec::new();
        loop {
            self.skip_to_content();
            match self.peek() {
                None => return self.err("expected ',' or ']', but got end of stream"),
                Some(']') => {
                    self.i += 1;
                    break;
                }
                _ => {}
            }
            let kpos = self.i;
            let node = self.parse_flow_node()?;
            self.skip_inline_ws();
            let item = match (&node, self.peek()) {
                (Y::Str(k), Some(':')) => {
                    let key = k.clone();
                    self.i += 1;
                    self.skip_to_content();
                    let v = if matches!(self.peek(), Some(',') | Some(']')) { Y::Null } else { self.parse_flow_node()? };
                    Y::Map(vec![(key, self.line_at(kpos), v)])
                }
                _ => node,
            };
            items.push(item);
            self.skip_to_content();
            match self.peek() {
                Some(',') => self.i += 1,
                Some(']') => {
                    self.i += 1;
                    break;
                }
                _ => return self.err("expected ',' or ']'"),
            }
        }
        Ok(Y::Seq(items))
    }

    fn parse_flow_map(&mut self) -> R<Y> {
        self.i += 1;
        let mut entries = Vec::new();
        loop {
            self.skip_to_content();
            match self.peek() {
                None => return self.err("expected ',' or '}', but got end of stream"),
                Some('}') => {
                    self.i += 1;
                    break;
                }
                _ => {}
            }
            let kpos = self.i;
            let key = match self.parse_flow_node()? {
                Y::Str(s) => s,
                _ => return self.err("les clés complexes YAML ne sont pas prises en charge"),
            };
            self.skip_to_content();
            let v = if self.peek() == Some(':') {
                self.i += 1;
                self.skip_to_content();
                if matches!(self.peek(), Some(',') | Some('}')) { Y::Null } else { self.parse_flow_node()? }
            } else {
                Y::Null
            };
            entries.push((key, self.line_at(kpos), v));
            self.skip_to_content();
            match self.peek() {
                Some(',') => self.i += 1,
                Some('}') => {
                    self.i += 1;
                    break;
                }
                _ => return self.err("expected ',' or '}'"),
            }
        }
        Ok(Y::Map(entries))
    }
}

/// Split a YAML stream into documents (marker lines `---` and `...` at column 0).
/// Returns (text, number of lines before it).
fn split_documents(text: &str) -> Vec<(String, usize)> {
    let marker = |line: &str, m: &str| {
        line.starts_with(m) && line[m.len()..].chars().next().is_none_or(|c| c == ' ' || c == '\t')
    };
    let mut docs = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    let mut start = 0usize;
    for (idx, line) in text.split('\n').enumerate() {
        if marker(line, "---") {
            docs.push((cur.join("\n"), start));
            cur = vec![format!("   {}", &line[3..])];
            start = idx;
        } else if marker(line, "...") {
            docs.push((cur.join("\n"), start));
            cur = Vec::new();
            start = idx + 1;
        } else if line.starts_with('%') && cur.iter().all(|l| l.trim().is_empty() || l.trim_start().starts_with('#')) {
            cur.push(String::new()); // directive
        } else {
            cur.push(line.to_string());
        }
    }
    docs.push((cur.join("\n"), start));
    docs
}

fn find_duplicate(v: &Y) -> Option<(String, usize)> {
    match v {
        Y::Map(entries) => {
            let mut seen: Vec<&str> = Vec::new();
            for (k, line, _) in entries {
                if seen.contains(&k.as_str()) {
                    return Some((k.clone(), *line));
                }
                seen.push(k);
            }
            entries.iter().find_map(|(_, _, c)| find_duplicate(c))
        }
        Y::Seq(items) => items.iter().find_map(find_duplicate),
        _ => None,
    }
}

const REFUSED_TAIL: &str = "clang-tidy refuse ce fichier (« duplicated mapping key »), aucune de ses entrées n'est appliquée";

/// The first non-empty YAML document of the stream, as clang-tidy reads it (later ones are never parsed).
fn first_document(text: &str) -> Result<Option<Y>, String> {
    for (doc, line0) in split_documents(text) {
        let mut p = Parser::new(&doc, line0);
        let v = p.parse_document().map_err(|e| format!("Fichier .clang-tidy illisible : {e}"))?;
        if matches!(v, Y::Null) {
            continue;
        }
        if let Some((key, line)) = find_duplicate(&v) {
            return Err(format!(
                "Fichier .clang-tidy refusé : clé « {key} » répétée (ligne {line}) : {REFUSED_TAIL}"
            ));
        }
        return Ok(Some(v));
    }
    Ok(None)
}

// ---------------------------------------------------------------------------------------------------------
// .clang-tidy
// ---------------------------------------------------------------------------------------------------------

const TOP_KEYS: [&str; 16] = [
    "Checks",
    "WarningsAsErrors",
    "HeaderFileExtensions",
    "ImplementationFileExtensions",
    "HeaderFilterRegex",
    "ExcludeHeaderFilterRegex",
    "FormatStyle",
    "User",
    "CheckOptions",
    "ExtraArgs",
    "ExtraArgsBefore",
    "RemovedArgs",
    "InheritParentConfig",
    "UseColor",
    "SystemHeaders",
    "CustomChecks",
];

/// What the `.clang-tidy` holds beyond `TidyConfig`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TidyMeta {
    /// False when the file has no `Checks` key (clang-tidy checks nothing; `TidyConfig::checks` is then "",
    /// which `enabled_checks` would read as one empty item: use `tidy_enabled`).
    pub checks_present: bool,
    /// InheritParentConfig holds something that is not a boolean: clang-tidy refuses the whole file.
    pub inherit_error: Option<String>,
}

const NON_SCALAR: &str = "valeur non scalaire";

fn scalar(v: &Y) -> Result<String, String> {
    match v {
        Y::Null => Ok(String::new()),
        Y::Str(s) => Ok(s.clone()),
        _ => Err(NON_SCALAR.into()),
    }
}

fn get<'a>(entries: &'a [(String, usize, Y)], key: &str) -> Option<&'a Y> {
    entries.iter().find(|(k, _, _)| k == key).map(|(_, _, v)| v)
}

/// llvm::yaml::parseBool: these spellings only.
pub fn llvm_bool(text: &str) -> Option<bool> {
    match text {
        "y" | "Y" | "yes" | "Yes" | "YES" | "true" | "True" | "TRUE" | "on" | "On" | "ON" => Some(true),
        "n" | "N" | "no" | "No" | "NO" | "false" | "False" | "FALSE" | "off" | "Off" | "OFF" => Some(false),
        _ => None,
    }
}

/// A boolean check option as clang-tidy reads it: parseBool, else a base-10 integer (!= 0); None if invalid.
pub fn option_bool(text: &str) -> Option<bool> {
    let t = text.trim();
    if let Some(b) = llvm_bool(t) {
        return Some(b);
    }
    let digits = t.strip_prefix('-').unwrap_or(t);
    if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
        return Some(digits.chars().any(|c| c != '0'));
    }
    None
}

/// Parse a `.clang-tidy` file. French error messages; a file clang-tidy refuses is an error.
pub fn read_tidy(yaml: &str) -> Result<TidyConfig, String> {
    read_tidy_full(yaml).map(|(t, _)| t)
}

/// Like `read_tidy`, with the extra information Python keeps (`checks` absent, `inherit_error`).
pub fn read_tidy_full(yaml: &str) -> Result<(TidyConfig, TidyMeta), String> {
    if yaml.len() > MAX_BYTES {
        return Err("Fichier .clang-tidy illisible : fichier trop volumineux".into());
    }
    let text = yaml.strip_prefix('\u{feff}').unwrap_or(yaml).replace("\r\n", "\n").replace('\r', "\n");
    let data = first_document(&text)?.unwrap_or(Y::Map(Vec::new()));
    let entries = match &data {
        Y::Map(e) => e,
        _ => return Err("Fichier .clang-tidy invalide : un mapping YAML est attendu".into()),
    };
    let out = parse_tidy_data(entries).map_err(|e| {
        if e == NON_SCALAR {
            "Fichier .clang-tidy invalide : valeur non scalaire dans Checks ou CheckOptions".to_string()
        } else {
            e
        }
    })?;
    for (k, _, _) in entries {
        if !TOP_KEYS.contains(&k.as_str()) {
            let near = TOP_KEYS.iter().find(|t| t.to_lowercase() == k.to_lowercase());
            let hint = near.map(|n| format!(" (la clé lue est « {n} », casse comprise)")).unwrap_or_default();
            return Err(format!(
                "Fichier .clang-tidy refusé : clé « {k} » inconnue de clang-tidy{hint} : clang-tidy refuse ce \
                 fichier (« unknown key »), aucune de ses entrées n'est appliquée"
            ));
        }
    }
    Ok(out)
}

fn parse_tidy_data(entries: &[(String, usize, Y)]) -> Result<(TidyConfig, TidyMeta), String> {
    let mut meta = TidyMeta::default();
    let checks = match get(entries, "Checks") {
        None | Some(Y::Null) => String::new(),
        Some(Y::Seq(items)) => {
            meta.checks_present = true;
            items.iter().map(scalar).collect::<Result<Vec<_>, _>>()?.join(",")
        }
        Some(Y::Str(s)) => {
            meta.checks_present = true;
            s.clone()
        }
        Some(Y::Map(_)) => return Err("Champ Checks invalide".into()),
    };
    let mut options = BTreeMap::new();
    match get(entries, "CheckOptions") {
        Some(Y::Map(m)) => {
            for (k, _, v) in m {
                options.insert(k.clone(), scalar(v)?);
            }
        }
        Some(Y::Seq(items)) => {
            for item in items {
                let m = match item {
                    Y::Map(m) => m,
                    _ => return Err("Entrée CheckOptions invalide".into()),
                };
                let key = get(m, "key").ok_or("Entrée CheckOptions invalide")?;
                let value = match get(m, "value") {
                    Some(v) => scalar(v)?,
                    None => String::new(),
                };
                options.insert(scalar(key)?, value);
            }
        }
        None | Some(Y::Null) => {}
        Some(Y::Str(_)) => return Err("Champ CheckOptions invalide".into()),
    }
    let mut cfg = TidyConfig { checks, options, inherit: false, warnings: Vec::new() };
    match get(entries, "InheritParentConfig") {
        None | Some(Y::Null) => {}
        Some(raw) => {
            let flag = match raw {
                Y::Str(s) => llvm_bool(s),
                _ => None,
            };
            if flag.is_none() {
                let shown = match raw {
                    Y::Str(s) => s.clone(),
                    _ => "?".to_string(),
                };
                let msg = format!(
                    "valeur « {shown} » invalide pour InheritParentConfig : clang-tidy refuse ce fichier \
                     (« invalid boolean »), aucune de ses entrées n'est appliquée"
                );
                meta.inherit_error = Some(msg.clone());
                cfg.warnings.push(msg);
            }
            cfg.inherit = flag == Some(true);
        }
    }
    Ok((cfg, meta))
}

// ---------------------------------------------------------------------------------------------------------
// Checks globs
// ---------------------------------------------------------------------------------------------------------

/// `Enabled` plus what Python also returns.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EnabledFull {
    pub enabled: Vec<String>,
    pub unmatched: Vec<String>,
    /// Enabled names whose diagnostics are shown: the clang-analyzer-core.* checks clang-tidy adds by itself
    /// are listed in `enabled` but their warnings are suppressed.
    pub reporting: Vec<String>,
}

const TRIM: [char; 6] = [' ', '\t', '\n', '\x0b', '\x0c', '\r'];

/// `(negative, text)` items of a Checks string, split as clang-tidy's GlobList does: trim, an optional '-',
/// text up to the next ',' or newline, trimmed; stop when only blanks remain. So `a,,b` and `` hold an empty
/// item, `a, ` and `a,\n` do not. None: no item.
pub fn glob_items(globs: Option<&str>) -> Vec<(bool, String)> {
    let mut items = Vec::new();
    let mut rest = match globs {
        None => return items,
        Some(g) => g,
    };
    loop {
        rest = rest.trim_matches(&TRIM[..]);
        let negative = rest.starts_with('-');
        if negative {
            rest = &rest[1..];
        }
        let cut = rest.find([',', '\n']).unwrap_or(rest.len());
        items.push((negative, rest[..cut].trim_matches(&TRIM[..]).to_string()));
        rest = if cut < rest.len() { &rest[cut + 1..] } else { "" };
        if rest.trim_matches(&TRIM[..]).is_empty() {
            return items;
        }
    }
}

/// `*` is the only wildcard; the whole name must match.
fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut mark) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Positive clang-diagnostic* items of a Checks string still in effect after the later items (the built-in
/// clang-diagnostic-* first): compiler warnings clang-tidy reports, never examined against Sonar.
pub fn diagnostic_globs(globs: Option<&str>) -> Vec<String> {
    let mut items = vec![(false, BUILTIN_DEFAULT.to_string())];
    items.extend(glob_items(globs));
    let mut out: Vec<String> = Vec::new();
    for (i, (negative, pattern)) in items.iter().enumerate() {
        if *negative || !pattern.starts_with("clang-diagnostic") {
            continue;
        }
        let mut state = true;
        for (neg, later) in &items[i + 1..] {
            if glob_match(later, pattern) {
                state = !*neg;
            }
        }
        if state && !out.contains(pattern) {
            out.push(pattern.clone());
        }
    }
    out
}

/// Apply a clang-tidy Checks string to a list of check names (GlobList semantics: items separated by commas
/// or newlines, '-' negates, '*' is the only wildcard, last match wins, the built-in clang-diagnostic-* first).
/// `None` means the file has no Checks key: no item at all.
pub fn enabled_checks_full(globs: Option<&str>, names: &[String]) -> EnabledFull {
    let mut rules = vec![(true, BUILTIN_DEFAULT.to_string())];
    let mut unmatched: Vec<String> = Vec::new();
    for (negative, pattern) in glob_items(globs) {
        rules.push((!negative, pattern.clone()));
        let item = if negative { format!("-{pattern}") } else { pattern.clone() };
        if !pattern.starts_with("clang-diagnostic")
            && !names.iter().any(|n| glob_match(&pattern, n))
            && !unmatched.contains(&item)
        {
            unmatched.push(item);
        }
    }
    let mut enabled: Vec<String> = Vec::new();
    for name in names {
        let mut state = false;
        for (positive, pattern) in &rules {
            if glob_match(pattern, name) {
                state = *positive;
            }
        }
        if state {
            enabled.push(name.clone());
        }
    }
    // Observed with clang-tidy 23.1.4: as soon as one clang-analyzer-* check is enabled, every
    // clang-analyzer-core.* check is listed too, even if negated; their diagnostics stay filtered out.
    let reporting = enabled.clone();
    if enabled.iter().any(|n| n.starts_with("clang-analyzer-")) {
        enabled = names
            .iter()
            .filter(|n| reporting.contains(n) || n.starts_with(ANALYZER_CORE))
            .cloned()
            .collect();
    }
    EnabledFull { enabled, unmatched, reporting }
}

/// `enabled_checks_full` without the `reporting` list.
pub fn enabled_checks(globs: &str, names: &[String]) -> Enabled {
    let full = enabled_checks_full(Some(globs), names);
    Enabled { enabled: full.enabled, unmatched: full.unmatched }
}

/// Checks of a parsed `.clang-tidy` applied to `names`, `Checks` absent (`meta.checks_present` false)
/// meaning no item at all.
pub fn tidy_enabled(tidy: &TidyConfig, meta: &TidyMeta, names: &[String]) -> EnabledFull {
    enabled_checks_full(if meta.checks_present { Some(&tidy.checks) } else { None }, names)
}
