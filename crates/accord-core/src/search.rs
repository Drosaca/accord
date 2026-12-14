//! Rule search: BM25F over the Sonar rules, FR/EN aware.
//!
//! Pipeline: lowercase, accent folding, identifier splitting (snake_case, camelCase),
//! FR/EN stop words, light stemming, a curated C++ synonym table (FR <-> EN <-> idiom),
//! bigram bonus. The score is the idf-weighted fraction of the query that the rule
//! explains (0..=1), so the confidence bands mean something: a query that talks about
//! something the rule base does not cover leaves most of its weight unmatched and
//! lands in "faible".
use crate::*;
use regex::Regex;
use std::collections::{BTreeSet, HashMap, HashSet};

// ---------------------------------------------------------------- text analysis

fn fold(c: char) -> Option<char> {
    Some(match c {
        'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'ö' | 'õ' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        'œ' => return None, // handled by caller (two letters)
        _ => c,
    })
}

/// Lowercase and fold accents; apostrophes and typographic quotes become spaces.
pub fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(|c| c.to_lowercase()) {
        match c {
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            '’' | '\'' | '`' | '‘' => out.push(' '),
            _ => out.push(fold(c).unwrap_or(c)),
        }
    }
    out
}

const STOP: &str = "\
le la les un une des du de d l au aux et ou en a à dans par pour sur avec sans sous vers chez entre \
ce cet cette ces se sa son ses leur leurs ne n pas plus que qu qui quoi dont où si ni y \
est sont etre ete soit sera doit doivent doivent devrait devraient peut peuvent faut falloir \
il elle ils elles on nous vous je tu me te nos vos mon ma mes ton ta tes \
tout tous toute toutes toujours jamais aucun aucune meme tres bien svp \
comme mais donc car lors sauf apres avant cas chaque \
the a an of to in on at by for from with without and or not no do does did don t is are be been being \
should shall must may might can could would will it its this that these those as if then than \
any all each every always never only also into onto over under up out per via too very \
std use used uses utiliser utilise utilises utilisee utilisees utilisation \
rule rules regle regles prefer preferer prefere avoid eviter leave need needs needed want repo repository depot ensure veiller \
please merci faire fait make makes get";

fn stop_set() -> &'static HashSet<String> {
    use std::sync::OnceLock;
    static S: OnceLock<HashSet<String>> = OnceLock::new();
    S.get_or_init(|| STOP.split_whitespace().map(normalize).collect())
}

/// Light FR/EN stemmer: two passes of longest-suffix stripping, then z -> s.
pub fn stem(w: &str) -> String {
    const SUF: &[&str] = &[
        "issements", "issement", "elles", "elle", "ives", "ive", "ements", "ement", "ations", "ation", "ateurs", "ateur", "ables", "able", "ibles",
        "ible", "ances", "ance", "ences", "ence", "ments", "ment", "ities", "ity", "ions", "ion", "eurs", "eur",
        "ings", "ing", "ers", "er", "ees", "ee", "ies", "es", "ed", "al", "aux", "s", "x", "e",
    ];
    let mut cur = w.to_string();
    if cur.len() <= 3 || cur.chars().any(|c| c.is_ascii_digit()) {
        return cur.replace('z', "s");
    }
    for _ in 0..2 {
        let mut done = true;
        for s in SUF {
            if cur.len() >= s.len() + 3 && cur.ends_with(s) {
                let cut = cur.len() - s.len();
                cur.truncate(cut);
                match *s {
                    "elles" | "elle" => cur.push_str("el"),
                    "ives" | "ive" => cur.push_str("if"),
                    _ => {}
                }
                // "ies" -> "y" family: keep a single canonical form
                done = false;
                break;
            }
        }
        if done {
            break;
        }
    }
    // collapse trailing doubled letter (running -> run, cannot matter much)
    let b: Vec<char> = cur.chars().collect();
    if b.len() > 4 && b[b.len() - 1] == b[b.len() - 2] && !matches!(b[b.len() - 1], 'l' | 's') {
        cur.pop();
    }
    cur.replace('z', "s")
}

#[derive(Debug, Clone)]
struct Tok {
    surface: String,
    stem: String,
    /// Part of a compound identifier (snake_case / camelCase piece).
    part: bool,
}

