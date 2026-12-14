//! `nyx-extract` — content pipeline (Phase 1 v0 slice).
//!
//! Pipeline (extraction-spec): sanitize → readability → Markdown. Phase 1
//! v0 implements: script/style/boilerplate stripping, main-content region
//! selection (article/main/content heuristics), block+inline Markdown
//! rendering (emphasis, links, lists, tables, code), metadata and link
//! extraction. The deterministic extraction ladder proper (css/xpath →
//! jsonld → …) lands on top of this in Phase 1 proper; the Phase 0
//! [`toy_title`] harness plumbing below is retained for the golden-file
//! contract test.
//!
//! Determinism: [`extract`] is a pure function of (html bytes, options,
//! base URL) — same input, byte-identical Markdown (api-spec §10).

use std::collections::BTreeMap;

use ego_tree::NodeRef;
use scraper::{Html, Node, Selector};

/// Extraction pipeline version. Golden artefacts are reproducible iff
/// (snapshot bytes, options incl. recipe/plugin hashes, pipeline version,
/// deterministic strategy) are identical (api-spec §10).
pub const PIPELINE_VERSION: &str = "0.2.0-v0";

/// Options mirroring the iface scrape surface (api-spec §3.2).
#[derive(Debug, Clone)]
pub struct ExtractOptions {
    /// Restrict output to the main-content region (article/main heuristic).
    pub only_main_content: bool,
    /// Inclusive CSS selectors for main-content detection (first match wins).
    pub include_tags: Vec<String>,
    /// Tags to strip in addition to the defaults.
    pub exclude_tags: Vec<String>,
}

impl Default for ExtractOptions {
    fn default() -> Self {
        ExtractOptions {
            only_main_content: true,
            include_tags: Vec::new(),
            // Empty by default: the hard-coded boilerplate set (nav/footer/
            // aside/header, applied when `only_main_content`) IS the default;
            // `exclude_tags` adds caller-chosen tags on top of it.
            exclude_tags: Vec::new(),
        }
    }
}

/// Page metadata (mirrors the iface shape; the CLI maps it across).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metadata {
    /// Document title.
    pub title: Option<String>,
    /// Meta description.
    pub description: Option<String>,
    /// OpenGraph properties.
    pub og: BTreeMap<String, String>,
    /// Publication timestamp, when discoverable.
    pub published_at: Option<String>,
    /// Language tag from `<html lang>`.
    pub lang: Option<String>,
}

/// Extraction outcome.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractionResult {
    /// Rendered Markdown (ends with a single trailing newline when non-empty).
    pub markdown: String,
    /// Absolute outbound links in document order, de-duplicated.
    pub links: Vec<String>,
    /// Page metadata.
    pub metadata: Metadata,
}

/// Naive `<title>` extractor retained ONLY as Phase 0 golden-harness
/// plumbing (see the crate history): byte-deterministic for identical
/// input bytes, deliberately not extraction behaviour.
pub fn toy_title(html: &str) -> String {
    let Some(start) = html.find("<title>") else {
        return String::new();
    };
    let rest = &html[start + "<title>".len()..];
    let Some(end) = rest.find("</title>") else {
        return String::new();
    };
    rest[..end].trim().to_string()
}

/// Extract Markdown + links + metadata from an HTML document (v0 pipeline).
pub fn extract(html: &str, base_url: Option<&str>, opts: &ExtractOptions) -> ExtractionResult {
    let document = Html::parse_document(html);
    let metadata = extract_metadata(&document);
    let links = extract_links(&document, base_url);
    let markdown = match choose_root(&document, opts) {
        Some(root) => {
            let mut blocks = render_blocks(root, base_url, opts);
            blocks.retain(|b| !b.trim().is_empty());
            let joined = blocks.join("\n\n");
            if joined.is_empty() {
                String::new()
            } else {
                format!("{}\n", joined.trim_end())
            }
        }
        None => String::new(),
    };
    ExtractionResult {
        markdown,
        links,
        metadata,
    }
}

/// Convenience: default options, no base URL absolutisation.
pub fn extract_markdown(html: &str) -> String {
    extract(html, None, &ExtractOptions::default()).markdown
}

// ---------------------------------------------------------------------------
// Structured extraction ladder v0 (extraction-spec §3)
// ---------------------------------------------------------------------------
//
// Schema convention (the spec leaves the selector binding open; this is
// the v0 convention, chosen simplest-spec-consistent and documented
// here): the schema is plain JSON Schema (draft 2020-12) per api-spec
// §3.2. Per-field strategy bindings ride on extension keys inside each
// property subschema:
//
//   "x-css":    "<css selector>"        (css strategy; auto step 1)
//   "x-xpath":  "<xpath expression>"    (xpath strategy)
//   "x-jsonld": "<json-ld key>"         (jsonld projection key;
//                                        default: the field name itself)
//   "x-jsonld-type": "<@type>"          (optional top-level schema key:
//                                        prefer JSON-LD objects of this type)
//
// Semantics: scalar fields take the first match; `type: "array"` fields
// collect every match (items coerced per the `items` subschema).
// Missing stays missing (§3.3 anti-hallucination): absent fields are
// absent from the record (never null-invented, never defaulted), and
// validation lists missing `required` fields. Coercion follows §3.3:
// string→number when numeric, string→boolean for true/false; other
// type mismatches are validation failures, not guesses. Confidences
// (spec §3.2 + api-spec §3.2 example): css 1.0 (explicit selector hit),
// xpath 0.9 (explicit locator, smaller grammar), jsonld 0.98 (typed
// source content). v0 emits at most one candidate record per page.

/// Provenance of one extracted record (mirrors `nyx-iface::Provenance`).
#[derive(Debug, Clone, PartialEq)]
pub struct RecordProvenance {
    /// Strategy that produced the record (`"css"`, `"xpath"`, `"jsonld"`).
    pub strategy: String,
    /// Selector/locator that matched (first matched field's, for
    /// css/xpath; the ld+json script selector for jsonld).
    pub selector: Option<String>,
    /// Confidence in `[0, 1]`.
    pub confidence: f64,
}

/// One candidate record from a ladder strategy.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    /// Extracted field values (absent fields are simply missing).
    pub data: serde_json::Value,
    /// How the record was produced.
    pub provenance: RecordProvenance,
    /// `"ok"`, `"coerced"`, or a `"failed: …"` diagnostic (§3.3).
    pub validation: String,
}

