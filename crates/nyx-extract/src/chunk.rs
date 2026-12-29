//! FR-18 chunking stages needed by `answer` (Batch 4 disposition
//! of Flag F-5): token-window chunking + structure-aware
//! (heading/paragraph) chunking as pure, deterministic functions
//! of snapshot text.
//!
//! Shipped stages: (a) structure-aware segmentation on Markdown
//! headings and paragraph (blank-line) boundaries, carrying the
//! governing heading into each chunk; (b) a token-estimate window
//! (`ceil(chars/4)`, planning only per FR-17 — never an accounting
//! figure) packing whole paragraphs, with whitespace-boundary
//! splitting only for a single paragraph larger than the window.
//!
//! Deferred, recorded honestly: the semantic-embedding stage
//! (optional via BYO/local model in FR-18's own wording) is not
//! shipped — no local embedding model path exists without new
//! dependencies, and `answer`'s contract over multi-chunk pages
//! (citations pointing at snapshot + chunk offsets) does not need
//! it. BM25 keyword filtering and link compaction live at the
//! retrieval/prompt layer (`nyx-jobs` answer service), where the
//! architecture §5.3 contract needs them.

/// One deterministic text chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextChunk {
    /// Chunk text (paragraphs joined by blank lines; a split
    /// paragraph piece is a contiguous slice of the source).
    pub text: String,
    /// Governing Markdown heading (`# …` line text, `#`s stripped),
    /// when the chunk sits under one.
    pub heading: Option<String>,
    /// Char offset of the chunk start in the source text.
    pub start_char: usize,
    /// Char offset just past the chunk end in the source text.
    pub end_char: usize,
    /// Planning-only token estimate (`ceil(chars/4)`).
    pub est_tokens: u64,
}

fn est_tokens(text: &str) -> u64 {
    (text.chars().count() as u64).div_ceil(4)
}

fn heading_of(line: &str) -> Option<String> {
    let trimmed = line.trim_end();
    let hashes = trimmed.chars().take_while(|c| *c == '#').count();
    if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
        let text = trimmed[hashes..].trim();
        if !text.is_empty() {
            return Some(text.to_string());
        }
    }
    None
}

/// A paragraph block with its source span and governing heading.
struct Block {
    text: String,
    heading: Option<String>,
    start_char: usize,
    end_char: usize,
}

fn blocks(text: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut heading: Option<String> = None;
    let mut current: Vec<&str> = Vec::new();
    let mut current_start: usize = 0;
    let mut char_pos: usize = 0;

    let flush = |current: &mut Vec<&str>,
                 out: &mut Vec<Block>,
                 heading: &Option<String>,
                 start: usize,
                 end: usize| {
        if current.is_empty() {
            return;
        }
        let joined = current.join("\n");
        let trimmed = joined.trim();
        if !trimmed.is_empty() {
            // Span covers the trimmed paragraph within [start, end).
            let lead = joined.len() - joined.trim_start().len();
            let lead_chars = joined[..lead].chars().count();
            let trail_chars = joined.chars().count() - trimmed.chars().count() - lead_chars;
            out.push(Block {
                text: trimmed.to_string(),
                heading: heading.clone(),
                start_char: start + lead_chars,
                end_char: end - trail_chars,
            });
        }
        current.clear();
    };

    for line in text.split_inclusive('\n') {
        let line_chars = line.chars().count();
        let bare = line.trim_end_matches(['\n', '\r']);
        if bare.trim().is_empty() {
            flush(&mut current, &mut out, &heading, current_start, char_pos);
        } else if let Some(h) = heading_of(bare) {
            flush(&mut current, &mut out, &heading, current_start, char_pos);
            heading = Some(h);
            // The heading itself is its own one-line block so it is
            // retrievable text, governed by itself.
            out.push(Block {
                text: bare.trim().to_string(),
                heading: heading.clone(),
                start_char: char_pos,
                end_char: char_pos + bare.trim().chars().count(),
            });
            current_start = char_pos + line_chars;
        } else {
            if current.is_empty() {
                current_start = char_pos;
            }
            current.push(bare);
        }
        char_pos += line_chars;
    }
    flush(&mut current, &mut out, &heading, current_start, char_pos);
    out
}