/// Split into identifier-like words, expanding compounds into whole + parts.
fn tokens(text: &str) -> Vec<Tok> {
    let stop = stop_set();
    let mut out = Vec::new();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut Vec<Tok>| {
        if word.is_empty() {
            return;
        }
        // camelCase / snake_case parts, computed on the original casing
        let mut parts: Vec<String> = Vec::new();
        let mut cur = String::new();
        let chars: Vec<char> = word.chars().collect();
        for (i, &c) in chars.iter().enumerate() {
            if c == '_' {
                if !cur.is_empty() {
                    parts.push(std::mem::take(&mut cur));
                }
                continue;
            }
            if i > 0 && c.is_uppercase() && chars[i - 1].is_lowercase() && !cur.is_empty() {
                parts.push(std::mem::take(&mut cur));
            }
            cur.push(c);
        }
        if !cur.is_empty() {
            parts.push(cur);
        }
        let whole = normalize(&word.replace('_', "_"));
        let emit = |s: &str, part: bool, out: &mut Vec<Tok>| {
            let n = normalize(s);
            let n = n.trim_matches('_').to_string();
            if n.chars().count() < 2 || n.chars().all(|c| c.is_ascii_digit()) {
                return;
            }
            if !part && stop.contains(&n) {
                return;
            }
            if part && stop.contains(&n) {
                return;
            }
            out.push(Tok { stem: stem(&n), surface: n, part });
        };
        if parts.len() > 1 {
            emit(&whole, false, out);
            for p in &parts {
                emit(p, true, out);
            }
        } else {
            emit(&whole, false, out);
        }
        word.clear();
    };
    for c in text.chars() {
        if c.is_alphanumeric() || c == '_' {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
        }
    }
    flush(&mut word, &mut out);
    out
}

// ------------------------------------------------------------------ synonyms