/// Outcome of [`extract_record`]: candidate records (0 or 1 in v0)
/// plus the overall validation summary.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractRecordOutcome {
    /// Candidate records (ladder winner first; empty when none matched).
    pub records: Vec<Record>,
    /// Overall validation (`"ok" | "coerced" | "failed: ..."`).
    pub validation: String,
}

fn schema_fields(schema: &serde_json::Value) -> Vec<(String, serde_json::Value)> {
    match schema.get("properties").and_then(|p| p.as_object()) {
        Some(props) => props.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        None => Vec::new(),
    }
}

fn required_fields(schema: &serde_json::Value) -> std::collections::HashSet<String> {
    schema
        .get("required")
        .and_then(|r| r.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn collapse_ws_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn node_text(node: NodeRef<Node>) -> String {
    collapse_ws_text(&raw_text(node))
}

/// Coerce extracted text to the schema-declared type (§3.3 coercion).
/// Returns (value, coerced, failed).
fn coerce_text(text: &str, prop: &serde_json::Value) -> (serde_json::Value, bool, bool) {
    let trimmed = text.trim();
    match prop.get("type").and_then(|t| t.as_str()) {
        Some("number") => {
            let cleaned: String = trimmed
                .trim_start_matches(['£', '$', '€'])
                .trim()
                .chars()
                .filter(|c| *c != ',')
                .collect();
            match cleaned.parse::<f64>() {
                Ok(n) if n.is_finite() => (serde_json::json!(n), true, false),
                _ => (serde_json::Value::Null, false, true),
            }
        }
        Some("integer") => {
            let cleaned: String = trimmed
                .trim_start_matches(['£', '$', '€'])
                .trim()
                .chars()
                .filter(|c| *c != ',')
                .collect();
            if let Ok(i) = cleaned.parse::<i64>() {
                (serde_json::json!(i), true, false)
            } else if let Ok(f) = cleaned.parse::<f64>() {
                if f.fract() == 0.0 && f.is_finite() {
                    (serde_json::json!(f as i64), true, false)
                } else {
                    (serde_json::Value::Null, false, true)
                }
            } else {
                (serde_json::Value::Null, false, true)
            }
        }
        Some("boolean") => match trimmed.to_lowercase().as_str() {
            "true" => (serde_json::json!(true), true, false),
            "false" => (serde_json::json!(false), true, false),
            _ => (serde_json::Value::Null, false, true),
        },
        _ => (serde_json::Value::String(trimmed.to_string()), false, false),
    }
}

/// Coerce an already-typed JSON value (JSON-LD) to the schema type.
fn coerce_value(
    value: serde_json::Value,
    prop: &serde_json::Value,
) -> (serde_json::Value, bool, bool) {
    let want = prop.get("type").and_then(|t| t.as_str());
    let ok = match (want, &value) {
        (Some("string"), serde_json::Value::String(_))
        | (Some("number"), serde_json::Value::Number(_))
        | (Some("integer"), serde_json::Value::Number(_))
        | (Some("boolean"), serde_json::Value::Bool(_))
        | (Some("array"), serde_json::Value::Array(_))
        | (Some("object"), serde_json::Value::Object(_))
        | (None, _) => return (value, false, false),
        (Some("number"), serde_json::Value::String(s)) => {
            let (v, coerced, failed) = coerce_text(s, prop);
            return (v, coerced, failed);
        }
        (Some("integer"), serde_json::Value::String(s)) => {
            let (v, coerced, failed) = coerce_text(s, prop);
            return (v, coerced, failed);
        }
        (Some("boolean"), serde_json::Value::String(s)) => {
            let (v, coerced, failed) = coerce_text(s, prop);
            return (v, coerced, failed);
        }
        _ => false,
    };
    if ok {
        (value, false, false)
    } else {
        (serde_json::Value::Null, false, true)
    }
}

fn validate_candidate(
    data: &serde_json::Map<String, serde_json::Value>,
    required: &std::collections::HashSet<String>,
    failures: &[String],
    coerced_any: bool,
) -> String {
    let missing: Vec<String> = required
        .iter()
        .filter(|f| !data.contains_key(f.as_str()))
        .cloned()
        .collect();
    let mut problems: Vec<String> = Vec::new();
    if !missing.is_empty() {
        let mut sorted = missing;
        sorted.sort();
        problems.push(format!("missing required fields: {}", sorted.join(", ")));
    }
    problems.extend(failures.iter().cloned());
    if !problems.is_empty() {
        format!("failed: {}", problems.join("; "))
    } else if coerced_any {
        "coerced".to_string()
    } else {
        "ok".to_string()
    }
}

fn record_from_data(
    strategy: &str,
    confidence: f64,
    selector: Option<String>,
    data: serde_json::Map<String, serde_json::Value>,
    required: &std::collections::HashSet<String>,
    failures: Vec<String>,
    coerced_any: bool,
) -> Record {
    let validation = validate_candidate(&data, required, &failures, coerced_any);
    Record {
        data: serde_json::Value::Object(data),
        provenance: RecordProvenance {
            strategy: strategy.to_string(),
            selector,
            confidence,
        },
        validation,
    }
}

fn satisfied_required(record: &Record, required: &std::collections::HashSet<String>) -> usize {
    record
        .data
        .as_object()
        .map(|obj| {
            required
                .iter()
                .filter(|f| obj.contains_key(f.as_str()))
                .count()
        })
        .unwrap_or(0)
}

/// CSS strategy: per-field `x-css` selectors (first match for scalars,
/// all matches for `type: "array"`).
fn extract_css(
    document: &Html,
    fields: &[(String, serde_json::Value)],
    required: &std::collections::HashSet<String>,
) -> Option<Record> {
    let mut data = serde_json::Map::new();
    let mut failures: Vec<String> = Vec::new();
    let mut coerced_any = false;
    let mut first_selector: Option<String> = None;
    let mut any_selector = false;
    for (name, prop) in fields {
        let Some(selector_str) = prop.get("x-css").and_then(|v| v.as_str()) else {
            continue;
        };
        any_selector = true;
        let Ok(selector) = Selector::parse(selector_str) else {
            failures.push(format!("{name}: invalid css selector {selector_str:?}"));
            continue;
        };
        let matches: Vec<String> = document
            .select(&selector)
            .map(|el| collapse_ws_text(&el.text().collect::<String>()))
            .collect();
        if matches.is_empty() {
            continue;
        }
        if first_selector.is_none() {
            first_selector = Some(selector_str.to_string());
        }
        if prop.get("type").and_then(|t| t.as_str()) == Some("array") {
            let item_schema = prop
                .get("items")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({"type": "string"}));
            let mut items = Vec::new();
            for text in &matches {
                let (value, coerced, failed) = coerce_text(text, &item_schema);
                coerced_any |= coerced;
                if failed {
                    failures.push(format!("{name}: cannot coerce {text:?} to array item type"));
                } else {
                    items.push(value);
                }
            }
            data.insert(name.clone(), serde_json::Value::Array(items));
        } else {
            let (value, coerced, failed) = coerce_text(&matches[0], prop);
            coerced_any |= coerced;
            if failed {
                failures.push(format!(
                    "{name}: cannot coerce {:?} to declared type",
                    matches[0]
                ));
            } else {
                data.insert(name.clone(), value);
            }
        }
    }
    if !any_selector || data.is_empty() {
        return None;
    }
    Some(record_from_data(
        "css",
        1.0,
        first_selector,
        data,
        required,
        failures,
        coerced_any,
    ))
}

// --- Minimal XPath subset -------------------------------------------------
//
// Supported grammar (anything else is a validation error, never a panic):
//   expr      := ("/" step)+ | ("//" step) [("/" | "//") step]*
//   step      := (tag | "*") [predicate]
//   predicate := "[" "@" attr "=" quoted-value "]"   (single or double quotes)
// Leading "/" is absolute from the document root element; a leading
// "//" searches descendant-or-self from the root. Mid-expression "/"
// is the child axis, "//" the descendant axis (excluding the context
// node itself, per XPath semantics).

struct XStep {
    descendant: bool,
    tag: String,
    attr_predicate: Option<(String, String)>,
}

fn parse_xpath(expr: &str) -> Result<Vec<XStep>, String> {
    let expr = expr.trim();
    if expr.is_empty() || !expr.starts_with('/') {
        return Err(format!(
            "unsupported xpath (must start with / or //): {expr}"
        ));
    }
    let mut steps = Vec::new();
    let mut rest = expr;
    let mut descendant = false;
    // Tokenise by axis separators at bracket depth 0.
    let mut tokens: Vec<(bool, &str)> = Vec::new();
    loop {
        if let Some(stripped) = rest.strip_prefix("//") {
            descendant = true;
            rest = stripped;
        } else if let Some(stripped) = rest.strip_prefix('/') {
            descendant = false;
            rest = stripped;
        } else if !steps.is_empty() && !tokens.is_empty() || !rest.is_empty() && !tokens.is_empty()
        {
            break;
        }
        if rest.is_empty() {
            return Err(format!("unsupported xpath (trailing separator): {expr}"));
        }
        // Step text runs to the next '/' outside brackets/quotes.
        let mut depth = 0i32;
        let mut in_quote: Option<char> = None;
        let mut end = rest.len();
        for (i, ch) in rest.char_indices() {
            match in_quote {
                Some(q) => {
                    if ch == q {
                        in_quote = None;
                    }
                }
                None => match ch {
                    '\'' | '"' => in_quote = Some(ch),
                    '[' => depth += 1,
                    ']' => depth -= 1,
                    '/' if depth == 0 => {
                        end = i;
                        break;
                    }
                    _ => {}
                },
            }
        }
        tokens.push((descendant, &rest[..end]));
        rest = &rest[end..];
        if rest.is_empty() {
            break;
        }
    }
    if tokens.is_empty() {
        return Err(format!("unsupported xpath: {expr}"));
    }
    for (descendant, token) in tokens {
        let (tag_part, predicate) = match token.split_once('[') {
            Some((tag, rest)) => {
                let inner = rest
                    .strip_suffix(']')
                    .ok_or_else(|| format!("unsupported xpath predicate in {token:?}"))?;
                (tag, Some(inner))
            }
            None => (token, None),
        };
        if tag_part.is_empty()
            || tag_part.contains('(')
            || tag_part.contains('@')
            || !tag_part
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '*'))
        {
            return Err(format!("unsupported xpath step: {token:?}"));
        }
        let attr_predicate = match predicate {
            None => None,
            Some(inner) => {
                let inner = inner.trim();
                let Some(eq) = inner.find('=') else {
                    return Err(format!("unsupported xpath predicate: [{inner}]"));
                };
                let (attr, raw_value) = (&inner[..eq], inner[eq + 1..].trim());
                let Some(attr_name) = attr.strip_prefix('@') else {
                    return Err(format!("unsupported xpath predicate: [{inner}]"));
                };
                let value = raw_value
                    .strip_prefix('\'')
                    .and_then(|v| v.strip_suffix('\''))
                    .or_else(|| {
                        raw_value
                            .strip_prefix('"')
                            .and_then(|v| v.strip_suffix('"'))
                    })
                    .ok_or_else(|| {
                        format!("unsupported xpath predicate (quoted value required): [{inner}]")
                    })?;
                Some((attr_name.to_string(), value.to_string()))
            }
        };
        steps.push(XStep {
            descendant,
            tag: tag_part.to_lowercase(),
            attr_predicate,
        });
    }
    Ok(steps)
}

