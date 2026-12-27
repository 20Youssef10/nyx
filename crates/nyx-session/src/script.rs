//! Session script YAML (Phase 3 Batch 1, Item 6).
//!
//! A script is a **presentation** of the shared `nyx-iface` action
//! types — never a second schema. Parsing accepts full YAML subset
//! documents (block mappings/sequences, flow mappings, quoted/plain
//! scalars) via the vendored mini-parser below, or a JSON document
//! (JSON is a YAML subset). No new external dependency: the parser is
//! deliberately small and rejects constructs outside the script shape
//! with a typed line error rather than guessing.
//!
//! **Replay determinism contract (stated precisely):** replaying a
//! script against the same starting page state (same served bytes,
//! same viewport, same browser build) yields the same ActionLog shape
//! — same action kinds in the same order, same targets, same result
//! statuses, same snapshot ids for identical page bytes. No
//! determinism is claimed against a live, changing site: if the site
//! changes between record and replay, actions re-resolve against
//! fresh dumps (refs are fingerprint-checked and go stale loudly),
//! and divergence surfaces as typed per-action failures. Grants are
//! **never** baked into a script: replay re-checks every grant at
//! execution time through `nyx-session` (Gate B).
//!
//! Secrets never literal: a text fill targeting
//! `input[type=password]` is rejected at load with a hint to use
//! `env:`/`credential:` value forms (the session service re-checks at
//! execution regardless).

use nyx_iface::{CreateSessionRequest, SessionAction, SessionBudget};

/// Current script format version.
pub const SCRIPT_VERSION: u32 = 1;
/// ActionLog export header version (recording → script).
pub const EXPORT_VERSION: u32 = 1;

/// A parsed session script.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionScript {
    /// Script format version (must equal [`SCRIPT_VERSION`]).
    pub version: u32,
    /// Session create parameters (engine/budget/TTLs/profile named here).
    pub create: CreateSessionRequest,
    /// Batch failure policy (`stop` default | `continue`).
    pub on_failure: String,
    /// Ordered steps.
    pub steps: Vec<SessionAction>,
    /// Non-fatal load lints (password-text-fill hints etc.).
    pub lints: Vec<String>,
}

/// Script parse/validation failure (typed, with a human hint).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptError {
    /// The document is not valid in the supported YAML subset.
    Parse(String),
    /// A field value is invalid (version, unknown keys, …).
    Invalid(String),
    /// A load-time lint rejected the script (e.g. literal password fill).
    LintRejected(String),
}

impl std::fmt::Display for ScriptError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScriptError::Parse(m) => write!(f, "script parse error: {m}"),
            ScriptError::Invalid(m) => write!(f, "invalid script: {m}"),
            ScriptError::LintRejected(m) => write!(f, "script rejected: {m}"),
        }
    }
}

impl std::error::Error for ScriptError {}

type YamlResult = Result<serde_json::Value, ScriptError>;

fn yaml_err<T>(msg: impl Into<String>) -> Result<T, ScriptError> {
    Err(ScriptError::Parse(msg.into()))
}

/// Parse a session script document (YAML subset or JSON).
pub fn parse_script(text: &str) -> Result<SessionScript, ScriptError> {
    let trimmed = text.trim();
    // JSON fast path (JSON is a YAML subset; recording exports emit
    // commented YAML, hand-authored scripts may be either).
    let value: serde_json::Value = if trimmed.starts_with('{') {
        serde_json::from_str(trimmed).map_err(|e| ScriptError::Parse(format!("json: {e}")))?
    } else {
        parse_yaml_subset(text)?
    };
    let obj = value
        .as_object()
        .ok_or_else(|| ScriptError::Invalid("script root must be a mapping".into()))?;

    let version = obj.get("version").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
    if version != SCRIPT_VERSION {
        return Err(ScriptError::Invalid(format!(
            "unsupported script version {version} (expected {SCRIPT_VERSION})"
        )));
    }
    let on_failure = obj
        .get("on_failure")
        .and_then(|v| v.as_str())
        .unwrap_or("stop")
        .to_string();
    if on_failure != "stop" && on_failure != "continue" {
        return Err(ScriptError::Invalid(format!(
            "on_failure must be 'stop' or 'continue', got '{on_failure}'"
        )));
    }

    let create = create_from_value(&value);
    let steps_value = obj
        .get("steps")
        .ok_or_else(|| ScriptError::Invalid("script requires a 'steps' sequence".into()))?;
    let steps_arr = steps_value
        .as_array()
        .ok_or_else(|| ScriptError::Invalid("'steps' must be a sequence".into()))?;
    let mut steps = Vec::with_capacity(steps_arr.len());
    for (i, step) in steps_arr.iter().enumerate() {
        let action: SessionAction = serde_json::from_value(step.clone())
            .map_err(|e| ScriptError::Invalid(format!("steps[{i}] is not a valid action: {e}")))?;
        steps.push(action);
    }

    let mut lints = Vec::new();
    lint_steps(&steps, &mut lints)?;

    Ok(SessionScript {
        version,
        create,
        on_failure,
        steps,
        lints,
    })
}