/// Groups of equivalent terms (FR / EN / usual C++ idiom). Each member is a phrase.
/// Matching is done on stemmed, stop-word-free token sequences. A query word (or phrase)
/// equal to one member may be explained by any other member of the group: the other
/// member can stand in for it in a rule, at a discount. Synonyms never add weight to
/// the query, they only rescue words the rule text expresses differently.
const SYNONYMS: &[&[&str]] = &[
    // naming
    &["pascalcase", "camelcase", "snake_case", "kebab-case", "naming convention", "convention de nommage", "nommage"],
    &["nom", "name", "naming"],
    &["classe", "class", "struct", "structure"],
    &["fonction", "function", "methode", "method", "routine"],
    &["parametre", "parameter", "argument"],
    &["constante", "constant"],
    &["constructeur", "constructor"],
    &["destructeur", "destructor"],
    &["heritage", "inheritance", "classe de base", "base class"],
    &["virtuel", "virtual", "polymorphe", "polymorphic"],
    &["surcharge", "override", "redefinir", "redefinie", "overriding"],
    &["explicit", "explicite", "conversion implicite", "implicit conversion"],
    // layout and formatting
    &["tabulation", "tab", "tabs", "tabulation characters"],
    &["indentation", "indent", "formatage", "formatting", "format"],
    &["espaces de fin", "trailing whitespace", "trailing whitespaces", "espaces en fin de ligne"],
    &["retour a la ligne", "newline", "fin de fichier", "end of file", "eof"],
    &["accolade", "curly brace", "curly braces", "brace", "compound statement", "instruction composee"],
    &["instruction", "statement"],
    &["ligne", "line"],
    &["commentaire", "comment", "commented-out"],
    &["code mort", "dead code", "code commente", "commented-out code"],
    // size and complexity
    &["complexite cyclomatique", "cyclomatic complexity"],
    &["complexite cognitive", "cognitive complexity"],
    &["nombre magique", "magic number", "litteral", "literal"],
    &["max", "maximum", "limite", "limitee", "limit", "limited", "at most", "au plus", "trop", "too many", "too high", "too long", "trop eleve", "excessive", "depasser", "exceed", "exceeds", "plus de"],
    // memory and ownership
    &["pointeur intelligent", "smart pointer", "unique_ptr", "shared_ptr", "raii"],
    &["memoire", "memory", "allocation", "allocate"],
    &["fuite memoire", "memory leak", "leak", "liberer", "release"],
    &["new", "delete", "gestion manuelle", "managed manually", "manual", "manuellement", "a la main", "by hand", "manually"],
    &["malloc", "free", "calloc", "realloc", "c-style memory allocation", "allocation de style c", "routine d'allocation"],
    &["tableau", "array", "c-style array", "tableau c", "c array"],
    &["verrou", "lock", "mutex", "lock_guard", "scoped_lock", "unique_lock", "unlock"],
    &["nullptr", "null", "pointeur nul", "null pointer", "null-pointer-constant"],
    &["reference", "const reference", "reference const", "passage par reference", "pass by reference", "reference to const"],
    &["copie", "copy", "passage par valeur", "pass by value", "large object", "gros objets"],
    // casts and types
    &["cast", "conversion", "cast a la c", "c-style cast", "notation fonctionnelle", "functional notation"],
    &["enum", "enumeration", "enum class", "scoped enumeration", "enumeration a portee"],
    &["initialiser", "initialize", "initialisation", "initialized", "non initialisee", "uninitialized"],
    &["declaration", "declare", "declared"],
    // exceptions
    &["exception", "throw", "thrown", "lancer", "lever", "levee"],
    &["catch", "attraper", "capturer", "capture", "caught", "catch all"],
    &["exception generique", "generic exception", "catch(std::exception)", "exception de base"],
    &["valeur de retour", "return value", "nodiscard", "code d'erreur", "error code"],
    &["point de sortie", "single return", "single point of exit", "sortie unique", "exit point", "return"],
    // globals, macros, headers
    &["variable globale", "global variable", "etat global", "global mutable state", "global state", "etat partage"],
    &["macro", "#define", "preprocesseur", "preprocessor"],
    &["constexpr", "constante de compilation", "compile-time constant"],
    &["header", "en-tete", "header file", "fichier d'en-tete"],
    &["using namespace", "using-directive", "directive using", "espace de noms"],
    // strings, io
    &["chaine", "string", "string_view", "chaine de caracteres"],
    &["lecture seule", "read-only", "readonly"],
    &["endl", "std::endl", "flush"],
    // security
    &["mot de passe", "password", "identifiants", "credentials", "credential", "secret", "cle api", "api key", "jeton", "token"],
    &["en dur", "hard-coded", "hardcoded", "hard coded", "code en dur"],
    &["injection", "injection de commande", "command injection", "commande shell", "os command", "commande systeme", "shell"],
    &["entree utilisateur", "user input", "donnees utilisateur", "user-controlled", "tainted", "non fiable", "untrusted"],
    &["certificat", "certificate", "ssl", "tls", "https", "x509"],
    &["verifier", "verification", "verify", "verified", "check", "controler", "valider", "validation", "validite", "valid"],
    &["hachage", "hash", "hashing", "md5", "sha1", "sha-1", "empreinte", "digest"],
    &["faible", "weak", "insecure", "non sur", "dangereux", "unsafe", "vulnerable"],
    &["aleatoire", "random", "prng", "rand", "srand", "rng", "random number generator", "generateur aleatoire"],
    &["fonction non sure", "insecure function", "strcpy", "sprintf", "gets", "strcat", "fonction dangereuse", "unsafe function"],
    &["fichier temporaire", "temporary file", "temp file", "tmpnam", "mktemp", "tmpfile"],
    &["chiffrement", "encryption", "crypto", "cryptographie", "cryptography", "cipher", "chiffrer"],
    // misc
    &["switch", "case", "cas par defaut", "default clause", "default case", "clause par defaut", "default"],
    &["todo", "fixme", "ticket", "dette technique"],
    &["thread", "concurrence", "concurrency", "concurrent", "data race", "course aux donnees"],
    &["goto", "saut", "jump", "etiquette", "label"],
    &["assertion", "assert"],
    &["boucle", "loop"],
    &["include", "inclusion", "inclure", "#include"],
    &["template", "modele", "gabarit"],
    &["move", "deplacement", "semantique de deplacement", "std::move", "rvalue"],
    &["binaire", "binary", "bitwise", "bit a bit", "operateur binaire"],
    &["double", "float", "flottant", "virgule flottante", "floating point"],
    &["egalite", "equality", "comparaison", "comparison", "compare"],
];

type SynTable = Vec<Vec<Vec<String>>>;

/// Stem sequences of each synonym member (stop words removed, parts excluded).
fn syn_table() -> &'static SynTable {
    use std::sync::OnceLock;
    static T: OnceLock<SynTable> = OnceLock::new();
    T.get_or_init(|| {
        SYNONYMS
            .iter()
            .map(|g| {
                g.iter()
                    .map(|m| tokens(m).into_iter().filter(|t| !t.part).map(|t| t.stem).collect::<Vec<_>>())
                    .filter(|v| !v.is_empty())
                    .collect()
            })
            .collect()
    })
}

// ----------------------------------------------------------------------- index

