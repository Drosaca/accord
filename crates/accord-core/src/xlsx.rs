//! Excel export of the linter builder table.
use crate::*;
use rust_xlsxwriter::{Color, Format, FormatAlign, FormatBorder, Workbook, Worksheet};
use std::collections::BTreeMap;

const FONT: &str = "Calibri";
const MONO: &str = "Consolas";
const INK: Color = Color::RGB(0x1D1D1F);
const MUTED: Color = Color::RGB(0x6E6E73);
const RULE: Color = Color::RGB(0xE5E5EA);
const BAND: Color = Color::RGB(0xF7F7F9);
const HEAD_BG: Color = Color::RGB(0x2C2C2E);

/// Status tone: (background, text).
fn status_tone(status: &str) -> (Color, Color) {
    let s = status.to_lowercase();
    if s.contains("no equivalent") || s.contains("reject") || s.contains("sans") || s.contains("rejet") {
        (Color::RGB(0xFDE7E6), Color::RGB(0xB3261E))
    } else if s.contains("valid") && !s.contains("to validate") && !s.contains("à valider") && !s.contains("a valider") {
        (Color::RGB(0xE3F4E7), Color::RGB(0x1D7A36))
    } else {
        (Color::RGB(0xFFF1D9), Color::RGB(0x995700))
    }
}

fn confidence_colour(c: &str) -> Color {
    match c {
        "high" | "forte" => Color::RGB(0x1D7A36),
        "low" | "faible" => Color::RGB(0xB3261E),
        "medium" | "moyenne" => Color::RGB(0x995700),
        _ => MUTED,
    }
}

fn type_label(t: &str) -> &str {
    match t {
        "BUG" => "Bug",
        "VULNERABILITY" => "Vulnerability",
        "CODE_SMELL" => "Code smell",
        "SECURITY_HOTSPOT" => "Hotspot",
        o => o,
    }
}

fn severity_label(s: &str) -> &str {
    match s {
        "BLOCKER" => "Blocker",
        "CRITICAL" => "Critical",
        "MAJOR" => "Major",
        "MINOR" => "Minor",
        "INFO" => "Info",
        o => o,
    }
}

/// Best clang-tidy equivalent for a Sonar key: confirmed exact, then confirmed partial, then others.
fn tidy_equivalent(kb: &Kb, key: &str) -> Option<String> {
    let rows = kb.kb.get("mapping")?.as_array()?;
    let mut best: Option<(u8, String)> = None;
    for r in rows {
        if r.get("sonar").and_then(|v| v.as_str()) != Some(key) {
            continue;
        }
        let Some(tidy) = r.get("tidy").and_then(|v| v.as_str()) else { continue };
        let rel = r.get("relation").and_then(|v| v.as_str()).unwrap_or("");
        let conf = r.get("status").and_then(|v| v.as_str()) == Some("confirmed");
        let rank = match (conf, rel) {
            (true, "exact") => 0,
            (true, "partial") => 1,
            (false, "exact") => 2,
            (false, "partial") => 3,
            _ => 4,
        };
        if best.as_ref().map_or(true, |(b, _)| rank < *b) {
            best = Some((rank, tidy.to_string()));
        }
    }
    best.map(|(_, t)| t)
}

/// Excel refuses cells over 32767 characters: cut instead of losing the cell.
fn cut(v: &str) -> String {
    if v.chars().count() > 32000 {
        v.chars().take(32000).collect()
    } else {
        v.to_string()
    }
}

/// Start of a rule text, on one line.
fn short(v: &str) -> String {
    let line = v.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() > 60 {
        format!("{}…", line.chars().take(59).collect::<String>())
    } else {
        line
    }
}

fn write_row(ws: &mut Worksheet, r: u32, cells: &[(String, Format)]) {
    for (c, (v, f)) in cells.iter().enumerate() {
        let _ = ws.write_string_with_format(r, c as u16, cut(v), f);
    }
}

fn cell() -> Format {
    Format::new()
        .set_font_name(FONT)
        .set_font_size(10.5)
        .set_font_color(INK)
        .set_text_wrap()
        .set_align(FormatAlign::Top)
        .set_border_bottom(FormatBorder::Thin)
        .set_border_bottom_color(RULE)
}

fn head() -> Format {
    Format::new()
        .set_font_name(FONT)
        .set_font_size(10.5)
        .set_bold()
        .set_font_color(Color::White)
        .set_background_color(HEAD_BG)
        .set_align(FormatAlign::VerticalCenter)
        .set_text_wrap()
}

fn title() -> Format {
    Format::new().set_font_name(FONT).set_font_size(16).set_bold().set_font_color(INK).set_align(FormatAlign::VerticalCenter)
}

fn subtitle() -> Format {
    Format::new().set_font_name(FONT).set_font_size(10.5).set_font_color(MUTED).set_align(FormatAlign::VerticalCenter)
}