fn xpath_step_matches(node: NodeRef<Node>, step: &XStep) -> bool {
    let Node::Element(el) = node.value() else {
        return false;
    };
    if step.tag != "*" && !str::eq_ignore_ascii_case(&el.name.local, &step.tag) {
        return false;
    }
    match &step.attr_predicate {
        None => true,
        Some((attr, value)) => el.attrs.iter().any(|(name, val)| {
            str::eq_ignore_ascii_case(&name.local, attr) && val.to_string() == *value
        }),
    }
}

fn eval_xpath<'a>(document: &'a Html, steps: &[XStep]) -> Vec<NodeRef<'a, Node>> {
    let root = document
        .select(&Selector::parse("html").expect("static selector"))
        .next()
        .map(|el| *el);
    let mut current: Vec<NodeRef<Node>> = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        let mut next: Vec<NodeRef<Node>> = Vec::new();
        if index == 0 && !step.descendant {
            // Absolute path: first step matches the root element itself.
            if let Some(root) = root {
                if xpath_step_matches(root, step) {
                    next.push(root);
                }
            }
        } else if step.descendant {
            let contexts: Vec<NodeRef<Node>> = if index == 0 {
                match root {
                    Some(r) => vec![r],
                    None => Vec::new(),
                }
            } else {
                current.clone()
            };
            for ctx in &contexts {
                for desc in ctx.descendants() {
                    // Mid-expression // excludes the context node itself.
                    if index > 0 && desc.id() == ctx.id() {
                        continue;
                    }
                    if xpath_step_matches(desc, step) {
                        next.push(desc);
                    }
                }
            }
        } else {
            for ctx in &current {
                for child in ctx.children() {
                    if xpath_step_matches(child, step) {
                        next.push(child);
                    }
                }
            }
        }
        // Deduplicate preserving order (overlapping descendant contexts).
        let mut seen = std::collections::HashSet::new();
        next.retain(|node| seen.insert(node.id()));
        current = next;
        if current.is_empty() {
            break;
        }
    }
    current
}

