//! Fidelity scorer v1 (bench-v0-plan §3.2): the single shared scoring
//! code path for Nyx and competitor output.
//!
//! `composite = 0.50·token_edit + 0.20·heading_f1 + 0.20·link_f1 +
//! 0.10·table_cell_f1`, with weights renormalised over present
//! components (table component is *n/a* when neither side has a
//! table). Boilerplate leakage is reported separately, never folded
//! into the composite.
//!
//! Normalisation: CRLF/CR → LF, per-line trailing whitespace trimmed,
//! runs of ≥3 blank lines collapsed to one, document trimmed, and an
//! optional origin prefix replaced with `{ORIGIN}` (e2e modes with
//! ephemeral ports). Unicode NFC is deferred (no `unicode-normalization`
//! dependency in v0; fixture corpora are ASCII by construction) —
//! recorded as a scorer limitation, not silently assumed.

use std::collections::HashMap;

use serde::Serialize;

/// Scorer definition version stamped into every results file.
pub const SCORER_VERSION: &str = "fidelity-scorer-v1";

/// Per-page score components.
///
/// Metric-definition note (QA P1, 14 Dec 2026): heading/link/table F1
/// components are `None` (excluded, weights renormalised) when *both*
/// sides have none — a wholly empty extraction against a heading-less
/// golden therefore scores via token-edit alone (0.0), never an
/// inflated both-empty 1.0. Leakage is occurrence-counted (each
/// marker occurrence contributes its token count), so repeating
/// leaked boilerplate monotonically increases it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PageScore {
    /// Weighted composite in [0, 1].
    pub composite: f64,
    /// Word-level token edit similarity.
    pub token_edit: f64,
    /// Heading (level, text) multiset F1; `None` when neither side has headings.
    pub heading_f1: Option<f64>,
    /// (link text, href) pair F1; `None` when neither side has links.
    pub link_f1: Option<f64>,
    /// Pipe-table cell multiset F1; `None` when neither side has a table.
    pub table_f1: Option<f64>,
    /// Fraction of produced tokens covered by boilerplate marker
    /// occurrences.
    pub boilerplate_leakage: f64,
}

fn normalize(text: &str, origin_prefix: Option<&str>) -> String {
    let unified = text.replace("\r\n", "\n").replace('\r', "\n");
    let unified = match origin_prefix {
        Some(prefix) if !prefix.is_empty() => unified.replace(prefix, "{ORIGIN}"),
        _ => unified,
    };
    let mut out: Vec<String> = Vec::new();
    let mut blank_run = 0usize;
    for line in unified.lines() {
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            blank_run += 1;
            if blank_run <= 1 {
                out.push(String::new());
            }
            continue;
        }
        blank_run = 0;
        out.push(trimmed.to_string());
    }
    while out.first().is_some_and(|l| l.is_empty()) {
        out.remove(0);
    }
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    out.join("\n")
}

fn tokens(text: &str) -> Vec<&str> {
    text.split_whitespace().collect()
}