fn create_from_value(root: &serde_json::Value) -> CreateSessionRequest {
    let obj = root.as_object();
    let get = |k: &str| obj.and_then(|o| o.get(k));
    let budget =
        get("budget").and_then(|b| serde_json::from_value::<SessionBudget>(b.clone()).ok());
    CreateSessionRequest {
        profile: get("profile").and_then(|v| v.as_str()).map(str::to_string),
        budget_pages: get("budget")
            .and_then(|b| b.get("pages"))
            .and_then(|v| v.as_u64())
            .map(|n| n as u32),
        budget,
        engine: get("engine").and_then(|v| v.as_str()).map(str::to_string),
        cdp_endpoint: get("cdp_endpoint")
            .and_then(|v| v.as_str())
            .map(str::to_string),
        idle_ttl_s: get("idle_ttl_s").and_then(|v| v.as_u64()),
        hard_ttl_s: get("hard_ttl_s").and_then(|v| v.as_u64()),
        save_profile_on_close: get("save_profile_on_close")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    }
}

fn lint_steps(steps: &[SessionAction], lints: &mut Vec<String>) -> Result<(), ScriptError> {
    for (i, step) in steps.iter().enumerate() {
        match step {
            SessionAction::Fill {
                target,
                selector,
                value,
                text,
            } => {
                let css = target_css(target).or_else(|| selector.clone());
                let literal =
                    matches!(value, Some(nyx_iface::FillValue::Text { .. })) || text.is_some();
                if literal {
                    if let Some(sel) = &css {
                        if sel.contains("password") {
                            return Err(ScriptError::LintRejected(format!(
                                "steps[{i}]: literal text fill targets a password field ({sel:?}); \
                                 use value {{kind: env, var: …}} or {{kind: credential, …}} instead \
                                 (secrets never literal in scripts)"
                            )));
                        }
                    }
                    lints.push(format!(
                        "steps[{i}]: literal text fill is recorded redacted in the ActionLog and cannot be replayed from the log"
                    ));
                }
            }
            SessionAction::FillCredential { .. } => {
                lints.push(format!(
                    "steps[{i}]: credential fill re-checks credential:use + origin binding at replay (Batch 2 class)"
                ));
            }
            SessionAction::Evaluate { .. } => {
                lints.push(format!(
                    "steps[{i}]: evaluate re-checks session:evaluate at replay and is recorded as a hash only"
                ));
            }
            _ => {}
        }
    }
    Ok(())
}

fn target_css(t: &Option<nyx_iface::Target>) -> Option<String> {
    match t {
        Some(nyx_iface::Target::Css { selector }) => Some(selector.clone()),
        _ => None,
    }
}