/// XPath strategy: per-field `x-xpath` expressions.
fn extract_xpath(
    document: &Html,
    fields: &[(String, serde_json::Value)],
    required: &std::collections::HashSet<String>,
) -> Result<Option<Record>, String> {
    let mut data = serde_json::Map::new();
    let mut failures: Vec<String> = Vec::new();
    let mut coerced_any = false;
    let mut first_selector: Option<String> = None;
    let mut any_selector = false;
    for (name, prop) in fields {
        let Some(expr) = prop.get("x-xpath").and_then(|v| v.as_str()) else {
            continue;
        };
        any_selector = true;
        let steps = parse_xpath(expr)?;
        let matches: Vec<String> = eval_xpath(document, &steps)
            .iter()
            .map(|node| node_text(*node))
            .collect();
        if matches.is_empty() {
            continue;
        }
        if first_selector.is_none() {
            first_selector = Some(expr.to_string());
        }
        if prop.get("type").and_then(|t| t.as_str()) == Some("array") {
            let item_schema = prop
                .get("items")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({"type": "string"}));
            let mut items = Vec::new();
            for text in &matches {
                let (value, coerced, failed) = coerce_text(text, &item_schema);
                coerced_any |= coerced;
                if failed {
                    failures.push(format!("{name}: cannot coerce {text:?} to array item type"));
                } else {
                    items.push(value);
                }
            }
            data.insert(name.clone(), serde_json::Value::Array(items));
        } else {
            let (value, coerced, failed) = coerce_text(&matches[0], prop);
            coerced_any |= coerced;
            if failed {
                failures.push(format!(
                    "{name}: cannot coerce {:?} to declared type",
                    matches[0]
                ));
            } else {
                data.insert(name.clone(), value);
            }
        }
    }
    if !any_selector || data.is_empty() {
        return Ok(None);
    }
    Ok(Some(record_from_data(
        "xpath",
        0.9,
        first_selector,
        data,
        required,
        failures,
        coerced_any,
    )))
}

/// JSON-LD strategy: `application/ld+json` blocks → schema-matched
/// projection by field name (or `x-jsonld` override), with `@value`
/// and price-like value-object unwrapping (§3.2).
fn extract_jsonld(
    document: &Html,
    fields: &[(String, serde_json::Value)],
    required: &std::collections::HashSet<String>,
    schema: &serde_json::Value,
) -> Option<Record> {
    let selector = Selector::parse("script[type=\"application/ld+json\"]").ok()?;
    let mut objects: Vec<serde_json::Value> = Vec::new();
    fn collect_objects(value: &serde_json::Value, out: &mut Vec<serde_json::Value>) {
        match value {
            serde_json::Value::Object(_) => {
                out.push(value.clone());
                if let serde_json::Value::Object(map) = value {
                    for child in map.values() {
                        collect_objects(child, out);
                    }
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    collect_objects(item, out);
                }
            }
            _ => {}
        }
    }
    for el in document.select(&selector) {
        let text: String = el.text().collect();
        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&text) {
            collect_objects(&parsed, &mut objects);
        }
    }
    if objects.is_empty() {
        return None;
    }
    let wanted_type = schema.get("x-jsonld-type").and_then(|v| v.as_str());
    let type_matches = |obj: &serde_json::Value| -> bool {
        let Some(want) = wanted_type else {
            return false;
        };
        match obj.get("@type") {
            Some(serde_json::Value::String(t)) => t == want,
            Some(serde_json::Value::Array(types)) => types.iter().any(|t| t.as_str() == Some(want)),
            _ => false,
        }
    };
    let projected = |obj: &serde_json::Value| -> (
        serde_json::Map<String, serde_json::Value>,
        Vec<String>,
        bool,
    ) {
        let mut data = serde_json::Map::new();
        let mut failures = Vec::new();
        let mut coerced_any = false;
        for (name, prop) in fields {
            let key = prop
                .get("x-jsonld")
                .and_then(|v| v.as_str())
                .unwrap_or(name.as_str());
            let Some(raw) = obj.get(key) else {
                continue;
            };
            let unwrapped = unwrap_jsonld_value(raw);
            let (value, coerced, failed) = coerce_value(unwrapped, prop);
            coerced_any |= coerced;
            if failed {
                failures.push(format!(
                    "{name}: cannot coerce JSON-LD value to declared type"
                ));
            } else {
                data.insert(name.clone(), value);
            }
        }
        (data, failures, coerced_any)
    };
    // Prefer an object of the requested @type with ≥1 projected field;
    // otherwise the first object projecting ≥1 field.
    let mut chosen: Option<(
        serde_json::Map<String, serde_json::Value>,
        Vec<String>,
        bool,
    )> = None;
    if wanted_type.is_some() {
        for obj in &objects {
            if type_matches(obj) {
                let candidate = projected(obj);
                if !candidate.0.is_empty() {
                    chosen = Some(candidate);
                    break;
                }
            }
        }
    }
    if chosen.is_none() {
        for obj in &objects {
            let candidate = projected(obj);
            if !candidate.0.is_empty() {
                chosen = Some(candidate);
                break;
            }
        }
    }
    let (data, failures, coerced_any) = chosen?;
    Some(record_from_data(
        "jsonld",
        0.98,
        Some("script[type=\"application/ld+json\"]".to_string()),
        data,
        required,
        failures,
        coerced_any,
    ))
}

