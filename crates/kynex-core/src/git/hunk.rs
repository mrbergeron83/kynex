//! Contiguous change blocks inside a diff and compact hunk extraction for the
//! viewer's "Changes" vs "Full" toggle.

use std::ops::Range;

use super::diff::{DiffLine, FileDiff, Hunk, LineKind};

/// What kind of edit a contiguous change block represents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Removed,
    Modified,
}

/// One contiguous run of added and/or removed lines inside a [`Hunk`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeBlock {
    /// Line indices `start..end` within the parent `Hunk::lines`.
    pub lines: Range<usize>,
    pub kind: ChangeKind,
    pub added: usize,
    pub removed: usize,
}

/// Finds every contiguous run of `Added` / `Removed` lines in `lines`.
/// A trailing `\ No newline at end of file` line attached to a change stays inside the block.
pub fn extract_change_blocks(lines: &[DiffLine]) -> Vec<ChangeBlock> {
    let is_change = |l: &DiffLine| matches!(l.kind, LineKind::Added | LineKind::Removed);
    let mut blocks = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if !is_change(&lines[i]) {
            i += 1;
            continue;
        }
        let start = i;
        let mut added = 0;
        let mut removed = 0;
        while i < lines.len() {
            match lines[i].kind {
                LineKind::Added => {
                    added += 1;
                    i += 1;
                }
                LineKind::Removed => {
                    removed += 1;
                    i += 1;
                }
                LineKind::NoNewline => {
                    i += 1;
                    if i < lines.len() && !is_change(&lines[i]) {
                        break;
                    }
                }
                LineKind::Context => break,
            }
        }
        let end = i;
        let kind = match (added > 0, removed > 0) {
            (true, true) => ChangeKind::Modified,
            (true, false) => ChangeKind::Added,
            (false, true) => ChangeKind::Removed,
            (false, false) => continue,
        };
        blocks.push(ChangeBlock { lines: start..end, kind, added, removed });
    }
    blocks
}

/// Converts a whole-file [`FileDiff`] into a compact hunk-only diff keeping `context`
/// unchanged lines around each change block (like `git diff -U3`), merging hunks whose
/// context windows touch or overlap.
pub fn compact_diff(diff: &FileDiff, context: usize) -> FileDiff {
    if diff.binary || diff.hunks.is_empty() {
        return diff.clone();
    }
    let mut out = FileDiff {
        path: diff.path.clone(),
        old_path: diff.old_path.clone(),
        new_file: diff.new_file,
        deleted: diff.deleted,
        binary: diff.binary,
        hunks: Vec::new(),
        added: diff.added,
        removed: diff.removed,
    };

    for hunk in &diff.hunks {
        let blocks = extract_change_blocks(&hunk.lines);
        if blocks.is_empty() {
            continue;
        }
        let n = hunk.lines.len();
        let mut windows: Vec<Range<usize>> = Vec::new();
        for b in &blocks {
            let start = b.lines.start.saturating_sub(context);
            let end = (b.lines.end + context).min(n);
            if let Some(last) = windows.last_mut()
                && start <= last.end
            {
                last.end = last.end.max(end);
            } else {
                windows.push(start..end);
            }
        }
        for w in windows {
            let lines = hunk.lines[w.clone()].to_vec();
            let old_count = lines.iter().filter(|l| matches!(l.kind, LineKind::Context | LineKind::Removed)).count();
            let new_count = lines.iter().filter(|l| matches!(l.kind, LineKind::Context | LineKind::Added)).count();
            let old_start = if old_count == 0 {
                hunk.lines[..w.start].iter().rev().find_map(|l| l.old).unwrap_or(0)
            } else {
                lines.iter().find_map(|l| l.old).unwrap_or(1)
            };
            let new_start = if new_count == 0 {
                hunk.lines[..w.start].iter().rev().find_map(|l| l.new).unwrap_or(0)
            } else {
                lines.iter().find_map(|l| l.new).unwrap_or(1)
            };
            let header = format!("@@ -{old_start},{old_count} +{new_start},{new_count} @@");
            out.hunks.push(Hunk { header, lines });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::diff::parse;

    #[test]
    fn extracts_blocks_and_compacts_whole_file_diff() {
        let raw = "\
diff --git a/a.rs b/a.rs
--- a/a.rs
+++ b/a.rs
@@ -1,12 +1,12 @@
 l1
-l2
+L2
 l3
 l4
 l5
 l6
 l7
 l8
 l9
 l10
-l11
+L11
 l12
";
        let diff = &parse(raw)[0];
        let blocks = extract_change_blocks(&diff.hunks[0].lines);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].kind, ChangeKind::Modified);
        assert_eq!((blocks[0].added, blocks[0].removed), (1, 1));
        assert_eq!(blocks[1].kind, ChangeKind::Modified);

        let compact = compact_diff(diff, 2);
        assert_eq!(compact.hunks.len(), 2);
        assert_eq!(compact.hunks[0].header, "@@ -1,4 +1,4 @@");
        assert_eq!(compact.hunks[1].header, "@@ -9,4 +9,4 @@");
    }
}
