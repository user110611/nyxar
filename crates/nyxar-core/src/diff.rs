//! Line diffs for showing file edits.

use similar::{ChangeTag, TextDiff};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffKind {
    Context,
    Added,
    Removed,
    /// A `…` line between hunks.
    Gap,
}

#[derive(Debug, Clone)]
pub struct DiffLine {
    pub kind: DiffKind,
    /// Line number in the new file (old file for removed lines).
    pub line_no: Option<usize>,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct DiffSummary {
    pub added: usize,
    pub removed: usize,
    pub lines: Vec<DiffLine>,
}

/// Diffs two texts, keeping `context` unchanged lines around each change.
pub fn diff(old: &str, new: &str, context: usize) -> DiffSummary {
    let d = TextDiff::from_lines(old, new);
    let mut out = DiffSummary::default();
    for (i, group) in d.grouped_ops(context).iter().enumerate() {
        if i > 0 {
            out.lines.push(DiffLine { kind: DiffKind::Gap, line_no: None, text: "…".into() });
        }
        for op in group {
            for change in d.iter_changes(op) {
                let text = change.value().trim_end_matches(['\n', '\r']).to_string();
                let (kind, line_no) = match change.tag() {
                    ChangeTag::Equal => (DiffKind::Context, change.new_index().map(|n| n + 1)),
                    ChangeTag::Insert => {
                        out.added += 1;
                        (DiffKind::Added, change.new_index().map(|n| n + 1))
                    }
                    ChangeTag::Delete => {
                        out.removed += 1;
                        (DiffKind::Removed, change.old_index().map(|n| n + 1))
                    }
                };
                out.lines.push(DiffLine { kind, line_no, text });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_changes() {
        let d = diff("a\nb\nc\n", "a\nB\nc\n", 1);
        assert_eq!(d.added, 1);
        assert_eq!(d.removed, 1);
        assert!(d.lines.iter().any(|l| l.kind == DiffKind::Added && l.text == "B"));
    }
}