fn unwrap_jsonld_value(raw: &serde_json::Value) -> serde_json::Value {
    match raw {
        serde_json::Value::Object(map) => {
            if let Some(v) = map.get("@value") {
                return v.clone();
            }
            for key in ["price", "value", "amount"] {
                if let Some(v) = map.get(key) {
                    if !v.is_object() && !v.is_array() {
                        return v.clone();
                    }
                }
            }
            raw.clone()
        }
        serde_json::Value::Array(items) => items
            .first()
            .map(unwrap_jsonld_value)
            .unwrap_or(serde_json::Value::Null),
        other => other.clone(),
    }
}

/// Extract structured records from HTML by JSON Schema (extraction-spec §3).
///
/// `strategy` is `"css"`, `"xpath"`, `"jsonld"`, or `"auto"`
/// (css → jsonld ladder order: first validated candidate wins,
/// else the candidate satisfying the most required fields, ladder
/// order breaking ties). Unsupported expressions/strategies produce
/// a `failed:` validation outcome, never a panic. `base_url` is
/// currently unused by the v0 ladder (values are text/coerced
/// scalars; link-typed absolute-URI resolution lands with recipes)
/// and kept for signature stability with the v0 pipeline.
pub fn extract_record(
    html: &str,
    _base_url: Option<&str>,
    schema: &serde_json::Value,
    strategy: &str,
) -> ExtractRecordOutcome {
    let document = Html::parse_document(html);
    let fields = schema_fields(schema);
    let required = required_fields(schema);
    let empty_failed = |validation: String| ExtractRecordOutcome {
        records: Vec::new(),
        validation,
    };
    match strategy {
        "css" => match extract_css(&document, &fields, &required) {
            Some(record) => {
                let validation = record.validation.clone();
                ExtractRecordOutcome {
                    records: vec![record],
                    validation,
                }
            }
            None => empty_failed("failed: no x-css selectors matched any field".to_string()),
        },
        "xpath" => match extract_xpath(&document, &fields, &required) {
            Ok(Some(record)) => {
                let validation = record.validation.clone();
                ExtractRecordOutcome {
                    records: vec![record],
                    validation,
                }
            }
            Ok(None) => {
                empty_failed("failed: no x-xpath expressions matched any field".to_string())
            }
            Err(e) => empty_failed(format!("failed: unsupported xpath: {e}")),
        },
        "jsonld" => match extract_jsonld(&document, &fields, &required, schema) {
            Some(record) => {
                let validation = record.validation.clone();
                ExtractRecordOutcome {
                    records: vec![record],
                    validation,
                }
            }
            None => {
                empty_failed("failed: no application/ld+json object matched the schema".to_string())
            }
        },
        "auto" => {
            let mut candidates: Vec<Record> = Vec::new();
            if let Some(record) = extract_css(&document, &fields, &required) {
                candidates.push(record);
            }
            if let Some(record) = extract_jsonld(&document, &fields, &required, schema) {
                candidates.push(record);
            }
            if candidates.is_empty() {
                return empty_failed(
                    "failed: no strategy produced a candidate (css/jsonld missed)".to_string(),
                );
            }
            let winner = candidates
                .iter()
                .find(|r| r.validation == "ok" || r.validation == "coerced")
                .cloned()
                .or_else(|| {
                    candidates
                        .iter()
                        .max_by_key(|r| satisfied_required(r, &required))
                        .cloned()
                })
                .expect("candidates non-empty");
            let validation = winner.validation.clone();
            ExtractRecordOutcome {
                records: vec![winner],
                validation,
            }
        }
        other => empty_failed(format!(
            "failed: unsupported strategy {other:?} (v0 supports css|xpath|jsonld|auto)"
        )),
    }
}

// ---------------------------------------------------------------------------
// Metadata + links
// ---------------------------------------------------------------------------

