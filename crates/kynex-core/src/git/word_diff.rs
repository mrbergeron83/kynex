//! Word-level (intra-line) diffs for modified blocks, modeled on Zed's
//! `imara-diff` Histogram word diff. Runs on rendered line strings so the
//! returned byte ranges line up directly with styled text runs.

use std::ops::Range;

use imara_diff::{Algorithm, Diff, InternedInput};

use super::LineKind;

/// Skip word diffing on large replaced blocks: noisy visually and costly on generated files.
const MAX_WORD_DIFF_LINES: usize = 12;
const MAX_WORD_DIFF_BYTES: usize = 2048;

/// Byte highlight ranges for each line in a slice of lines.
pub type LineRanges = Vec<Vec<Range<usize>>>;

/// Computes word-diff highlight byte ranges for each line in a hunk.
///
/// Any contiguous run of [`LineKind::Removed`] lines immediately followed by
/// [`LineKind::Added`] lines is diffed at the word level with `imara-diff`
/// (Histogram). Pure additions, pure deletions, context lines, and blocks over
/// the size limits receive empty ranges.
pub fn compute_hunk_word_diffs(lines: &[(LineKind, &str)]) -> Vec<Vec<Range<usize>>> {
    let mut out = vec![Vec::new(); lines.len()];
    let mut i = 0;
    while i < lines.len() {
        if lines[i].0 != LineKind::Removed {
            i += 1;
            continue;
        }
        let del_start = i;
        while i < lines.len() && lines[i].0 == LineKind::Removed {
            i += 1;
        }
        let del_end = i;
        let add_start = i;
        while i < lines.len() && lines[i].0 == LineKind::Added {
            i += 1;
        }
        let add_end = i;
        if add_start == add_end {
            continue;
        }
        let old_slice: Vec<&str> = lines[del_start..del_end].iter().map(|(_, s)| *s).collect();
        let new_slice: Vec<&str> = lines[add_start..add_end].iter().map(|(_, s)| *s).collect();
        let (old_ranges, new_ranges) = diff_block(&old_slice, &new_slice);
        for (slot, ranges) in out[del_start..del_end].iter_mut().zip(old_ranges) {
            *slot = ranges;
        }
        for (slot, ranges) in out[add_start..add_end].iter_mut().zip(new_ranges) {
            *slot = ranges;
        }
    }
    out
}

/// Computes per-line changed byte ranges between a removed block and an added block.
pub fn diff_block(old_lines: &[&str], new_lines: &[&str]) -> (LineRanges, LineRanges) {
    let empty = || (vec![Vec::new(); old_lines.len()], vec![Vec::new(); new_lines.len()]);
    if old_lines.is_empty()
        || new_lines.is_empty()
        || old_lines.len() > MAX_WORD_DIFF_LINES
        || new_lines.len() > MAX_WORD_DIFF_LINES
    {
        return empty();
    }
    let old_bytes: usize = old_lines.iter().map(|l| l.len()).sum();
    let new_bytes: usize = new_lines.iter().map(|l| l.len()).sum();
    if old_bytes > MAX_WORD_DIFF_BYTES || new_bytes > MAX_WORD_DIFF_BYTES || (old_bytes == 0 && new_bytes == 0) {
        return empty();
    }

    let (old_joined, old_spans) = join_lines(old_lines);
    let (new_joined, new_spans) = join_lines(new_lines);

    let old_tokens: Vec<&str> = tokenize_words(&old_joined).collect();
    let new_tokens: Vec<&str> = tokenize_words(&new_joined).collect();

    let mut input: InternedInput<&str> = InternedInput::default();
    input.update_before(old_tokens.iter().copied());
    input.update_after(new_tokens.iter().copied());

    let diff = Diff::compute(Algorithm::Histogram, &input);

    // If nothing meaningful is shared between the two blocks, skip word highlights
    // so a complete rewrite stays calm instead of double-tinting every character.
    let mut has_shared_content = false;
    let mut old_cursor = 0u32;
    let mut old_ranges: Vec<Range<usize>> = Vec::new();
    let mut new_ranges: Vec<Range<usize>> = Vec::new();

    let old_offsets = token_offsets(&old_tokens);
    let new_offsets = token_offsets(&new_tokens);

    for hunk in diff.hunks() {
        for &tok in &old_tokens[old_cursor as usize..hunk.before.start as usize] {
            if !tok.chars().all(char::is_whitespace) {
                has_shared_content = true;
                break;
            }
        }
        old_cursor = hunk.before.end;

        if hunk.before.start < hunk.before.end {
            let start = old_offsets[hunk.before.start as usize];
            let end = old_offsets[hunk.before.end as usize];
            push_merged(&mut old_ranges, start..end);
        }
        if hunk.after.start < hunk.after.end {
            let start = new_offsets[hunk.after.start as usize];
            let end = new_offsets[hunk.after.end as usize];
            push_merged(&mut new_ranges, start..end);
        }
    }
    if !has_shared_content {
        for &tok in &old_tokens[old_cursor as usize..] {
            if !tok.chars().all(char::is_whitespace) {
                has_shared_content = true;
                break;
            }
        }
    }
    if !has_shared_content {
        return empty();
    }

    (project_to_lines(old_lines, &old_spans, &old_ranges), project_to_lines(new_lines, &new_spans, &new_ranges))
}