/// Word-level Levenshtein distance (two-row DP).
fn levenshtein(a: &[&str], b: &[&str]) -> usize {
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur: Vec<usize> = vec![0; b.len() + 1];
    for (i, ta) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, tb) in b.iter().enumerate() {
            let cost = if ta == tb { 0 } else { 1 };
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

fn headings(markdown: &str) -> Vec<(u32, String)> {
    let mut out = Vec::new();
    for line in markdown.lines() {
        let line = line.trim_start();
        let level = line.chars().take_while(|c| *c == '#').count() as u32;
        if (1..=6).contains(&level) && line[level as usize..].starts_with(' ') {
            let text = line[level as usize..]
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            out.push((level, text));
        }
    }
    out
}

fn links(markdown: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let bytes = markdown.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'[' {
            if let Some(close) = markdown[i..].find("](") {
                let text = &markdown[i + 1..i + close];
                let rest = &markdown[i + close + 2..];
                if let Some(end) = rest.find(')') {
                    let href = rest[..end].trim().to_string();
                    out.push((text.trim().to_string(), href));
                    i += close + 2 + end + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

fn table_cells(markdown: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in markdown.lines() {
        let line = line.trim();
        if !line.starts_with('|') || !line.ends_with('|') {
            continue;
        }
        let cells: Vec<String> = line
            .split('|')
            .filter(|c| !c.is_empty())
            .map(|c| c.trim().to_string())
            .collect();
        if !cells.is_empty()
            && cells
                .iter()
                .all(|c| !c.is_empty() && c.chars().all(|ch| ch == '-' || ch == ':'))
        {
            continue; // separator row
        }
        out.extend(cells);
    }
    out
}

/// Multiset F1, or `None` when both sides are empty (component
/// excluded from renormalisation — both-empty is not evidence).
fn multiset_f1<T: Eq + std::hash::Hash + Clone>(golden: &[T], produced: &[T]) -> Option<f64> {
    if golden.is_empty() && produced.is_empty() {
        return None;
    }
    let mut counts: HashMap<&T, usize> = HashMap::new();
    for g in golden {
        *counts.entry(g).or_insert(0) += 1;
    }
    let mut matched = 0usize;
    for p in produced {
        let available = counts.get_mut(p);
        if let Some(n) = available {
            if *n > 0 {
                *n -= 1;
                matched += 1;
            }
        }
    }
    if matched == 0 {
        return Some(0.0);
    }
    let precision = matched as f64 / produced.len() as f64;
    let recall = matched as f64 / golden.len() as f64;
    Some(2.0 * precision * recall / (precision + recall))
}

/// Score produced markdown against a golden (both normalised first).
pub fn score_page(
    golden: &str,
    produced: &str,
    boilerplate_markers: &[String],
    origin_prefix: Option<&str>,
) -> PageScore {
    let golden_n = normalize(golden, origin_prefix);
    let produced_n = normalize(produced, origin_prefix);
    let g_tokens = tokens(&golden_n);
    let p_tokens = tokens(&produced_n);
    let token_edit = if g_tokens.is_empty() && p_tokens.is_empty() {
        1.0
    } else {
        let max_len = g_tokens.len().max(p_tokens.len()) as f64;
        let dist = levenshtein(&g_tokens, &p_tokens) as f64;
        1.0 - dist / max_len
    };
    let heading_f1 = multiset_f1(&headings(&golden_n), &headings(&produced_n));
    let link_f1 = multiset_f1(&links(&golden_n), &links(&produced_n));
    let g_cells = table_cells(&golden_n);
    let p_cells = table_cells(&produced_n);
    let table_f1 = multiset_f1(&g_cells, &p_cells);
    // Renormalise over present components only.
    let mut weighted = 0.50 * token_edit;
    let mut weight_sum = 0.50;
    for (weight, component) in [(0.20, heading_f1), (0.20, link_f1), (0.10, table_f1)] {
        if let Some(v) = component {
            weighted += weight * v;
            weight_sum += weight;
        }
    }
    let composite = weighted / weight_sum;
    // Occurrence-counted leakage: every marker occurrence contributes
    // its token count, so repeating leaked boilerplate monotonically
    // increases leakage (QA P1 fix; presence-counting dropped ×3
    // repeats from 0.071 to 0.024).
    let leaked: usize = boilerplate_markers
        .iter()
        .map(|m| produced_n.match_indices(m.as_str()).count() * m.split_whitespace().count())
        .sum();
    let boilerplate_leakage = if p_tokens.is_empty() {
        0.0
    } else {
        (leaked as f64 / p_tokens.len() as f64).min(1.0)
    };
    PageScore {
        composite,
        token_edit,
        heading_f1,
        link_f1,
        table_f1,
        boilerplate_leakage,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOLDEN: &str = "# Title\n\nIntro **bold** text.\n\n## Section\n\n- [Link](https://x.test/a)\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n";

    #[test]
    fn identical_scores_one() {
        let s = score_page(GOLDEN, GOLDEN, &["Copyright boilerplate".to_string()], None);
        assert!(
            (s.composite - 1.0).abs() < 1e-9,
            "composite={}",
            s.composite
        );
        assert!(s.table_f1.is_some_and(|t| (t - 1.0).abs() < 1e-9));
        assert_eq!(s.boilerplate_leakage, 0.0);
    }

    #[test]
    fn inserted_boilerplate_leaks_and_scores_down() {
        let produced = format!("{GOLDEN}\nCopyright boilerplate line here.\n");
        let s = score_page(
            GOLDEN,
            &produced,
            &["Copyright boilerplate".to_string()],
            None,
        );
        assert!(
            s.boilerplate_leakage > 0.0,
            "leakage={}",
            s.boilerplate_leakage
        );
        assert!(s.composite < 1.0, "composite={}", s.composite);
        assert!(s.composite > 0.5, "composite={}", s.composite);
    }

    #[test]
    fn leakage_is_monotonic_under_repetition() {
        // QA P1: presence-counting dropped leakage 0.071 -> 0.024 when
        // the leaked paragraph repeated x3. Occurrence-counting must
        // strictly increase.
        let markers = ["Copyright boilerplate".to_string()];
        let once = format!("{GOLDEN}\nCopyright boilerplate line here.\n");
        let thrice = format!(
            "{GOLDEN}\nCopyright boilerplate line here.\nCopyright boilerplate line here.\nCopyright boilerplate line here.\n"
        );
        let s1 = score_page(GOLDEN, &once, &markers, None);
        let s3 = score_page(GOLDEN, &thrice, &markers, None);
        assert!(
            s3.boilerplate_leakage > s1.boilerplate_leakage,
            "leakage must be monotonic: x1={} x3={}",
            s1.boilerplate_leakage,
            s3.boilerplate_leakage
        );
    }

    #[test]
    fn empty_produced_scores_zero_not_midrange() {
        // QA P1: both-empty heading/link components used to score 1.0
        // and inflate a wholly empty extraction to 0.444.
        let s = score_page(
            "Just a paragraph with no headings or links.\n",
            "",
            &[],
            None,
        );
        assert!(s.heading_f1.is_none(), "heading={:?}", s.heading_f1);
        assert!(s.link_f1.is_none(), "link={:?}", s.link_f1);
        assert_eq!(s.composite, 0.0, "composite={}", s.composite);
    }

    #[test]
    fn heading_level_flip_hurts_heading_f1() {
        let produced = GOLDEN.replace("## Section", "### Section");
        let s = score_page(GOLDEN, &produced, &[], None);
        assert!(
            s.heading_f1.is_some_and(|f| f < 1.0),
            "heading_f1={:?}",
            s.heading_f1
        );
        assert!(
            s.heading_f1.is_some_and(|f| (f - 0.5).abs() < 1e-9),
            "heading_f1={:?}",
            s.heading_f1
        );
    }

    #[test]
    fn dropped_table_zeroes_table_component() {
        let produced =
            "# Title\n\nIntro **bold** text.\n\n## Section\n\n- [Link](https://x.test/a)\n";
        let s = score_page(GOLDEN, produced, &[], None);
        assert!(
            s.table_f1.is_some_and(|t| t == 0.0),
            "table={:?}",
            s.table_f1
        );
        assert!(s.composite < 0.95, "composite={}", s.composite);
    }

    #[test]
    fn link_target_corruption_hurts_link_f1() {
        let produced = GOLDEN.replace("https://x.test/a", "https://x.test/other");
        let s = score_page(GOLDEN, &produced, &[], None);
        assert_eq!(s.link_f1, Some(0.0), "link_f1={:?}", s.link_f1);
    }

    #[test]
    fn origin_stripping_normalises_ephemeral_ports() {
        let golden = "[home]({ORIGIN}/index.html)\n";
        let produced = "[home](http://127.0.0.1:54321/index.html)\n";
        let s = score_page(golden, produced, &[], Some("http://127.0.0.1:54321"));
        assert!(
            (s.composite - 1.0).abs() < 1e-9,
            "composite={}",
            s.composite
        );
    }

    #[test]
    fn no_table_either_side_renormalises() {
        let s = score_page("# A\n\ntext\n", "# A\n\ntext\n", &[], None);
        assert!(s.table_f1.is_none());
        assert!((s.composite - 1.0).abs() < 1e-9);
    }
}