/// Split one oversized block at whitespace boundaries into pieces
/// of at most `max_tokens` estimated tokens (the final piece may
/// be short; a single word longer than the window is hard-split
/// on char boundaries — deterministic either way).
fn split_block(block: Block, max_tokens: u64, out: &mut Vec<TextChunk>) {
    let chars: Vec<char> = block.text.chars().collect();
    let max_chars = (max_tokens.saturating_mul(4)).max(1) as usize;
    let mut i = 0usize;
    while i < chars.len() {
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        // Largest in-budget prefix, backed off to the last
        // whitespace (hard char cut only when one word overflows).
        let mut end = usize::min(chars.len(), i + max_chars);
        if end < chars.len() {
            if let Some(pos) = chars[i..end].iter().rposition(|c| c.is_whitespace()) {
                if pos > 0 {
                    end = i + pos;
                }
            }
        }
        let mut piece_end = end;
        while piece_end > i && chars[piece_end - 1].is_whitespace() {
            piece_end -= 1;
        }
        if piece_end == i {
            piece_end = usize::min(chars.len(), i + 1);
        }
        let piece: String = chars[i..piece_end].iter().collect();
        out.push(TextChunk {
            heading: block.heading.clone(),
            start_char: block.start_char + i,
            end_char: block.start_char + piece_end,
            est_tokens: est_tokens(&piece).max(1),
            text: piece,
        });
        i = end;
    }
}

/// Chunk `text` deterministically: structure-aware blocks packed
/// into token-estimate windows of at most `max_est_tokens`
/// (0 falls back to 512). Pure function of the input text —
/// same text, same chunks, byte-identical.
pub fn chunk_text(text: &str, max_est_tokens: usize) -> Vec<TextChunk> {
    let max_tokens = if max_est_tokens == 0 {
        512
    } else {
        max_est_tokens as u64
    };
    let mut out: Vec<TextChunk> = Vec::new();
    let mut pending: Vec<Block> = Vec::new();
    let mut pending_tokens: u64 = 0;
    // Packed chunk text is the exact source slice [start, end), so
    // the span invariant (end - start == text chars) holds by
    // construction regardless of the original separator widths.
    let source_chars: Vec<char> = text.chars().collect();
    let flush_pending = |pending: &mut Vec<Block>, out: &mut Vec<TextChunk>| {
        if pending.is_empty() {
            return;
        }
        let first = pending.first().expect("non-empty");
        let last = pending.last().expect("non-empty");
        let joined: String = source_chars[first.start_char..last.end_char]
            .iter()
            .collect();
        out.push(TextChunk {
            heading: first.heading.clone(),
            start_char: first.start_char,
            end_char: last.end_char,
            est_tokens: est_tokens(&joined),
            text: joined,
        });
        pending.clear();
    };
    for block in blocks(text) {
        let block_tokens = est_tokens(&block.text);
        if block_tokens > max_tokens {
            flush_pending(&mut pending, &mut out);
            pending_tokens = 0;
            split_block(block, max_tokens, &mut out);
            continue;
        }
        if !pending.is_empty() && pending_tokens + block_tokens > max_tokens {
            flush_pending(&mut pending, &mut out);
            pending_tokens = 0;
        }
        pending_tokens += block_tokens;
        pending.push(block);
    }
    flush_pending(&mut pending, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# Alpha\nFirst paragraph about red apples.\n\nSecond paragraph about green pears.\n\n# Beta\nThird paragraph about blue plums and red apples again.\n";

    #[test]
    fn chunking_is_deterministic_and_double_run_equal() {
        let first = chunk_text(SAMPLE, 24);
        let second = chunk_text(SAMPLE, 24);
        assert_eq!(first, second);
        assert!(!first.is_empty());
    }

    #[test]
    fn chunk_spans_are_consistent_with_source() {
        for chunk in chunk_text(SAMPLE, 24) {
            assert!(chunk.end_char >= chunk.start_char, "{chunk:?}");
            assert_eq!(
                chunk.end_char - chunk.start_char,
                chunk.text.chars().count(),
                "span invariant violated: {chunk:?}"
            );
        }
    }

    #[test]
    fn headings_govern_following_chunks() {
        let chunks = chunk_text(SAMPLE, 512);
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].heading.as_deref(), Some("Alpha"));
        let small = chunk_text(SAMPLE, 10);
        let beta = small
            .iter()
            .find(|c| c.text.contains("Beta"))
            .expect("heading block chunk");
        assert_eq!(beta.heading.as_deref(), Some("Beta"));
        let after = small
            .iter()
            .find(|c| c.text.contains("blue plums"))
            .expect("beta paragraph chunk");
        assert_eq!(after.heading.as_deref(), Some("Beta"));
    }

    #[test]
    fn oversized_paragraph_splits_at_whitespace() {
        let big = "word ".repeat(400);
        let chunks = chunk_text(&big, 40);
        assert!(chunks.len() > 1, "expected splits, got {chunks:?}");
        for chunk in &chunks {
            assert!(chunk.est_tokens <= 40, "{chunk:?}");
        }
        // Concatenated pieces reproduce the words (whitespace
        // joins normalised away by the split rule).
        let joined = chunks
            .iter()
            .map(|c| c.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(joined.split_whitespace().count(), 400);
    }

    #[test]
    fn empty_and_blank_text_chunk_to_nothing() {
        assert!(chunk_text("", 512).is_empty());
        assert!(chunk_text("\n\n  \n", 512).is_empty());
    }
}
