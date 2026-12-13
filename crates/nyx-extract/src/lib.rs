//! `nyx-extract` — content pipeline (Phase 1).
//!
//! Planned pipeline (extraction-spec): sanitize → readability → Markdown,
//! then the deterministic extraction ladder (CSS/XPath → JSON-LD →
//! semantic → heuristic → LLM-BYOB → plugin). Every record carries
//! provenance; missing stays missing.
//!
//! Phase 0 ships only the golden-harness plumbing: [`toy_title`] is a
//! deliberately naive fixture transform proving byte-determinism of the
//! harness (input bytes + options → committed golden bytes), **not**
//! extraction behaviour. It is replaced by the real pipeline in Phase 1,
//! at which point golden regeneration requires a `pipeline_version` bump
//! and a reviewed regeneration PR (testing-and-benchmarks §2).

/// Extraction pipeline version. Golden artefacts are reproducible iff
/// (snapshot bytes, options incl. recipe/plugin hashes, pipeline version,
/// deterministic strategy) are identical (api-spec §10).
pub const PIPELINE_VERSION: &str = "0.1.0-toy";

/// Naive `<title>` extractor used *only* as golden-harness plumbing.
/// Returns the first `<title>…</title>` contents, trimmed, or an empty
/// string. Byte-deterministic for identical input bytes.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toy_title_extracts() {
        assert_eq!(toy_title("<title> Hello </title>"), "Hello");
        assert_eq!(toy_title("<p>none</p>"), "");
    }
}