/// Merges sorted, non-overlapping syntax `tokens` with sorted, non-overlapping
/// word-diff `highlights` into sorted, non-overlapping `(range, token, highlighted)`
/// runs within `0..len`. Segments with neither a token nor a highlight are omitted.
pub fn merge_spans<T: Copy>(
    tokens: &[(Range<usize>, T)],
    highlights: &[Range<usize>],
    len: usize,
) -> Vec<(Range<usize>, Option<T>, bool)> {
    if highlights.is_empty() {
        return tokens
            .iter()
            .filter_map(|(r, t)| {
                let s = r.start.min(len);
                let e = r.end.min(len);
                (s < e).then_some((s..e, Some(*t), false))
            })
            .collect();
    }
    if tokens.is_empty() {
        return highlights
            .iter()
            .filter_map(|r| {
                let s = r.start.min(len);
                let e = r.end.min(len);
                (s < e).then_some((s..e, None, true))
            })
            .collect();
    }

    let mut cuts = Vec::with_capacity((tokens.len() + highlights.len()) * 2);
    for (r, _) in tokens {
        cuts.push(r.start.min(len));
        cuts.push(r.end.min(len));
    }
    for r in highlights {
        cuts.push(r.start.min(len));
        cuts.push(r.end.min(len));
    }
    cuts.sort_unstable();
    cuts.dedup();

    let mut out = Vec::with_capacity(cuts.len());
    let mut ti = 0;
    let mut hi = 0;
    for pair in cuts.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a >= b {
            continue;
        }
        while ti < tokens.len() && tokens[ti].0.end <= a {
            ti += 1;
        }
        while hi < highlights.len() && highlights[hi].end <= a {
            hi += 1;
        }
        let tok = tokens.get(ti).filter(|(r, _)| r.start <= a && r.end >= b).map(|(_, t)| *t);
        let hl = highlights.get(hi).is_some_and(|r| r.start <= a && r.end >= b);
        if tok.is_some() || hl {
            out.push((a..b, tok, hl));
        }
    }
    out
}

/// Joins lines with `\n` and records each line's byte range in the joined string.
fn join_lines(lines: &[&str]) -> (String, Vec<Range<usize>>) {
    let cap: usize = lines.iter().map(|l| l.len() + 1).sum();
    let mut joined = String::with_capacity(cap);
    let mut spans = Vec::with_capacity(lines.len());
    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 {
            joined.push('\n');
        }
        let start = joined.len();
        joined.push_str(line);
        spans.push(start..joined.len());
    }
    (joined, spans)
}

/// Cumulative byte offsets for `tokens` (length `tokens.len() + 1`).
fn token_offsets(tokens: &[&str]) -> Vec<usize> {
    let mut offsets = Vec::with_capacity(tokens.len() + 1);
    let mut pos = 0;
    offsets.push(0);
    for tok in tokens {
        pos += tok.len();
        offsets.push(pos);
    }
    offsets
}

fn push_merged(ranges: &mut Vec<Range<usize>>, r: Range<usize>) {
    if r.is_empty() {
        return;
    }
    if let Some(last) = ranges.last_mut()
        && last.end >= r.start
    {
        last.end = last.end.max(r.end);
    } else {
        ranges.push(r);
    }
}

/// Projects joined-string byte ranges onto each individual line's byte coordinates.
fn project_to_lines(lines: &[&str], line_spans: &[Range<usize>], ranges: &[Range<usize>]) -> Vec<Vec<Range<usize>>> {
    let mut per_line = vec![Vec::new(); lines.len()];
    for (idx, (line, span)) in lines.iter().zip(line_spans).enumerate() {
        if line.is_empty() {
            continue;
        }
        for r in ranges {
            if r.end <= span.start {
                continue;
            }
            if r.start >= span.end {
                break;
            }
            let s = r.start.max(span.start) - span.start;
            let e = r.end.min(span.end) - span.start;
            if s < e && line.is_char_boundary(s) && line.is_char_boundary(e) {
                push_merged(&mut per_line[idx], s..e);
            }
        }
    }
    per_line
}