const W_TITLE: f64 = 3.0;
const W_NAME: f64 = 3.0;
const W_KW_FR: f64 = 2.2;
const W_KW_EN: f64 = 2.2;
const W_TAGS: f64 = 1.0;
const W_SUMMARY: f64 = 0.4;
const K1: f64 = 1.2;
const B: f64 = 0.7;
/// Weighted tf of a term found once in a title-weight field: full strength.
const REF_WTF: f64 = 3.0;
const PART_WEIGHT: f64 = 0.5;
/// Strength discount of a term matched through a synonym.
const SYN_DISCOUNT: f64 = 0.8;
const BIGRAM_WEIGHT: f64 = 0.35;
/// Key words: those weighing at least this share of the heaviest query word.
const KEY_RATIO: f64 = 0.8;
const KEY_MIN_STRENGTH: f64 = 0.5;
/// idf cap of query words that the rule base does not know but a synonym explains.
/// idf cap of words absent from the rule base (filler in a sentence must not sink a match).
const UNKNOWN_IDF_CAP: f64 = 4.5;
const EXPLAINED_IDF_CAP: f64 = 3.0;
/// Scores closer than this to the best remaining one count as a tie.
const TIE_EPS: f64 = 0.02;

/// Table rows: hits looked at per column before the columns are combined.
const ROW_DEPTH: usize = 60;
/// Table rows: total idf of a cell that can be trusted alone (two or three specific words).
const FULL_TRUST_MASS: f64 = 10.0;
const MIN_TRUST: f64 = 0.3;
/// Weight of a column whose value never changes: small, not zero, so a row always has a query.
const MIN_VARIETY: f64 = 0.02;

/// An identifier, date or number: one word with a digit ("R-012", "2024-03-12").
fn is_code(cell: &str) -> bool {
    let c = cell.trim();
    !c.contains(char::is_whitespace) && c.chars().any(|x| x.is_ascii_digit())
}

/// How much the values of a column vary: 1 when every row differs. Squared, so that a category
/// column is already light in a table of a few rows.
fn column_variety(rows: &[Vec<String>], c: usize) -> f64 {
    let values: Vec<String> = rows.iter().filter_map(|r| r.get(c)).map(|t| normalize(t.trim())).filter(|t| !t.is_empty()).collect();
    if values.len() < 2 {
        return 1.0;
    }
    let distinct = values.iter().collect::<HashSet<_>>().len();
    ((distinct - 1) as f64 / (values.len() - 1) as f64).powi(2).max(MIN_VARIETY)
}

struct Doc {
    key: String,
    title_fr: String,
    name: String,
    deprecated: bool,
    /// stems of the title and name fields (what the rule is called, as opposed to keywords/summary)
    title_terms: HashSet<String>,
    /// term -> length-normalised weighted tf (BM25F)
    terms: HashMap<String, f64>,
    bigrams: HashSet<(String, String)>,
}

pub struct Index {
    docs: Vec<Doc>,
    df: HashMap<String, usize>,
    /// Keys of the default profile (tie-break: general rules before variants).
    default_active: BTreeSet<String>,
}

fn bm25_sat(wtf: f64) -> f64 {
    wtf * (K1 + 1.0) / (wtf + K1)
}

/// Strength 0..=1 of a term in a document.
fn strength(doc: &Doc, stem: &str, sat_ref: f64) -> f64 {
    doc.terms.get(stem).map_or(0.0, |w| (bm25_sat(*w) / sat_ref).min(1.0))
}

struct SynHit {
    /// Indexes (into the query token list) of the words the member covers.
    cover: Vec<usize>,
    alts: Vec<Vec<String>>,
    via: String,
}

