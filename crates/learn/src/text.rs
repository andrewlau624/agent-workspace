//! Pure text helpers: delta application, unified diffs, word-overlap similarity.
use crate::types::{Delta, Op};
use anyhow::{bail, ensure, Result};
use std::collections::HashSet;

/// Lowercased alphanumeric words (same normalisation as agentmaxx `lessons.py::_norm`).
pub fn words(text: &str) -> HashSet<String> {
    text.to_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_owned).collect()
}

/// Jaccard overlap of two word sets, 0.0 when either is empty.
pub fn overlap(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    a.intersection(b).count() as f64 / a.union(b).count() as f64
}

/// Two texts say the same thing when their word overlap passes this (lessons.py uses the same cut).
pub const SAME_RULE: f64 = 0.6;

/// Same rule: high word overlap, and not the opposite instruction ("always X" / "never X").
pub fn similar(a: &str, b: &str) -> bool {
    overlap(&words(a), &words(b)) > SAME_RULE && !conflicts(a, b)
}

// "no" is left out: it opens most corrections ("no, use X") without negating the instruction.
const NEGATIONS: [&str; 8] = ["never", "don", "dont", "not", "avoid", "stop", "without", "cannot"];
const FILLER: [&str; 14] = ["always", "use", "do", "the", "a", "an", "to", "in", "of", "for", "and", "or", "t", "prefer"];

/// True when two rules are about the same thing but one forbids what the other asks for.
pub fn conflicts(a: &str, b: &str) -> bool {
    let (wa, wb) = (words(a), words(b));
    let negative = |w: &HashSet<String>| NEGATIONS.iter().any(|n| w.contains(*n));
    let content = |w: &HashSet<String>| -> HashSet<String> {
        w.iter().filter(|x| !NEGATIONS.contains(&x.as_str()) && !FILLER.contains(&x.as_str())).cloned().collect()
    };
    negative(&wa) != negative(&wb) && overlap(&content(&wa), &content(&wb)) >= SAME_RULE
}

/// `fix-the-thing` style name from the first few words.
pub fn slug(text: &str) -> String {
    let lower = text.to_lowercase();
    let parts: Vec<&str> = lower.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).take(5).collect();
    if parts.is_empty() { "rule".to_owned() } else { parts.join("-") }
}

fn heading(line: &str) -> Option<&str> {
    line.starts_with('#').then(|| line.trim_start_matches('#').trim())
}

/// Applies one delta op to a file's text and returns the new text. Never rewrites lines it was not
/// asked to touch. Fails when an `old` line is missing or ambiguous (the file moved on).
pub fn apply_delta(text: &str, op: Op, delta: &Delta) -> Result<String> {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    match op {
        Op::Add => {
            ensure!(delta.old.is_empty() && !delta.new.is_empty(), "add needs new lines and no old lines");
            match &delta.section {
                None => lines.extend(delta.new.iter().cloned()),
                Some(section) => match lines.iter().position(|l| heading(l) == Some(section.as_str())) {
                    Some(start) => {
                        let mut end = lines[start + 1..].iter().position(|l| heading(l).is_some()).map_or(lines.len(), |i| start + 1 + i);
                        while end > start + 1 && lines[end - 1].trim().is_empty() {
                            end -= 1;
                        }
                        let mut block = delta.new.clone();
                        if end == start + 1 {
                            block.insert(0, String::new());
                        }
                        lines.splice(end..end, block);
                    }
                    None => {
                        if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                            lines.push(String::new());
                        }
                        lines.push(format!("## {section}"));
                        lines.push(String::new());
                        lines.extend(delta.new.iter().cloned());
                    }
                },
            }
        }
        Op::Edit | Op::Merge | Op::Delete => {
            ensure!(!delta.old.is_empty(), "{op} needs the old lines");
            ensure!(matches!(op, Op::Delete) == delta.new.is_empty(), "{op}: delete takes no new lines; edit and merge need them");
            if matches!(op, Op::Merge) {
                ensure!(delta.old.len() >= 2, "merge needs at least two old lines");
            }
            let mut at = Vec::new();
            for old in &delta.old {
                let hits: Vec<usize> = lines.iter().enumerate().filter(|(_, l)| *l == old).map(|(i, _)| i).collect();
                match hits.len() {
                    1 => at.push(hits[0]),
                    0 => bail!("line to {op} is no longer in the file: {old}"),
                    n => bail!("line to {op} occurs {n} times, cannot tell which: {old}"),
                }
            }
            let first = *at.iter().min().expect("old is not empty");
            at.sort_unstable_by(|a, b| b.cmp(a));
            for i in at {
                lines.remove(i);
            }
            lines.splice(first..first, delta.new.iter().cloned());
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    Ok(out)
}

/// Unified diff between two versions of `path`.
pub fn unified_diff(path: &str, before: &str, after: &str) -> String {
    similar::TextDiff::from_lines(before, after).unified_diff().context_radius(2).header(&format!("a/{}", path.trim_start_matches('/')), &format!("b/{}", path.trim_start_matches('/'))).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(section: Option<&str>, old: &[&str], new: &[&str]) -> Delta {
        Delta { section: section.map(str::to_owned), old: old.iter().map(|s| s.to_string()).collect(), new: new.iter().map(|s| s.to_string()).collect() }
    }

    const DOC: &str = "# P\n\n## Code\n\n- a\n- b\n\n## Explanations\n";

    #[test]
    fn add_lands_at_the_end_of_its_section() {
        assert_eq!(apply_delta(DOC, Op::Add, &d(Some("Code"), &[], &["- c"])).unwrap(), "# P\n\n## Code\n\n- a\n- b\n- c\n\n## Explanations\n");
        assert_eq!(apply_delta(DOC, Op::Add, &d(Some("Explanations"), &[], &["- x"])).unwrap(), "# P\n\n## Code\n\n- a\n- b\n\n## Explanations\n\n- x\n");
        assert!(apply_delta(DOC, Op::Add, &d(Some("New"), &[], &["- n"])).unwrap().ends_with("## Explanations\n\n## New\n\n- n\n"));
    }

    #[test]
    fn edit_merge_delete_touch_only_named_lines() {
        assert_eq!(apply_delta(DOC, Op::Edit, &d(None, &["- a"], &["- A"])).unwrap(), DOC.replace("- a", "- A"));
        assert_eq!(apply_delta(DOC, Op::Merge, &d(None, &["- a", "- b"], &["- ab"])).unwrap(), "# P\n\n## Code\n\n- ab\n\n## Explanations\n");
        assert_eq!(apply_delta(DOC, Op::Delete, &d(None, &["- b"], &[])).unwrap(), "# P\n\n## Code\n\n- a\n\n## Explanations\n");
    }

    #[test]
    fn missing_or_ambiguous_old_line_fails() {
        assert!(apply_delta(DOC, Op::Delete, &d(None, &["- zz"], &[])).is_err());
        assert!(apply_delta("- a\n- a\n", Op::Delete, &d(None, &["- a"], &[])).is_err());
    }

    #[test]
    fn similarity_and_conflict() {
        assert!(similar("no, use pnpm not npm", "Use pnpm, not npm"));
        assert!(!similar("Use pnpm, not npm", "Keep functions under 40 lines"));
        assert!(conflicts("Always use tabs for indentation", "Never use tabs for indentation"));
        assert!(!conflicts("Always use tabs for indentation", "Always use pnpm"));
        assert!(!similar("Always use tabs for indentation", "Never use tabs for indentation"));
        assert!(unified_diff("f", "a\n", "a\nb\n").contains("+b"));
    }
}