fn first_text(document: &Html, selector: &str) -> Option<String> {
    let sel = Selector::parse(selector).ok()?;
    let text: String = document.select(&sel).next()?.text().collect();
    let trimmed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn meta_content(document: &Html, attr: &str, value: &str) -> Option<String> {
    let selector = Selector::parse("meta").ok()?;
    for el in document.select(&selector) {
        if el.attr(attr) == Some(value) {
            if let Some(content) = el.attr("content") {
                if !content.is_empty() {
                    return Some(content.to_string());
                }
            }
        }
    }
    None
}

fn extract_metadata(document: &Html) -> Metadata {
    let mut og = BTreeMap::new();
    if let Ok(sel) = Selector::parse("meta") {
        for el in document.select(&sel) {
            if let Some(prop) = el.attr("property") {
                if let Some(key) = prop.strip_prefix("og:") {
                    if let Some(content) = el.attr("content") {
                        og.insert(key.to_string(), content.to_string());
                    }
                }
            }
        }
    }
    let published_at = meta_content(document, "property", "article:published_time")
        .or_else(|| first_datetime(document));
    let lang = Selector::parse("html")
        .ok()
        .and_then(|sel| document.select(&sel).next())
        .and_then(|el| el.attr("lang").map(str::to_string));
    Metadata {
        title: first_text(document, "title"),
        description: meta_content(document, "name", "description")
            .or_else(|| meta_content(document, "property", "og:description")),
        og,
        published_at,
        lang,
    }
}

fn first_datetime(document: &Html) -> Option<String> {
    let sel = Selector::parse("time[datetime]").ok()?;
    document
        .select(&sel)
        .next()
        .and_then(|el| el.attr("datetime"))
        .map(str::to_string)
}

/// Minimal absolutisation for Markdown links (full URL resolution is the
/// `url` crate's job in `nyx-crawl`; extraction keeps this dependency-light).
fn absolutize(base: Option<&str>, href: &str) -> String {
    let href = href.trim();
    if href.is_empty()
        || href.starts_with("http://")
        || href.starts_with("https://")
        || href.starts_with("data:")
        || href.starts_with("mailto:")
        || href.starts_with("tel:")
        || href.starts_with('#')
    {
        return href.to_string();
    }
    let Some(base) = base else {
        return href.to_string();
    };
    let Some((scheme, rest)) = base.split_once("://") else {
        return href.to_string();
    };
    let host = rest.split('/').next().unwrap_or("");
    if let Some(stripped) = href.strip_prefix("//") {
        return format!("{scheme}://{stripped}");
    }
    if let Some(stripped) = href.strip_prefix('/') {
        return format!("{scheme}://{host}/{stripped}");
    }
    // Relative to the base path's directory.
    let base_dir = match base.rfind('/') {
        Some(idx) if idx > scheme.len() + 2 => &base[..=idx],
        _ => return format!("{scheme}://{host}/{href}"),
    };
    format!("{base_dir}{}", href.strip_prefix("./").unwrap_or(href))
}

fn extract_links(document: &Html, base_url: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Ok(sel) = Selector::parse("a[href]") {
        for el in document.select(&sel) {
            if let Some(href) = el.attr("href") {
                let absolute = absolutize(base_url, href);
                if !out.contains(&absolute) {
                    out.push(absolute);
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Main-content selection
// ---------------------------------------------------------------------------

fn choose_root<'a>(document: &'a Html, opts: &ExtractOptions) -> Option<NodeRef<'a, Node>> {
    if !opts.include_tags.is_empty() {
        let joined = opts.include_tags.join(",");
        if let Ok(sel) = Selector::parse(&joined) {
            if let Some(el) = document.select(&sel).next() {
                return Some(*el);
            }
        }
    }
    if opts.only_main_content {
        for candidate in ["article", "main", "[id*=content]", "[class*=content]"] {
            if let Ok(sel) = Selector::parse(candidate) {
                if let Some(el) = document.select(&sel).next() {
                    return Some(*el);
                }
            }
        }
    }
    if let Ok(sel) = Selector::parse("body") {
        if let Some(el) = document.select(&sel).next() {
            return Some(*el);
        }
    }
    // parse_document always synthesises html/body; this is belt-and-braces.
    match Selector::parse("html") {
        Ok(sel) => document.select(&sel).next().map(|el| *el),
        Err(_) => None,
    }
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

struct RenderCtx<'a> {
    base_url: Option<&'a str>,
    skip_tags: Vec<String>,
}

fn is_always_skipped(tag: &str) -> bool {
    matches!(
        tag,
        "script"
            | "style"
            | "noscript"
            | "svg"
            | "iframe"
            | "object"
            | "embed"
            | "canvas"
            | "form"
            | "select"
            | "textarea"
            | "input"
            | "button"
            | "head"
            | "meta"
            | "link"
            | "base"
            | "title"
    )
}

fn is_boilerplate(tag: &str, opts: &ExtractOptions) -> bool {
    if !opts.only_main_content {
        return false;
    }
    matches!(tag, "nav" | "footer" | "aside" | "header")
}

fn tag_of(node: NodeRef<Node>) -> Option<String> {
    match node.value() {
        Node::Element(el) => Some(el.name().to_lowercase()),
        _ => None,
    }
}

fn attr_of(node: NodeRef<Node>, name: &str) -> Option<String> {
    match node.value() {
        Node::Element(el) => el
            .attrs
            .iter()
            .find(|(attr_name, _)| attr_name.local.to_string().eq_ignore_ascii_case(name))
            .map(|(_, value)| value.to_string()),
        _ => None,
    }
}

fn collapse_ws(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_was_space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !last_was_space {
                out.push(' ');
                last_was_space = true;
            }
        } else {
            out.push(ch);
            last_was_space = false;
        }
    }
    out
}

fn raw_text(node: NodeRef<Node>) -> String {
    let mut out = String::new();
    match node.value() {
        Node::Text(t) => out.push_str(&t.text),
        Node::Element(_) => {
            for child in node.children() {
                out.push_str(&raw_text(child));
            }
        }
        _ => {}
    }
    out
}

fn render_inline_children(node: NodeRef<Node>, ctx: &RenderCtx) -> String {
    let mut out = String::new();
    for child in node.children() {
        out.push_str(&render_inline(child, ctx));
    }
    collapse_ws(&out)
}

fn render_inline(node: NodeRef<Node>, ctx: &RenderCtx) -> String {
    match node.value() {
        Node::Text(t) => collapse_ws(&t.text),
        Node::Element(_) => {
            let Some(tag) = tag_of(node) else {
                return String::new();
            };
            if is_always_skipped(&tag) || ctx.skip_tags.iter().any(|t| t == &tag) {
                return String::new();
            }
            match tag.as_str() {
                "br" => " ".to_string(),
                "strong" | "b" => {
                    let inner = render_inline_children(node, ctx);
                    let trimmed = inner.trim();
                    if trimmed.is_empty() {
                        String::new()
                    } else {
                        format!("**{trimmed}**")
                    }
                }
                "em" | "i" => {
                    let inner = render_inline_children(node, ctx);
                    let trimmed = inner.trim();
                    if trimmed.is_empty() {
                        String::new()
                    } else {
                        format!("*{trimmed}*")
                    }
                }
                "code" => {
                    let inner = collapse_ws(&raw_text(node));
                    format!("`{}`", inner.trim())
                }
                "a" => {
                    let inner = render_inline_children(node, ctx);
                    let text = inner.trim();
                    match attr_of(node, "href") {
                        Some(href) if !href.is_empty() && !href.starts_with('#') => {
                            format!("[{text}]({})", absolutize(ctx.base_url, &href))
                        }
                        _ => text.to_string(),
                    }
                }
                "img" => {
                    let alt = attr_of(node, "alt").unwrap_or_default();
                    let src = attr_of(node, "src").unwrap_or_default();
                    if src.is_empty() {
                        alt
                    } else {
                        format!("![{alt}]({})", absolutize(ctx.base_url, &src))
                    }
                }
                _ => render_inline_children(node, ctx),
            }
        }
        _ => String::new(),
    }
}

fn render_list(node: NodeRef<Node>, ctx: &RenderCtx, ordered: bool, depth: usize) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut index = 1usize;
    for child in node.children() {
        if tag_of(child).as_deref() != Some("li") {
            continue;
        }
        // Inline content excluding nested lists, then nested lists indented.
        let mut inline = String::new();
        let mut nested: Vec<String> = Vec::new();
        for part in child.children() {
            match tag_of(part).as_deref() {
                Some("ul") => nested.push(render_list(part, ctx, false, depth + 1)),
                Some("ol") => nested.push(render_list(part, ctx, true, depth + 1)),
                _ => inline.push_str(&render_inline(part, ctx)),
            }
        }
        let marker = if ordered {
            format!("{index}.")
        } else {
            "-".to_string()
        };
        lines.push(format!(
            "{}{} {}",
            "  ".repeat(depth),
            marker,
            collapse_ws(&inline).trim()
        ));
        index += 1;
        for block in nested {
            lines.push(block);
        }
    }
    lines.join("\n")
}

fn render_table(node: NodeRef<Node>, ctx: &RenderCtx) -> String {
    let mut rows: Vec<Vec<String>> = Vec::new();
    fn collect_rows(node: NodeRef<Node>, ctx: &RenderCtx, rows: &mut Vec<Vec<String>>) {
        let tag = tag_of(node);
        if tag.as_deref() == Some("tr") {
            let mut cells = Vec::new();
            for cell in node.children() {
                if matches!(tag_of(cell).as_deref(), Some("td") | Some("th")) {
                    cells.push(render_inline_children(cell, ctx).trim().to_string());
                }
            }
            if !cells.is_empty() {
                rows.push(cells);
            }
            return;
        }
        for child in node.children() {
            collect_rows(child, ctx, rows);
        }
    }
    collect_rows(node, ctx, &mut rows);
    if rows.is_empty() {
        return String::new();
    }
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut lines: Vec<String> = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let mut cells: Vec<String> = row.clone();
        cells.resize(width, String::new());
        lines.push(format!("| {} |", cells.join(" | ")));
        if i == 0 {
            lines.push(format!("| {} |", vec!["---"; width].join(" | ")));
        }
    }
    lines.join("\n")
}