impl Index {
    pub fn build(kb: &Kb) -> Index {
        let rules = &kb.sonar_rules_ui;
        let weights = [W_TITLE, W_NAME, W_KW_FR, W_KW_EN, W_TAGS, W_SUMMARY];
        let nf = weights.len();
        // per doc, per field: term -> tf, and the field length
        let mut raw: Vec<Vec<(HashMap<String, f64>, f64)>> = Vec::with_capacity(rules.len());
        let mut meta = Vec::with_capacity(rules.len());
        let mut lens = vec![0.0f64; nf];
        for r in rules {
            let title = r.title_fr.clone().unwrap_or_default();
            let texts = [
                title.clone(),
                r.name.clone(),
                r.keywords_fr.join(" . "),
                r.keywords_en.join(" . "),
                r.tags.join(" . "),
                r.summary.clone(),
            ];
            let mut per = Vec::with_capacity(nf);
            let mut bigrams = HashSet::new();
            for (fid, text) in texts.iter().enumerate() {
                let toks = tokens(text);
                let mut tf: HashMap<String, f64> = HashMap::new();
                for t in &toks {
                    *tf.entry(t.stem.clone()).or_default() += if t.part { PART_WEIGHT } else { 1.0 };
                }
                let seq: Vec<&Tok> = toks.iter().filter(|t| !t.part).collect();
                lens[fid] += seq.len() as f64;
                if fid <= 3 {
                    for w in seq.windows(2) {
                        bigrams.insert((w[0].stem.clone(), w[1].stem.clone()));
                    }
                }
                per.push((tf, seq.len() as f64));
            }
            let title_terms: HashSet<String> = per[0].0.keys().chain(per[1].0.keys()).cloned().collect();
            raw.push(per);
            meta.push((r, title, bigrams, title_terms));
        }
        let n = rules.len().max(1) as f64;
        let avg: Vec<f64> = lens.iter().map(|l| (l / n).max(1.0)).collect();
        let mut docs = Vec::with_capacity(rules.len());
        let mut df: HashMap<String, usize> = HashMap::new();
        for (per, (r, title, bigrams, title_terms)) in raw.into_iter().zip(meta) {
            let mut terms: HashMap<String, f64> = HashMap::new();
            for (fid, (tf, len)) in per.iter().enumerate() {
                let norm = 1.0 - B + B * (len / avg[fid]);
                for (t, c) in tf {
                    *terms.entry(t.clone()).or_default() += weights[fid] * c / norm;
                }
            }
            for t in terms.keys() {
                *df.entry(t.clone()).or_default() += 1;
            }
            docs.push(Doc {
                key: r.key.clone(),
                title_fr: title,
                name: r.name.clone(),
                deprecated: r.status.eq_ignore_ascii_case("DEPRECATED"),
                title_terms,
                terms,
                bigrams,
            });
        }
        Index { docs, df, default_active: kb.profile("default").into_iter().collect() }
    }

    fn idf(&self, stem: &str) -> f64 {
        let n = self.docs.len() as f64;
        let df = self.df.get(stem).copied().unwrap_or(0) as f64;
        (1.0 + (n - df + 0.5) / (df + 0.5)).ln().min(UNKNOWN_IDF_CAP)
    }

    fn syn_hits(&self, toks: &[Tok]) -> Vec<SynHit> {
        // whole words only, remembering their position in `toks`
        let whole: Vec<usize> = (0..toks.len()).filter(|&i| !toks[i].part).collect();
        let mut hits = Vec::new();
        for group in syn_table() {
            for (mi, m) in group.iter().enumerate() {
                if m.len() > whole.len() {
                    continue;
                }
                for s in 0..=(whole.len() - m.len()) {
                    if whole[s..s + m.len()].iter().zip(m).all(|(&i, st)| toks[i].stem == *st) {
                        let cover: Vec<usize> = whole[s..s + m.len()].to_vec();
                        let via = cover.iter().map(|&i| toks[i].surface.clone()).collect::<Vec<_>>().join(" ");
                        let alts = group.iter().enumerate().filter(|(oi, _)| *oi != mi).map(|(_, a)| a.clone()).collect();
                        hits.push(SynHit { cover, alts, via });
                    }
                }
            }
        }
        hits
    }

    pub fn query(&self, text: &str, k: usize) -> Vec<Hit> {
        self.query_in(text, k, None)
    }

    /// Like `query`; ties (within `TIE_EPS`) are ordered by title share, then by membership in
    /// `active` (default profile when `None`), then by key family (cpp:S, cpp:M23_, others), then key.
    pub fn query_in(&self, text: &str, k: usize, active: Option<&BTreeSet<String>>) -> Vec<Hit> {
        self.query_parts(&[(text, 1.0)], k, active)
    }

    /// One query per table row, every cell taken into account. Concatenating the cells would sink
    /// the score (it is the share of the query a rule explains), so:
    /// - cells that are identifiers, dates or numbers are ignored (unless the row has nothing else);
    /// - a column counts as much as its values vary: a category, severity or owner repeated on many
    ///   rows says little about any of them;
    /// - a rule keeps the better of the whole-row score and its score on a single column, so a long
    ///   rationale does not hide a title that matches.
    pub fn query_rows(&self, rows: &[Vec<String>], k: usize) -> Vec<Vec<Hit>> {
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        let variety: Vec<f64> = (0..width).map(|c| column_variety(rows, c)).collect();
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let chunk = rows.len().div_ceil(threads).max(1);
        std::thread::scope(|s| {
            let jobs: Vec<_> = rows
                .chunks(chunk)
                .map(|c| s.spawn(|| c.iter().map(|r| self.query_row(r, &variety, k)).collect::<Vec<_>>()))
                .collect();
            jobs.into_iter().flat_map(|j| j.join().expect("search thread")).collect()
        })
    }

