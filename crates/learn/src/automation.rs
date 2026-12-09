//! Automations as a target: a rule learned in a session an automation started goes into that automation's
//! workflow file, as one line in the `Learned corrections` section at the end of its `prompt: |` block. The
//! rest of the file (and of the prompt) is never rewritten. Learn owns neither the runs nor the file format:
//! which automation started a session, and whether a changed file still loads, come from ops through
//! `cockpit_core::automation::Automations` (the app and the CLI hand ops' `WorkflowHost` over).
use crate::text::apply_delta;
use crate::types::{Delta, Op};
use anyhow::{bail, ensure, Context, Result};
use cockpit_core::automation::{AutomationStep, SessionAutomation};
use std::path::Path;

/// The body of the top-level `prompt: |` literal block: lines `start..end` of the file (trailing blank
/// lines left out), each indented by `indent` spaces.
struct PromptBlock {
    start: usize,
    end: usize,
    indent: usize,
}

fn spaces(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

fn prompt_block(lines: &[&str]) -> Result<PromptBlock> {
    let header = lines.iter().position(|l| l.strip_prefix("prompt:").is_some_and(|rest| matches!(rest.trim(), "|" | "|-" | "|+")));
    let header = match header {
        Some(i) => i,
        None if lines.iter().any(|l| l.starts_with("prompt:")) => bail!("its prompt is not a `prompt: |` block, so learned rules have no section to go in; rewrite it as one"),
        None => bail!("it has no `prompt:` (only an agent step has a prompt to learn into)"),
    };
    let start = header + 1;
    let first = lines[start..].iter().find(|l| !l.trim().is_empty()).context("its prompt is empty")?;
    let indent = spaces(first);
    ensure!(indent > 0, "its prompt block has no indented text");
    let mut end = lines[start..].iter().position(|l| !l.trim().is_empty() && spaces(l) < indent).map_or(lines.len(), |i| start + i);
    while end > start && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    Ok(PromptBlock { start, end, indent })
}

/// The prompt's lines without their block indentation (blank lines empty).
fn dedent(lines: &[&str], block: &PromptBlock) -> Vec<String> {
    lines[block.start..block.end].iter().map(|l| l.get(block.indent..).unwrap_or_default().to_owned()).collect()
}

/// The prompt of a workflow file's text, line by line, as delta ops see it.
pub fn prompt_lines(text: &str) -> Result<Vec<String>> {
    let lines: Vec<&str> = text.lines().collect();
    Ok(dedent(&lines, &prompt_block(&lines)?))
}

/// Applies one delta op to the prompt inside a workflow file's text and returns the new file text.
/// Every line outside the prompt block, and every prompt line the op does not name, is kept as it was.
pub fn edit_prompt(text: &str, op: Op, delta: &Delta) -> Result<String> {
    let lines: Vec<&str> = text.lines().collect();
    let block = prompt_block(&lines)?;
    let prompt = apply_delta(&dedent(&lines, &block).join("\n"), op, delta)?;
    let pad = " ".repeat(block.indent);
    let body = prompt.lines().map(|l| if l.is_empty() { String::new() } else { format!("{pad}{l}") });
    let mut out: Vec<String> = lines[..block.start].iter().map(|l| l.to_string()).collect();
    out.extend(body);
    out.extend(lines[block.end..].iter().map(|l| l.to_string()));
    let mut out = out.join("\n");
    out.push('\n');
    Ok(out)
}

/// The workflow file a rule from this automation's session can go in: a `prompt` step whose file has a
/// `prompt: |` block. Anything else is not a target, and the rule is routed as if no automation ran.
pub fn prompt_target(automation: &SessionAutomation) -> Option<&Path> {
    let text = std::fs::read_to_string(&automation.file).ok()?;
    (automation.step == AutomationStep::Prompt && prompt_lines(&text).is_ok()).then_some(automation.file.as_path())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "name: ci-fix\ntrigger:\n  github: ci_failed\nprompt: |\n  Fix the failing check.\n\n  Keep the diff small.\n\nmax_cost: 2\n";

    fn add(rule: &str) -> Delta {
        Delta { section: Some(crate::route::SECTION_AUTOMATION.to_owned()), old: vec![], new: vec![rule.to_owned()] }
    }

    #[test]
    fn a_rule_lands_in_its_own_section_at_the_end_of_the_prompt_block() {
        let once = edit_prompt(FILE, Op::Add, &add("- Run the check locally first")).unwrap();
        assert_eq!(once, "name: ci-fix\ntrigger:\n  github: ci_failed\nprompt: |\n  Fix the failing check.\n\n  Keep the diff small.\n\n  ## Learned corrections\n\n  - Run the check locally first\n\nmax_cost: 2\n");
        let twice = edit_prompt(&once, Op::Add, &add("- Name the check in the summary")).unwrap();
        assert!(twice.contains("  - Run the check locally first\n  - Name the check in the summary\n\nmax_cost: 2\n"), "{twice}");
        let edited = edit_prompt(&twice, Op::Edit, &Delta { section: None, old: vec!["- Run the check locally first".into()], new: vec!["- Run only the failing check locally first".into()] }).unwrap();
        assert!(edited.contains("  - Run only the failing check locally first\n  - Name the check"), "{edited}");
        assert_eq!(prompt_lines(&edited).unwrap()[0], "Fix the failing check.");
        // A line the prompt does not have cannot be taken out.
        assert!(edit_prompt(FILE, Op::Delete, &Delta { section: None, old: vec!["- not there".into()], new: vec![] }).is_err());
    }

    #[test]
    fn only_a_literal_prompt_block_is_a_target() {
        assert!(edit_prompt("name: x\nprompt: \"one line\"\n", Op::Add, &add("- r")).unwrap_err().to_string().contains("not a `prompt: |` block"));
        assert!(edit_prompt("name: x\nrun: make\n", Op::Add, &add("- r")).unwrap_err().to_string().contains("no `prompt:`"));
        // At the end of the file, and with strip chomping.
        assert_eq!(edit_prompt("name: x\nprompt: |-\n    Do it.", Op::Add, &add("- r")).unwrap(), "name: x\nprompt: |-\n    Do it.\n\n    ## Learned corrections\n\n    - r\n");
    }
}