fn render_blocks(
    node: NodeRef<Node>,
    base_url: Option<&str>,
    opts: &ExtractOptions,
) -> Vec<String> {
    let ctx = RenderCtx {
        base_url,
        skip_tags: opts.exclude_tags.iter().map(|t| t.to_lowercase()).collect(),
    };
    render_blocks_ctx(node, &ctx, opts)
}

fn render_blocks_ctx(node: NodeRef<Node>, ctx: &RenderCtx, opts: &ExtractOptions) -> Vec<String> {
    match node.value() {
        Node::Text(t) => {
            let text = collapse_ws(&t.text);
            let trimmed = text.trim();
            if trimmed.is_empty() {
                Vec::new()
            } else {
                vec![trimmed.to_string()]
            }
        }
        Node::Element(_) => {
            let Some(tag) = tag_of(node) else {
                return Vec::new();
            };
            if is_always_skipped(&tag)
                || is_boilerplate(&tag, opts)
                || ctx.skip_tags.iter().any(|t| t == &tag)
            {
                return Vec::new();
            }
            match tag.as_str() {
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    let level = tag[1..].parse::<usize>().unwrap_or(1);
                    let text = render_inline_children(node, ctx);
                    vec![format!("{} {}", "#".repeat(level), text.trim())]
                }
                "p" | "figcaption" | "caption" => {
                    let text = render_inline_children(node, ctx);
                    let trimmed = text.trim();
                    if trimmed.is_empty() {
                        Vec::new()
                    } else {
                        vec![trimmed.to_string()]
                    }
                }
                "pre" => {
                    let raw = raw_text(node);
                    vec![format!("```\n{}\n```", raw.trim_end_matches('\n'))]
                }
                "blockquote" => {
                    let inner = render_children_blocks(node, ctx, opts);
                    let joined = inner.join("\n\n");
                    vec![joined
                        .lines()
                        .map(|line| format!("> {line}"))
                        .collect::<Vec<_>>()
                        .join("\n")]
                }
                "ul" => vec![render_list(node, ctx, false, 0)],
                "ol" => vec![render_list(node, ctx, true, 0)],
                "table" => vec![render_table(node, ctx)],
                "hr" => vec!["---".to_string()],
                "img" => {
                    let rendered = render_inline(node, ctx);
                    if rendered.trim().is_empty() {
                        Vec::new()
                    } else {
                        vec![rendered]
                    }
                }
                "br" => Vec::new(),
                _ => render_children_blocks(node, ctx, opts),
            }
        }
        _ => Vec::new(),
    }
}