/// Serialise a script as YAML (block style, comments allowed in the
/// emitted header). Output round-trips through [`parse_script`].
pub fn script_to_yaml(script: &SessionScript) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "# nyx session script (version {})\n",
        script.version
    ));
    out.push_str(&format!("version: {}\n", script.version));
    out.push_str(&format!("on_failure: {}\n", script.on_failure));
    if let Some(engine) = &script.create.engine {
        out.push_str(&format!("engine: {}\n", yaml_scalar(engine)));
    }
    if let Some(profile) = &script.create.profile {
        out.push_str(&format!("profile: {}\n", yaml_scalar(profile)));
    }
    if let Some(budget) = &script.create.budget {
        out.push_str("budget:\n");
        if let Some(pages) = budget.pages {
            out.push_str(&format!("  pages: {pages}\n"));
        }
        if let Some(minutes) = budget.minutes {
            out.push_str(&format!("  minutes: {minutes}\n"));
        }
    } else if let Some(pages) = script.create.budget_pages {
        out.push_str(&format!("budget_pages: {pages}\n"));
    }
    if let Some(idle) = script.create.idle_ttl_s {
        out.push_str(&format!("idle_ttl_s: {idle}\n"));
    }
    if let Some(hard) = script.create.hard_ttl_s {
        out.push_str(&format!("hard_ttl_s: {hard}\n"));
    }
    out.push_str("steps:\n");
    for action in &script.steps {
        out.push_str("  - ");
        out.push_str(&serde_json::to_string(action).unwrap_or_else(|_| "{}".into()));
        out.push('\n');
    }
    out
}

fn yaml_scalar(s: &str) -> String {
    if s.is_empty()
        || s.contains([':', '#', '[', ']', '{', '}', '\n'])
        || s.starts_with(|c: char| c.is_whitespace())
        || s.ends_with(|c: char| c.is_whitespace())
    {
        format!("{:?}", s)
    } else {
        s.to_string()
    }
}

/// One playback gap in a recording export: a step the log cannot
/// faithfully reproduce (redacted values, credential leases, evaluate
/// bodies). Emitted as YAML comments, never invented steps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedGap {
    /// ActionLog seq the gap refers to.
    pub seq: i64,
    /// Action kind.
    pub action: String,
    /// Why it is a gap.
    pub reason: String,
}

/// Recording → script export result.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptExport {
    /// The exported script (replayable steps only).
    pub script: SessionScript,
    /// Steps present in the recording but not replayable from the log.
    pub gaps: Vec<RecordedGap>,
    /// YAML rendering (comments carry the gaps).
    pub yaml: String,
}

/// Export a session's ActionLog rows to a script. Steps whose payloads
/// are fully recorded round-trip; fills/evaluates/credential steps
/// become recorded gaps (the log is redacted by design).
pub fn export_recording_to_script(rows: &[nyx_store::ActionLogRecord]) -> ScriptExport {
    let mut steps = Vec::new();
    let mut gaps = Vec::new();
    for row in rows {
        let payload: serde_json::Value =
            serde_json::from_str(&row.payload_json).unwrap_or(serde_json::Value::Null);
        match row.action.as_str() {
            "fill" => {
                gaps.push(RecordedGap {
                    seq: row.seq,
                    action: row.action.clone(),
                    reason: "fill value is redacted in the ActionLog; re-author with env:/credential: value".into(),
                });
            }
            "type" => {
                gaps.push(RecordedGap {
                    seq: row.seq,
                    action: row.action.clone(),
                    reason: "typed text is redacted in the ActionLog".into(),
                });
            }
            "evaluate" => {
                gaps.push(RecordedGap {
                    seq: row.seq,
                    action: row.action.clone(),
                    reason: format!(
                        "evaluate script recorded as hash only ({}); not replayable by default",
                        row.args_hash
                    ),
                });
            }
            "fill_credential" => {
                gaps.push(RecordedGap {
                    seq: row.seq,
                    action: row.action.clone(),
                    reason: "credential lease is one-time and origin-bound; replay re-authorises at execution".into(),
                });
            }
            _ => {
                if let Ok(action) = serde_json::from_value::<SessionAction>(payload) {
                    steps.push(action);
                } else {
                    gaps.push(RecordedGap {
                        seq: row.seq,
                        action: row.action.clone(),
                        reason: "payload did not deserialize as a session action".into(),
                    });
                }
            }
        }
    }
    let script = SessionScript {
        version: SCRIPT_VERSION,
        create: CreateSessionRequest::default(),
        on_failure: "stop".to_string(),
        steps,
        lints: vec![],
    };
    let mut yaml = format!(
        "# nyx session recording export (export version {EXPORT_VERSION})\n\
         # Replay determinism: same script over the same starting page state\n\
         # yields the same ActionLog shape; no determinism is claimed against\n\
         # a live, changing site. Grants are re-checked at replay.\n"
    );
    for gap in &gaps {
        yaml.push_str(&format!(
            "# gap seq {} ({}): {}\n",
            gap.seq, gap.action, gap.reason
        ));
    }
    yaml.push_str(&script_to_yaml(&script));
    ScriptExport { script, gaps, yaml }
}