    fn query_row(&self, row: &[String], variety: &[f64], k: usize) -> Vec<Hit> {
        let filled = || row.iter().zip(variety).filter(|(t, _)| !t.trim().is_empty()).map(|(t, v)| (t.as_str(), *v));
        let mut parts: Vec<(&str, f64)> = filled().filter(|(t, _)| !is_code(t)).collect();
        if parts.is_empty() {
            parts = filled().collect();
        }
        if parts.len() < 2 {
            return self.query_parts(&parts, k, None);
        }
        let depth = k.max(ROW_DEPTH);
        // (sort key, place in its list, hit): near ties must keep the order `query_parts` gave them,
        // so a hit sorts by the best score found from its place on, then by that place
        let ranked = |hits: Vec<Hit>| {
            let mut top = 0.0f64;
            let mut v: Vec<(f64, usize, Hit)> = Vec::with_capacity(hits.len());
            for (at, h) in hits.into_iter().enumerate().rev() {
                top = top.max(h.score);
                v.push((top, at, h));
            }
            v
        };
        let (current, deprecated): (Vec<Hit>, Vec<Hit>) = self.query_parts(&parts, depth, None).into_iter().partition(|h| !h.deprecated);
        let mut out = ranked(current);
        out.extend(ranked(deprecated));
        for (t, variety) in &parts {
            let mass: f64 = tokens(t).iter().filter(|t| !t.part).map(|t| self.idf(&t.stem)).sum();
            // a one-word column matches too easily to be trusted alone
            let trust = variety * (mass / FULL_TRUST_MASS).min(1.0);
            if trust < MIN_TRUST {
                continue;
            }
            let mut hits = self.query_parts(&[(t, 1.0)], depth, None);
            for h in &mut hits {
                h.score *= trust;
                if trust < 0.9 {
                    h.confidence = confidence(h.score, h.deprecated, h.confidence == "forte").to_string();
                }
            }
            let (current, deprecated): (Vec<Hit>, Vec<Hit>) = hits.into_iter().partition(|h| !h.deprecated);
            for new in ranked(current).into_iter().chain(ranked(deprecated)) {
                match out.iter_mut().find(|o| o.2.key == new.2.key) {
                    Some(o) if (new.0, std::cmp::Reverse(new.1)) > (o.0, std::cmp::Reverse(o.1)) => *o = new,
                    Some(_) => {}
                    None => out.push(new),
                }
            }
        }
        out.sort_by(|a, b| a.2.deprecated.cmp(&b.2.deprecated).then(b.0.total_cmp(&a.0)).then(a.1.cmp(&b.1)).then(a.2.key.cmp(&b.2.key)));
        out.truncate(k);
        out.into_iter().map(|o| o.2).collect()
    }