fn render_children_blocks(
    node: NodeRef<Node>,
    ctx: &RenderCtx,
    opts: &ExtractOptions,
) -> Vec<String> {
    let mut out = Vec::new();
    for child in node.children() {
        out.extend(render_blocks_ctx(child, ctx, opts));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toy_title_still_plumbs() {
        assert_eq!(toy_title("<title> Hello </title>"), "Hello");
        assert_eq!(toy_title("<p>none</p>"), "");
    }

    const PAGE: &str = r#"<!DOCTYPE html>
<html lang="en"><head><title>Widget X Shop</title>
<meta name="description" content="A fine widget.">
<meta property="og:title" content="Widget X — Shop"></head>
<body>
<nav><a href="/nav-only">Nav</a></nav>
<main>
<h1>Widget X</h1>
<p>A <strong>fine</strong> widget with <a href="/buy">details</a> and <code>code</code>.</p>
<ul><li>One</li><li>Two <em>emph</em></li></ul>
<pre>fn main() {}</pre>
</main>
<footer>bye</footer>
</body></html>"#;

    #[test]
    fn extracts_markdown_metadata_and_links() {
        let out = extract(
            PAGE,
            Some("https://shop.example.com/items/1"),
            &ExtractOptions::default(),
        );
        assert!(out.markdown.contains("# Widget X"), "md: {}", out.markdown);
        assert!(out.markdown.contains("**fine**"), "md: {}", out.markdown);
        assert!(
            out.markdown
                .contains("[details](https://shop.example.com/buy)"),
            "md: {}",
            out.markdown
        );
        assert!(
            out.markdown.contains("- Two *emph*"),
            "md: {}",
            out.markdown
        );
        assert!(
            out.markdown.contains("```\nfn main() {}\n```"),
            "md: {}",
            out.markdown
        );
        assert!(
            !out.markdown.contains("Nav"),
            "nav leaked: {}",
            out.markdown
        );
        assert!(
            !out.markdown.contains("bye"),
            "footer leaked: {}",
            out.markdown
        );
        assert_eq!(out.metadata.title.as_deref(), Some("Widget X Shop"));
        assert_eq!(out.metadata.description.as_deref(), Some("A fine widget."));
        assert_eq!(out.metadata.lang.as_deref(), Some("en"));
        assert!(
            out.links
                .contains(&"https://shop.example.com/buy".to_string()),
            "links: {:?}",
            out.links
        );
        assert_eq!(out.links.len(), 2, "links: {:?}", out.links);
    }

    #[test]
    fn boilerplate_included_when_only_main_content_false() {
        let opts = ExtractOptions {
            only_main_content: false,
            ..ExtractOptions::default()
        };
        let out = extract(PAGE, None, &opts);
        assert!(out.markdown.contains("Nav"), "md: {}", out.markdown);
    }

    #[test]
    fn table_renders_as_pipe_table() {
        let html = "<html><body><table><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr></table></body></html>";
        let md = extract_markdown(html);
        assert!(md.contains("| A | B |"), "md: {md}");
        assert!(md.contains("| --- | --- |"), "md: {md}");
        assert!(md.contains("| 1 | 2 |"), "md: {md}");
    }

    #[test]
    fn absolutize_handles_relative_forms() {
        let base = Some("https://example.com/docs/page.html");
        assert_eq!(absolutize(base, "/root"), "https://example.com/root");
        assert_eq!(
            absolutize(base, "next.html"),
            "https://example.com/docs/next.html"
        );
        assert_eq!(
            absolutize(base, "//cdn.example.com/x"),
            "https://cdn.example.com/x"
        );
        assert_eq!(
            absolutize(base, "https://other.example/y"),
            "https://other.example/y"
        );
        assert_eq!(absolutize(base, "#frag"), "#frag");
        assert_eq!(absolutize(None, "/root"), "/root");
    }

    // --- Ladder v0 ---------------------------------------------------

    const RECORD_PAGE: &str = r#"<!DOCTYPE html>
<html><head><title>Widget</title>
<script type="application/ld+json">
{"@context":"https://schema.org","@type":"Organization","name":"Acme Corp"}
</script>
<script type="application/ld+json">
{"@context":"https://schema.org","@type":"Product","name":"Fixture Widget",
 "price":{"@type":"PriceSpecification","price":42.5},"availability":"InStock"}
</script>
</head><body><main>
<div class="product"><h1>Fixture Widget</h1><span class="price">£42.50</span></div>
<p class="desc">A fine widget.</p>
</main></body></html>"#;

    #[test]
    fn css_strategy_extracts_and_coerces() {
        let schema = serde_json::json!({
            "type": "object",
            "required": ["title", "price"],
            "properties": {
                "title": {"type": "string", "x-css": "div.product h1"},
                "price": {"type": "number", "x-css": ".price"}
            }
        });
        let out = extract_record(RECORD_PAGE, None, &schema, "css");
        assert_eq!(out.records.len(), 1);
        let record = &out.records[0];
        assert_eq!(record.data["title"], "Fixture Widget");
        assert_eq!(record.data["price"], 42.5);
        assert_eq!(record.validation, "coerced");
        assert_eq!(record.provenance.strategy, "css");
        assert_eq!(record.provenance.confidence, 1.0);
        // First matched field in schema order (title declared first)
        // names provenance.
        assert_eq!(
            record.provenance.selector.as_deref(),
            Some("div.product h1")
        );
    }

    #[test]
    fn xpath_descendant_and_predicate() {
        let schema = serde_json::json!({
            "type": "object",
            "required": ["title"],
            "properties": {
                "title": {"type": "string", "x-xpath": "//div[@class='product']/h1"},
                "price": {"type": "number", "x-xpath": "/html/body/main/div/span"}
            }
        });
        let out = extract_record(RECORD_PAGE, None, &schema, "xpath");
        assert_eq!(out.records.len(), 1);
        let record = &out.records[0];
        assert_eq!(record.data["title"], "Fixture Widget");
        assert_eq!(record.data["price"], 42.5);
        assert_eq!(record.provenance.strategy, "xpath");
        assert_eq!(record.provenance.confidence, 0.9);
    }

    #[test]
    fn jsonld_type_match_and_projection() {
        let schema = serde_json::json!({
            "type": "object",
            "x-jsonld-type": "Product",
            "required": ["name", "price"],
            "properties": {
                "name": {"type": "string"},
                "price": {"type": "number"},
                "availability": {"type": "string"}
            }
        });
        let out = extract_record(RECORD_PAGE, None, &schema, "jsonld");
        assert_eq!(out.records.len(), 1);
        let record = &out.records[0];
        assert_eq!(record.data["name"], "Fixture Widget");
        assert_eq!(record.data["price"], 42.5);
        assert_eq!(record.data["availability"], "InStock");
        assert_eq!(record.provenance.strategy, "jsonld");
        assert_eq!(record.provenance.confidence, 0.98);
        assert_eq!(
            record.provenance.selector.as_deref(),
            Some("script[type=\"application/ld+json\"]")
        );
        assert_eq!(record.validation, "ok");
    }

    #[test]
    fn missing_required_stays_missing_and_fails_validation() {
        let schema = serde_json::json!({
            "type": "object",
            "required": ["title", "price"],
            "properties": {
                "title": {"type": "string", "x-css": "h1"},
                "price": {"type": "number", "x-css": ".does-not-exist"}
            }
        });
        let out = extract_record(RECORD_PAGE, None, &schema, "css");
        assert_eq!(out.records.len(), 1);
        let record = &out.records[0];
        assert_eq!(record.data["title"], "Fixture Widget");
        assert!(
            !record.data.as_object().unwrap().contains_key("price"),
            "missing stays missing (absent, not null/invented): {}",
            record.data
        );
        assert!(
            record.validation.starts_with("failed:") && record.validation.contains("price"),
            "validation: {}",
            record.validation
        );
    }

    #[test]
    fn auto_falls_back_css_miss_to_jsonld() {
        let schema = serde_json::json!({
            "type": "object",
            "x-jsonld-type": "Product",
            "required": ["name"],
            "properties": {
                "name": {"type": "string", "x-css": ".missing-name"}
            }
        });
        let out = extract_record(RECORD_PAGE, None, &schema, "auto");
        assert_eq!(out.records.len(), 1);
        let record = &out.records[0];
        assert_eq!(record.provenance.strategy, "jsonld");
        assert_eq!(record.data["name"], "Fixture Widget");
    }

    #[test]
    fn unsupported_xpath_is_validation_error_not_panic() {
        let schema = serde_json::json!({
            "type": "object",
            "properties": {
                "title": {"type": "string", "x-xpath": "//div[contains(@class,'product')]"}
            }
        });
        let out = extract_record(RECORD_PAGE, None, &schema, "xpath");
        assert!(out.records.is_empty(), "records: {:?}", out.records);
        assert!(
            out.validation.contains("unsupported xpath"),
            "validation: {}",
            out.validation
        );
    }
}