/// Splits `text` into word tokens, horizontal whitespace runs, newlines, and
/// individual punctuation characters, preserving every byte in order.
fn tokenize_words(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let mut chars = rest.char_indices();
        let (_, first) = chars.next()?;
        let end = if first == '\n' {
            first.len_utf8()
        } else if is_word(first) {
            chars.find(|&(_, c)| !is_word(c)).map_or(rest.len(), |(i, _)| i)
        } else if first.is_whitespace() {
            chars.find(|&(_, c)| !c.is_whitespace() || c == '\n').map_or(rest.len(), |(i, _)| i)
        } else {
            first.len_utf8()
        };
        let (tok, tail) = rest.split_at(end);
        rest = tail;
        Some(tok)
    })
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_only_changed_words_in_single_line() {
        let lines =
            [(LineKind::Removed, "let count = old_value + 1;"), (LineKind::Added, "let count = new_value + 2;")];
        let diffs = compute_hunk_word_diffs(&lines);
        let old_parts: Vec<&str> = diffs[0].iter().map(|r| &lines[0].1[r.clone()]).collect();
        let new_parts: Vec<&str> = diffs[1].iter().map(|r| &lines[1].1[r.clone()]).collect();
        assert_eq!(old_parts, vec!["old_value", "1"]);
        assert_eq!(new_parts, vec!["new_value", "2"]);
    }

    #[test]
    fn handles_utf8_and_punctuation_cleanly() {
        let lines = [(LineKind::Removed, "print(\"héllo, world!\")"), (LineKind::Added, "print(\"héllo, zed!\")")];
        let diffs = compute_hunk_word_diffs(&lines);
        let old_parts: Vec<&str> = diffs[0].iter().map(|r| &lines[0].1[r.clone()]).collect();
        let new_parts: Vec<&str> = diffs[1].iter().map(|r| &lines[1].1[r.clone()]).collect();
        assert_eq!(old_parts, vec!["world"]);
        assert_eq!(new_parts, vec!["zed"]);
    }

    #[test]
    fn skips_unrelated_full_rewrites_and_pure_additions() {
        let unrelated = [(LineKind::Removed, "alpha"), (LineKind::Added, "omega")];
        let diffs = compute_hunk_word_diffs(&unrelated);
        assert!(diffs[0].is_empty() && diffs[1].is_empty());

        let pure_add = [(LineKind::Context, "a"), (LineKind::Added, "b")];
        let diffs = compute_hunk_word_diffs(&pure_add);
        assert!(diffs.iter().all(Vec::is_empty));
    }

    #[test]
    fn handles_multiline_modified_blocks() {
        let lines = [
            (LineKind::Removed, "fn greet(name: &str) {"),
            (LineKind::Removed, "    println!(\"hi {name}\");"),
            (LineKind::Added, "fn greet(user: &str) {"),
            (LineKind::Added, "    println!(\"hello {user}\");"),
        ];
        let diffs = compute_hunk_word_diffs(&lines);
        assert_eq!(diffs[0].iter().map(|r| &lines[0].1[r.clone()]).collect::<Vec<_>>(), vec!["name"]);
        assert_eq!(diffs[2].iter().map(|r| &lines[2].1[r.clone()]).collect::<Vec<_>>(), vec!["user"]);
        assert_eq!(diffs[1].iter().map(|r| &lines[1].1[r.clone()]).collect::<Vec<_>>(), vec!["hi", "name"]);
        assert_eq!(diffs[3].iter().map(|r| &lines[3].1[r.clone()]).collect::<Vec<_>>(), vec!["hello", "user"]);
    }

    #[test]
    fn merges_syntax_tokens_and_word_highlights_without_overlap() {
        let tokens = vec![(0..3, 1u8), (4..12, 2u8)];
        let highlights = vec![(2..6), (10..15)];
        let merged = merge_spans(&tokens, &highlights, 16);
        assert_eq!(
            merged,
            vec![
                (0..2, Some(1), false),
                (2..3, Some(1), true),
                (3..4, None, true),
                (4..6, Some(2), true),
                (6..10, Some(2), false),
                (10..12, Some(2), true),
                (12..15, None, true),
            ]
        );
        // Strictly sorted and non-overlapping.
        for pair in merged.windows(2) {
            assert!(pair[0].0.end <= pair[1].0.start);
        }
    }
}
