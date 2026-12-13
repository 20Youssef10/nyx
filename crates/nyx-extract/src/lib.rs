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
}