// ---------------------------------------------------------------------------
// minimal YAML-subset parser (block mappings/sequences + flow JSON values)
// ---------------------------------------------------------------------------

pub fn parse_yaml_subset(text: &str) -> YamlResult {
    let lines: Vec<&str> = text.lines().collect();
    let mut pos = 0usize;
    let value = parse_block(&lines, &mut pos, 0)?;
    // trailing blank/comment lines are fine; anything else is an error
    while pos < lines.len() {
        let t = lines[pos].trim();
        if t.is_empty() || t.starts_with('#') {
            pos += 1;
        } else {
            return yaml_err(format!("unexpected trailing content at line {}", pos + 1));
        }
    }
    Ok(value)
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

fn is_blank_or_comment(line: &str) -> bool {
    let t = line.trim();
    t.is_empty() || t.starts_with('#')
}

fn parse_block(lines: &[&str], pos: &mut usize, min_indent: usize) -> YamlResult {
    while *pos < lines.len() && is_blank_or_comment(lines[*pos]) {
        *pos += 1;
    }
    if *pos >= lines.len() {
        return Ok(serde_json::Value::Null);
    }
    let first = lines[*pos];
    let indent = indent_of(first);
    if indent < min_indent {
        return Ok(serde_json::Value::Null);
    }
    let trimmed = first.trim_start();
    if trimmed.starts_with("- ") || trimmed == "-" {
        parse_sequence(lines, pos, indent)
    } else if looks_like_mapping(trimmed) {
        parse_mapping(lines, pos, indent)
    } else {
        // scalar document / flow value on one line
        let v = parse_inline(trimmed)?;
        *pos += 1;
        Ok(v)
    }
}

/// Quote bare mapping keys in a YAML flow value so JSON accepts it:
/// `{kind: css, selector: "#go"}` → `{"kind": "css", "selector": "#go"}`.
/// String contents are preserved verbatim (escape-aware scan); already
/// quoted keys/values pass through untouched.
fn quote_flow_keys(s: &str) -> String {
    // Tokenise flow YAML into JSON: quote bare words when they are
    // mapping keys (`word:`) or mapping values (`: word`, `, word`),
    // leaving already-quoted strings and numbers/bools/null alone.
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len() + 24);
    let mut i = 0usize;
    let mut in_str = false;
    let mut escaped = false;
    while i < bytes.len() {
        let c = bytes[i] as char;
        if in_str {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if c == '"' {
            in_str = true;
            out.push(c);
            i += 1;
            continue;
        }
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '$') {
            let start = i;
            while i < bytes.len() {
                let wc = bytes[i] as char;
                if wc.is_ascii_alphanumeric() || matches!(wc, '_' | '-' | '.' | '$') {
                    i += 1;
                } else {
                    break;
                }
            }
            let word = &s[start..i];
            // lookahead: what follows?
            let mut j = i;
            while j < bytes.len() && (bytes[j] as char).is_whitespace() {
                j += 1;
            }
            let next = if j < bytes.len() {
                bytes[j] as char
            } else {
                '\0'
            };
            // previous significant char in output (key position or value position)
            let prev = out
                .chars()
                .rev()
                .find(|ch| !ch.is_whitespace())
                .unwrap_or('\0');
            let is_key = next == ':';
            let is_value = matches!(prev, ':' | ',' | '{' | '[');
            let bare_ok =
                matches!(word, "true" | "false" | "null" | "~") || word.parse::<f64>().is_ok();
            if (is_key || is_value) && !bare_ok {
                out.push('"');
                out.push_str(word);
                out.push('"');
            } else {
                out.push_str(word);
            }
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

fn looks_like_mapping(s: &str) -> bool {
    // `key:` or `key: value` with a simple key (no flow brackets first)
    if s.starts_with('{') || s.starts_with('[') || s.starts_with('"') || s.starts_with('\'') {
        return false;
    }
    match s.find(':') {
        Some(i) => {
            let key = &s[..i];
            !key.is_empty()
                && key
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
                && (i + 1 == s.len() || s.as_bytes()[i + 1] == b' ')
        }
        None => false,
    }
}

fn parse_mapping(lines: &[&str], pos: &mut usize, indent: usize) -> YamlResult {
    let mut map = serde_json::Map::new();
    while *pos < lines.len() {
        let line = lines[*pos];
        if is_blank_or_comment(line) {
            *pos += 1;
            continue;
        }
        let ind = indent_of(line);
        if ind < indent {
            break;
        }
        if ind > indent {
            return yaml_err(format!("unexpected indent at line {}", *pos + 1));
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with("- ") || trimmed == "-" {
            break;
        }
        let colon = trimmed
            .find(':')
            .ok_or_else(|| ScriptError::Parse(format!("expected 'key:' at line {}", *pos + 1)))?;
        let key = trimmed[..colon].trim().to_string();
        let rest = trimmed[colon + 1..].trim();
        *pos += 1;
        if rest.is_empty() {
            // nested block (mapping/sequence) or null
            let save = *pos;
            while *pos < lines.len() && is_blank_or_comment(lines[*pos]) {
                *pos += 1;
            }
            if *pos < lines.len() && indent_of(lines[*pos]) > indent {
                let v = parse_block(lines, pos, indent + 1)?;
                map.insert(key, v);
            } else {
                *pos = save;
                map.insert(key, serde_json::Value::Null);
            }
        } else if rest == "|" || rest == ">" || rest.starts_with('|') || rest.starts_with('>') {
            // block scalar: collect subsequent more-indented lines
            let mut body = String::new();
            while *pos < lines.len() {
                let l = lines[*pos];
                if l.trim().is_empty() {
                    body.push('\n');
                    *pos += 1;
                    continue;
                }
                if indent_of(l) <= indent {
                    break;
                }
                body.push_str(l.trim());
                body.push('\n');
                *pos += 1;
            }
            map.insert(key, serde_json::Value::String(body.trim_end().to_string()));
        } else {
            let v = parse_inline(rest)?;
            map.insert(key, v);
        }
    }
    Ok(serde_json::Value::Object(map))
}

fn parse_sequence(lines: &[&str], pos: &mut usize, indent: usize) -> YamlResult {
    let mut items = Vec::new();
    while *pos < lines.len() {
        let line = lines[*pos];
        if is_blank_or_comment(line) {
            *pos += 1;
            continue;
        }
        let ind = indent_of(line);
        if ind != indent {
            break;
        }
        let trimmed = line.trim_start();
        if !(trimmed.starts_with("- ") || trimmed == "-") {
            break;
        }
        let after_dash = if trimmed == "-" { "" } else { &trimmed[2..] };
        let item_indent = indent + 2;
        if after_dash.trim().is_empty() {
            *pos += 1;
            let v = parse_block(lines, pos, item_indent)?;
            items.push(v);
        } else if looks_like_mapping(after_dash.trim()) {
            // inline first key of a mapping item: rewrite the line as a
            // mapping line at item_indent and parse the mapping block.
            let synthetic = format!("{}{}", " ".repeat(item_indent), after_dash.trim_start());
            let owned: Vec<String> = {
                let mut all: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
                all[*pos] = synthetic;
                all
            };
            let refs: Vec<&str> = owned.iter().map(|s| s.as_str()).collect();
            // parse from the synthetic line with a sub-cursor
            let mut sub = *pos;
            let v = parse_mapping(&refs, &mut sub, item_indent)?;
            *pos = sub;
            items.push(v);
        } else {
            let v = parse_inline(after_dash.trim())?;
            *pos += 1;
            items.push(v);
        }
    }
    Ok(serde_json::Value::Array(items))
}

/// Parse an inline YAML value: flow JSON (`{}`/`[]`), quoted string,
/// number, bool, null — else a plain scalar string.
fn parse_inline(s: &str) -> YamlResult {
    let t = s.trim();
    // strip trailing comment for plain scalars only (flow handled by JSON)
    if t.starts_with('{') || t.starts_with('[') {
        // YAML flow allows bare keys (`{kind: css}`); quote them so the
        // JSON parser accepts the value (keys keep YAML semantics —
        // strings — which matches the script shapes we parse).
        let quoted = quote_flow_keys(t);
        return serde_json::from_str(&quoted)
            .map_err(|e| ScriptError::Parse(format!("flow value: {e}")));
    }
    if (t.starts_with('"') && t.ends_with('"') && t.len() >= 2)
        || (t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2)
    {
        let inner = &t[1..t.len() - 1];
        let unescaped = if t.starts_with('"') {
            inner
                .replace("\\n", "\n")
                .replace("\\\"", "\"")
                .replace("\\\\", "\\")
        } else {
            inner.replace("''", "'")
        };
        return Ok(serde_json::Value::String(unescaped));
    }
    let plain = match t.find(" #") {
        Some(i) => t[..i].trim(),
        None => t,
    };
    Ok(match plain {
        "" | "~" | "null" | "Null" | "NULL" => serde_json::Value::Null,
        "true" | "True" | "TRUE" => serde_json::Value::Bool(true),
        "false" | "False" | "FALSE" => serde_json::Value::Bool(false),
        _ => {
            if let Ok(i) = plain.parse::<i64>() {
                serde_json::Value::Number(i.into())
            } else if let Ok(f) = plain.parse::<f64>() {
                serde_json::Number::from_f64(f)
                    .map(serde_json::Value::Number)
                    .unwrap_or_else(|| serde_json::Value::String(plain.to_string()))
            } else {
                serde_json::Value::String(plain.to_string())
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_block_script() {
        let text = r##"
version: 1
on_failure: stop
engine: chromium
budget:
  pages: 10
steps:
  - type: navigate
    url: "https://example.com/"
  - type: click
    target: {kind: css, selector: "#go"}
  - type: wait_for
    spec: {kind: selector, target: {kind: css, selector: ".done"}}
"##;
        let script = parse_script(text).unwrap();
        assert_eq!(script.version, 1);
        assert_eq!(script.steps.len(), 3);
        assert_eq!(script.create.budget_pages, Some(10));
        match &script.steps[1] {
            SessionAction::Click { target, .. } => {
                assert!(matches!(target, Some(nyx_iface::Target::Css { .. })))
            }
            other => panic!("unexpected step {other:?}"),
        }
    }

    #[test]
    fn password_literal_fill_rejected() {
        let text = r#"{"version":1,"steps":[{"type":"fill","target":{"kind":"css","selector":"input[type=password]"},"value":{"kind":"text","text":"hunter2"}}]}"#;
        let err = parse_script(text).unwrap_err();
        assert!(matches!(err, ScriptError::LintRejected(_)), "{err:?}");
    }

    #[test]
    fn export_round_trips_replayable_steps() {
        let rows = vec![
            nyx_store::ActionLogRecord {
                session_id: "ses_x".into(),
                seq: 1,
                action: "navigate".into(),
                payload_json: r#"{"type":"navigate","url":"https://example.com/"}"#.into(),
                args_hash: "a".repeat(64),
                result_json: "{}".into(),
                grant_scopes_used: vec!["session".into()],
                actor_principal_id: "prn_1".into(),
                created_at: 1,
            },
            nyx_store::ActionLogRecord {
                session_id: "ses_x".into(),
                seq: 2,
                action: "evaluate".into(),
                payload_json: r#"{"type":"evaluate","script":{"sha256":"abc"}}"#.into(),
                args_hash: "b".repeat(64),
                result_json: "{}".into(),
                grant_scopes_used: vec![],
                actor_principal_id: "prn_1".into(),
                created_at: 2,
            },
        ];
        let export = export_recording_to_script(&rows);
        assert_eq!(export.script.steps.len(), 1);
        assert_eq!(export.gaps.len(), 1);
        assert_eq!(export.gaps[0].action, "evaluate");
        let reparsed = parse_script(&export.yaml).unwrap();
        assert_eq!(reparsed.steps.len(), 1);
    }
}