    /// Query made of several texts; the weight of a text scales what its words count for.
    fn query_parts(&self, texts: &[(&str, f64)], k: usize, active: Option<&BTreeSet<String>>) -> Vec<Hit> {
        let active = active.unwrap_or(&self.default_active);
        let mut toks: Vec<Tok> = Vec::new();
        let mut scale: Vec<f64> = Vec::new();
        for (t, w) in texts {
            toks.extend(tokens(t));
            scale.resize(toks.len(), *w);
        }
        if toks.iter().all(|t| t.part) {
            return Vec::new();
        }
        let syn = self.syn_hits(&toks);
        // query word weights: wholes 1, parts 0.5; unknown words explained by a synonym are
        // capped; parts of an explained compound are dropped (the compound is the unit).
        let mut weight: Vec<f64> = toks.iter().zip(&scale).map(|(t, s)| if t.part { PART_WEIGHT * s } else { *s }).collect();
        let mut idf: Vec<f64> = toks.iter().map(|t| self.idf(&t.stem)).collect();
        let mut parent = vec![usize::MAX; toks.len()];
        let mut last_whole = usize::MAX;
        for (i, t) in toks.iter().enumerate() {
            if t.part {
                parent[i] = last_whole;
            } else {
                last_whole = i;
            }
        }
        let mut explained = vec![false; toks.len()];
        for h in &syn {
            for &i in &h.cover {
                explained[i] = true;
                if !self.df.contains_key(&toks[i].stem) {
                    idf[i] = idf[i].min(EXPLAINED_IDF_CAP);
                }
            }
        }
        for i in 0..toks.len() {
            if parent[i] != usize::MAX && explained[parent[i]] && !self.df.contains_key(&toks[parent[i]].stem) {
                weight[i] = 0.0;
            }
        }
        let wi: Vec<f64> = weight.iter().zip(&idf).map(|(w, i)| w * i).collect();
        let whole_idx: Vec<usize> = (0..toks.len()).filter(|&i| !toks[i].part).collect();
        let qbig: Vec<(String, String, f64)> = whole_idx
            .windows(2)
            .map(|w| {
                let wt = BIGRAM_WEIGHT * 0.5 * (idf[w[0]] + idf[w[1]]) * scale[w[0]].min(scale[w[1]]);
                (toks[w[0]].stem.clone(), toks[w[1]].stem.clone(), wt)
            })
            .collect();
        let total: f64 = wi.iter().sum::<f64>() + qbig.iter().map(|b| b.2).sum::<f64>();
        if total <= 0.0 {
            return Vec::new();
        }
        let sat_ref = bm25_sat(REF_WTF);
        struct Scored {
            doc: usize,
            score: f64,
            matched: Vec<String>,
            key_ok: bool,
            title_share: f64,
        }
        // the most specific words of the query: a rule that misses all of them cannot be "forte"
        let max_wi = whole_idx.iter().map(|&i| wi[i]).fold(0.0, f64::max);
        let key_idx: Vec<usize> = whole_idx.iter().copied().filter(|&i| wi[i] >= KEY_RATIO * max_wi && wi[i] > 0.0).collect();
        let mut scored: Vec<Scored> = Vec::new();
        for (d, doc) in self.docs.iter().enumerate() {
            let mut num = 0.0;
            let mut s: Vec<(f64, Option<&str>)> = toks.iter().map(|t| (strength(doc, &t.stem, sat_ref), None)).collect();
            for h in &syn {
                let best = h
                    .alts
                    .iter()
                    .map(|a| a.iter().map(|st| strength(doc, st, sat_ref)).sum::<f64>() / a.len() as f64)
                    .fold(0.0, f64::max)
                    * SYN_DISCOUNT;
                if best > 0.0 {
                    for &i in &h.cover {
                        if best > s[i].0 {
                            s[i] = (best, Some(h.via.as_str()));
                        }
                    }
                }
            }
            let mut matched: Vec<String> = Vec::new();
            let mut title_num = 0.0;
            for (i, (st, via)) in s.iter().enumerate() {
                if *st <= 0.0 || weight[i] == 0.0 {
                    continue;
                }
                num += wi[i] * st;
                let in_title = doc.title_terms.contains(&toks[i].stem)
                    || syn.iter().any(|h| {
                        h.cover.contains(&i) && h.alts.iter().any(|a| !a.is_empty() && a.iter().all(|t| doc.title_terms.contains(t)))
                    });
                if in_title {
                    title_num += wi[i] * st;
                }
                let shown = via.map(str::to_string).unwrap_or_else(|| toks[i].surface.clone());
                // a compound piece is only worth showing if its compound did not match
                if toks[i].part && s[parent[i]].0 > 0.0 {
                    continue;
                }
                if !matched.contains(&shown) {
                    matched.push(shown);
                }
            }
            if num <= 0.0 {
                continue;
            }
            for (a, b, w) in &qbig {
                if doc.bigrams.contains(&(a.clone(), b.clone())) {
                    num += w;
                }
            }
            let key_ok = key_idx.iter().any(|&i| s[i].0 >= KEY_MIN_STRENGTH);
            scored.push(Scored { doc: d, score: (num / total).clamp(0.0, 1.0), matched, key_ok, title_share: (title_num / num * 100.0).round() / 100.0 });
        }
        // non-deprecated first, then by score; within TIE_EPS of the best remaining score, tie-break
        let rank = |key: &str| if key.starts_with("cpp:S") { 0 } else if key.starts_with("cpp:M23_") { 1 } else { 2 };
        scored.sort_by(|a, b| {
            self.docs[a.doc]
                .deprecated
                .cmp(&self.docs[b.doc].deprecated)
                .then(b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal))
                .then(self.docs[a.doc].key.cmp(&self.docs[b.doc].key))
        });
        let mut ordered: Vec<Scored> = Vec::with_capacity(scored.len());
        while !scored.is_empty() {
            let (top, dep) = (scored[0].score, self.docs[scored[0].doc].deprecated);
            let n = scored.iter().take_while(|s| self.docs[s.doc].deprecated == dep && s.score >= top - TIE_EPS).count();
            let mut group: Vec<Scored> = scored.drain(..n).collect();
            let qstems: HashSet<&str> = toks.iter().map(|t| t.stem.as_str()).collect();
            let cov = |s: &Scored| -> f64 {
                let d = &self.docs[s.doc];
                let all: f64 = d.title_terms.iter().map(|t| self.idf(t)).sum();
                let hit: f64 = d.title_terms.iter().filter(|t| qstems.contains(t.as_str())).map(|t| self.idf(t)).sum();
                if all > 0.0 { (hit / all * 20.0).round() / 20.0 } else { 0.0 }
            };
            group.sort_by(|a, b| {
                let (da, db) = (&self.docs[a.doc], &self.docs[b.doc]);
                b.title_share
                    .partial_cmp(&a.title_share)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    // same title share: the rule whose title is mostly the query is the plainer one
                    .then(cov(a).partial_cmp(&cov(b)).map_or(std::cmp::Ordering::Equal, |o| o.reverse()))
                    .then(active.contains(&db.key).cmp(&active.contains(&da.key)))
                    .then(rank(&da.key).cmp(&rank(&db.key)))
                    .then(natural_key(&da.key).cmp(&natural_key(&db.key)))
                    .then(da.key.cmp(&db.key))
            });
            ordered.extend(group);
        }
        let mut scored = ordered;
        scored.truncate(k);
        scored
            .into_iter()
            .map(|s| {
                let doc = &self.docs[s.doc];
                Hit {
                    key: doc.key.clone(),
                    score: s.score,
                    confidence: confidence(s.score, doc.deprecated, s.key_ok).to_string(),
                    matched_terms: s.matched,
                    deprecated: doc.deprecated,
                    title_fr: doc.title_fr.clone(),
                    name: doc.name.clone(),
                }
            })
            .collect()
    }
}