/// Rows of the table start below a title block.
const HEAD_ROW: u32 = 3;

/// Excel width of an imported column, from its longest line (header included).
fn fit_width(header: &str, cells: &[Vec<String>], c: usize) -> f64 {
    let longest = cells.iter().filter_map(|r| r.get(c)).flat_map(|t| t.lines()).map(|l| l.chars().count()).max().unwrap_or(0);
    ((longest.max(header.chars().count()) + 2) as f64).clamp(9.0, 44.0)
}

/// With `table`, its columns come first and replace "No." and "My rule"; the Sonar columns follow.
pub fn linter_table(rows: &[LinterRow], table: Option<&LinterTable>, profile: Option<&SonarProfile>, kb: &Kb) -> Vec<u8> {
    let mut wb = Workbook::new();

    // (header, width)
    let mut cols: Vec<(&str, f64)> = match table {
        Some(t) => t.columns.iter().enumerate().map(|(c, h)| (h.as_str(), fit_width(h, &t.cells, c))).collect(),
        None => vec![("No.", 5.0), ("My rule", 42.0)],
    };
    cols.extend([
        ("Sonar rule", 15.0),
        ("Title", 44.0),
        ("Type", 13.0),
        ("Severity", 11.0),
        ("Status", 16.0),
        ("Confidence", 11.0),
    ]);
    if profile.is_some() {
        cols.push(("Active in profile", 12.0));
    }
    cols.push(("clang-tidy equivalent", 32.0));
    cols.push(("Notes", 36.0));
    let last_col = (cols.len() - 1) as u16;

    let clashes = crate::derive::sonar_conflicts(kb);
    // "conflicts with cpp:S1708 (text of my other rule)", for each rule of the list on the other side
    let conflict_notes = |key: &str| -> Vec<String> {
        let mut out = Vec::new();
        for other in clashes.iter().filter_map(|c| if c.a == key { Some(&c.b) } else if c.b == key { Some(&c.a) } else { None }) {
            let mine: Vec<String> = rows.iter().filter(|r| r.sonar.as_ref() == Some(other)).map(|r| short(&r.mine)).collect();
            if !mine.is_empty() {
                out.push(format!("conflicts with {other} ({})", mine.join(", ")));
            }
        }
        out
    };

    let mut counts: BTreeMap<String, u32> = BTreeMap::new();
    for r in rows {
        *counts.entry(r.status.clone()).or_insert(0) += 1;
    }
    let summary = if rows.is_empty() {
        "No rules".to_string()
    } else {
        let parts: Vec<String> = counts.iter().map(|(s, n)| format!("{n} {s}")).collect();
        format!("{} rule(s): {}", rows.len(), parts.join(", "))
    };

    {
        let ws = wb.add_worksheet();
        let _ = ws.set_name("My linter");
        let _ = ws.set_screen_gridlines(false);
        let _ = ws.set_landscape();
        let _ = ws.set_paper_size(9); // A4
        let _ = ws.set_print_fit_to_pages(1, 0);
        let _ = ws.set_repeat_rows(HEAD_ROW, HEAD_ROW);

        let _ = ws.merge_range(0, 0, 0, last_col, "My linter: Sonar matches", &title());
        let _ = ws.set_row_height(0, 28);
        let mut sub = summary.clone();
        if let Some(p) = profile {
            if !p.name.is_empty() {
                sub = format!("Sonar profile: {}  ·  {sub}", p.name);
            }
        }
        let _ = ws.merge_range(1, 0, 1, last_col, &sub, &subtitle());
        let _ = ws.set_row_height(1, 18);

        for (c, (h, w)) in cols.iter().enumerate() {
            let _ = ws.write_string_with_format(HEAD_ROW, c as u16, *h, &head());
            let _ = ws.set_column_width(c as u16, *w);
        }
        let _ = ws.set_row_height(HEAD_ROW, 30);
        let _ = ws.set_freeze_panes(HEAD_ROW + 1, 0);

        if rows.is_empty() {
            let f = cell().set_italic().set_font_color(MUTED).set_align(FormatAlign::VerticalCenter);
            let _ = ws.merge_range(
                HEAD_ROW + 1,
                0,
                HEAD_ROW + 1,
                last_col,
                "No rules: paste your rules into “My linter”, then export.",
                &f,
            );
            let _ = ws.set_row_height(HEAD_ROW + 1, 26);
        }

        for (i, r) in rows.iter().enumerate() {
            let band = |f: Format| if i % 2 == 1 { f.set_background_color(BAND) } else { f };
            let plain = || band(cell());
            let mono = || band(cell().set_font_name(MONO).set_font_size(10));
            let muted = || band(cell().set_font_color(MUTED));
            let center = || band(cell().set_align(FormatAlign::Center));

            let ui = r.sonar.as_deref().and_then(|k| kb.sonar_rules_ui.iter().find(|u| u.key == k));
            let mut notes: Vec<String> = Vec::new();
            if !r.note.is_empty() {
                notes.push(r.note.clone());
            }
            let equiv = r.sonar.as_deref().and_then(|k| tidy_equivalent(kb, k));
            if let Some(k) = r.sonar.as_deref() {
                notes.extend(conflict_notes(k));
            }
            if r.sonar.is_none() {
                notes.push("no equivalent".into());
            } else {
                if ui.is_none() {
                    notes.push("Sonar rule not in the knowledge base".into());
                }
                if equiv.is_none() {
                    notes.push("no clang-tidy equivalent".into());
                }
            }
            if let Some(u) = ui {
                if u.status.to_uppercase().contains("DEPRECATED") {
                    notes.push("deprecated".into());
                }
            }
            let active = match (profile, r.sonar.as_deref()) {
                (Some(p), Some(k)) => {
                    let a = p.rules.contains_key(k);
                    if !a {
                        notes.push("not in the profile".into());
                    }
                    Some(if a { "yes" } else { "no" })
                }
                (Some(_), None) => Some("—"),
                _ => None,
            };
            let (sbg, sfg) = status_tone(&r.status);
            let mut cells: Vec<(String, Format)> = match table {
                Some(t) => {
                    let own = t.cells.get(i);
                    (0..t.columns.len()).map(|c| (own.and_then(|o| o.get(c)).cloned().unwrap_or_default(), plain())).collect()
                }
                None => vec![
                    ((i + 1).to_string(), band(cell().set_font_color(MUTED).set_align(FormatAlign::Center))),
                    (r.mine.clone(), plain().set_bold()),
                ],
            };
            cells.extend([
                (r.sonar.clone().unwrap_or_else(|| "—".into()), mono()),
                (ui.map(|u| u.name.clone()).unwrap_or_default(), plain()),
                (ui.map(|u| type_label(&u.kind).to_string()).unwrap_or_default(), plain()),
                (
                    if !r.severity.is_empty() { severity_label(&r.severity) } else { ui.map(|u| severity_label(&u.severity)).unwrap_or_default() }.to_string(),
                    plain(),
                ),
                (
                    r.status.clone(),
                    cell().set_background_color(sbg).set_font_color(sfg).set_bold().set_align(FormatAlign::Center),
                ),
                (
                    if r.confidence.is_empty() && r.sonar.is_some() { "manual".into() } else { r.confidence.clone() },
                    center().set_font_color(confidence_colour(&r.confidence)),
                ),
            ]);
            if let Some(a) = active {
                let f = center().set_font_color(if a == "yes" { Color::RGB(0x1D7A36) } else { MUTED });
                cells.push((a.into(), f));
            }
            cells.push((equiv.unwrap_or_default(), mono()));
            cells.push((notes.join(" ; "), muted()));
            write_row(ws, HEAD_ROW + 1 + i as u32, &cells);
        }
        let last = HEAD_ROW + (rows.len().max(1)) as u32;
        let _ = ws.autofilter(HEAD_ROW, 0, last, last_col);
    }
    {
        let ws = wb.add_worksheet();
        let _ = ws.set_name("Summary");
        let _ = ws.set_screen_gridlines(false);
        let _ = ws.set_column_width(0, 30.0);
        let _ = ws.set_column_width(1, 12.0);
        let _ = ws.set_column_width(2, 12.0);
        let _ = ws.merge_range(0, 0, 0, 2, "Summary", &title());
        let _ = ws.set_row_height(0, 28);
        for (c, h) in ["Status", "Count", "Share"].iter().enumerate() {
            let _ = ws.write_string_with_format(2, c as u16, *h, &head());
        }
        let _ = ws.set_row_height(2, 24);
        let total = rows.len().max(1) as f64;
        let mut r = 3u32;
        for (s, n) in &counts {
            let (bg, fg) = status_tone(s);
            let _ = ws.write_string_with_format(r, 0, s, &cell().set_background_color(bg).set_font_color(fg).set_bold());
            let _ = ws.write_number_with_format(r, 1, *n as f64, &cell().set_align(FormatAlign::Center));
            let _ = ws.write_number_with_format(
                r,
                2,
                *n as f64 / total,
                &cell().set_num_format("0%").set_align(FormatAlign::Center),
            );
            r += 1;
        }
        let bold = || cell().set_bold().set_border_top(FormatBorder::Thin).set_border_top_color(MUTED);
        let _ = ws.write_string_with_format(r, 0, "Total", &bold());
        let _ = ws.write_number_with_format(r, 1, rows.len() as f64, &bold().set_align(FormatAlign::Center));
        let _ = ws.write_string_with_format(r, 2, "", &bold());
    }
    wb.save_to_buffer().unwrap_or_default()
}