/// Sort key that orders digit runs numerically ("cpp:S907" before "cpp:S1036").
fn natural_key(key: &str) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    let (mut text, mut num, mut in_num) = (String::new(), 0u64, false);
    for c in key.chars() {
        if let Some(d) = c.to_digit(10) {
            if !in_num {
                out.push((std::mem::take(&mut text), 0));
                in_num = true;
                num = 0;
            }
            num = num.saturating_mul(10).saturating_add(d as u64);
        } else {
            if in_num {
                out.last_mut().unwrap().1 = num;
                in_num = false;
            }
            text.push(c);
        }
    }
    if in_num {
        out.last_mut().unwrap().1 = num;
    }
    out.push((text, 0));
    out
}

/// Confidence bands on the normalised score. Deprecated rules never exceed "moyenne".
pub const FORTE_MIN: f64 = 0.55;
pub const MOYENNE_MIN: f64 = 0.33;

fn confidence(score: f64, deprecated: bool, key_ok: bool) -> &'static str {
    let c = if score >= FORTE_MIN && key_ok {
        "forte"
    } else if score >= MOYENNE_MIN {
        "moyenne"
    } else {
        "faible"
    };
    if deprecated && c == "forte" {
        "moyenne"
    } else {
        c
    }
}

// ------------------------------------------------------------------ split_rules

/// Split pasted text into one string per rule: strips bullets, numbering and checkboxes,
/// drops blank lines and list headings, joins indented continuation lines.
pub fn split_rules(pasted: &str) -> Vec<String> {
    use std::sync::OnceLock;
    static MARK: OnceLock<Regex> = OnceLock::new();
    let mark = MARK.get_or_init(|| {
        Regex::new(r"^\s*(?:(?:[-*+•▪◦–—]|\(?\d{1,3}[.)]|\(?[A-Za-z][.)]|\[[ xX]?\]|#{1,6})\s+)+").unwrap()
    });
    let marker_only = |l: &str| mark.is_match(l);
    let lines: Vec<&str> = pasted.lines().collect();
    let mut rules: Vec<String> = Vec::new();
    let mut prev_indent = 0usize;
    for (i, raw) in lines.iter().enumerate() {
        let line = raw.trim_end();
        if line.trim().is_empty() {
            continue;
        }
        let has_marker = marker_only(line);
        let body = mark.replace(line, "").trim().to_string();
        let body = body.trim_matches(|c| c == '"' || c == '«' || c == '»').trim().to_string();
        if body.is_empty() {
            continue;
        }
        // heading of a list: "Règles :" followed by a marked line
        let next_marked = lines.iter().skip(i + 1).find(|l| !l.trim().is_empty()).is_some_and(|l| marker_only(l));
        if !has_marker && body.ends_with(':') && next_marked {
            continue;
        }
        let indent = raw.len() - raw.trim_start().len();
        if !has_marker && indent > prev_indent && !rules.is_empty() {
            let last = rules.last_mut().unwrap();
            last.push(' ');
            last.push_str(&body);
        } else {
            rules.push(body);
            prev_indent = indent;
        }
    }
    rules
}
