use crate::github::GithubEventKind;
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

cockpit_core::text_enum!(
    /// What to do with scheduled runs that came due while the Mac was asleep or cockpit was not running.
    Missed { Skip, RunOnce, RunAll }
);
cockpit_core::text_enum!(Day { Mon, Tue, Wed, Thu, Fri, Sat, Sun });

impl Day {
    pub const ALL: [Day; 7] = [Day::Mon, Day::Tue, Day::Wed, Day::Thu, Day::Fri, Day::Sat, Day::Sun];

    pub fn of(weekday: chrono::Weekday) -> Day {
        Day::ALL[weekday.num_days_from_monday() as usize]
    }
}

/// The scheduler ticks about every 30 s, so shorter intervals cannot be honoured.
pub const MIN_EVERY_SECONDS: u32 = 30;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Trigger {
    Every { seconds: u32 },
    /// Local wall-clock time on the given days.
    At { hour: u32, minute: u32, days: Vec<Day> },
    /// Fires on `github_events` rows of any of `kinds`, once per issue or pull request they arrive on.
    /// `repos` entries are `owner/name` or `owner/*`; empty means any. `label` narrows `label_added`.
    Github { kinds: Vec<GithubEventKind>, repos: Vec<String>, label: Option<String> },
    Manual,
    /// A scheduled check of a connector ("issues in linear matching ..."): a small agent run lists
    /// the items and each one not seen before starts the automation. `scheduled: false` (the
    /// default, a check costs a model run) means it is only checked by hand.
    Connector { connector: String, what: String, matching: String, every_seconds: u32, max_new: u32, include_existing: bool, scheduled: bool },
}

/// Connector checks are never closer together than this.
pub const MIN_CONNECTOR_EVERY_SECONDS: u32 = 300;
/// How often a connector trigger is checked when it is switched on and names no interval.
pub const DEFAULT_CONNECTOR_EVERY_SECONDS: u32 = 900;
/// New items one check may start runs for when the trigger names no `max_new`.
pub const DEFAULT_CONNECTOR_MAX_NEW: u32 = 3;

/// The YAML mapping form of a trigger.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTrigger {
    every: Option<serde_yaml_ng::Value>,
    at: Option<serde_yaml_ng::Value>,
    days: Option<serde_yaml_ng::Value>,
    github: Option<serde_yaml_ng::Value>,
    repos: Option<Vec<String>>,
    label: Option<String>,
    connector: Option<String>,
    what: Option<String>,
    matching: Option<String>,
    max_new: Option<u32>,
    include_existing: Option<bool>,
    scheduled: Option<bool>,
}

impl RawTrigger {
    /// `{ connector: linear, what: issues, matching: "assigned to me", scheduled: true, every: 15m, max_new: 3 }`.
    fn connector_trigger(self) -> Result<Trigger> {
        let connector = self.connector.unwrap_or_default().trim().to_owned();
        ensure!(!connector.is_empty(), "`connector` names the connector to check");
        ensure!(self.at.is_none() && self.github.is_none() && self.days.is_none() && self.repos.is_none() && self.label.is_none(), "a `connector` trigger takes only: what, matching, scheduled, every, max_new, include_existing");
        let every_seconds = match self.every {
            Some(v) => parse_duration(&v.as_str().map(str::to_owned).unwrap_or_else(|| serde_yaml_ng::to_string(&v).unwrap_or_default().trim().to_owned()))?,
            None => DEFAULT_CONNECTOR_EVERY_SECONDS,
        };
        ensure!(every_seconds >= MIN_CONNECTOR_EVERY_SECONDS, "a connector is checked at most every {MIN_CONNECTOR_EVERY_SECONDS}s (each check is a model run)");
        let max_new = self.max_new.unwrap_or(DEFAULT_CONNECTOR_MAX_NEW);
        ensure!((1..=20).contains(&max_new), "`max_new` must be between 1 and 20");
        Ok(Trigger::Connector {
            connector,
            what: self.what.map(|w| w.trim().to_owned()).filter(|w| !w.is_empty()).unwrap_or_else(|| "items".to_owned()),
            matching: self.matching.unwrap_or_default().trim().to_owned(),
            every_seconds,
            max_new,
            include_existing: self.include_existing.unwrap_or(false),
            scheduled: self.scheduled.unwrap_or(false),
        })
    }
}

/// `90s`, `5m`, `2h`, `1d` → seconds.
pub fn parse_duration(text: &str) -> Result<u32> {
    let text = text.trim();
    let split = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    let (digits, unit) = text.split_at(split);
    let n: u32 = digits.parse().with_context(|| format!("`{text}` is not a duration; use e.g. 30s, 5m, 2h, 1d"))?;
    let scale = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        _ => bail!("`{text}` is not a duration; use e.g. 30s, 5m, 2h, 1d"),
    };
    n.checked_mul(scale).with_context(|| format!("duration `{text}` is too large"))
}

fn parse_days(value: Option<&serde_yaml_ng::Value>) -> Result<Vec<Day>> {
    use serde_yaml_ng::Value;
    let day = |name: &str| name.parse::<Day>().map_err(|_| anyhow::anyhow!("unknown day `{name}`; use mon, tue, wed, thu, fri, sat, sun"));
    let days = match value {
        None => Day::ALL.to_vec(),
        Some(Value::String(word)) => match word.as_str() {
            "daily" => Day::ALL.to_vec(),
            "weekdays" => Day::ALL[..5].to_vec(),
            "weekends" => Day::ALL[5..].to_vec(),
            one => vec![day(one).context("`days` must be daily, weekdays, weekends, or a list like [mon, wed]")?],
        },
        Some(Value::Sequence(list)) => list.iter().map(|v| day(v.as_str().unwrap_or("?"))).collect::<Result<Vec<_>>>()?,
        Some(_) => bail!("`days` must be daily, weekdays, weekends, or a list like [mon, wed]"),
    };
    ensure!(!days.is_empty(), "`days` is empty");
    Ok(days)
}

impl Trigger {
    /// Parses `manual`, `{ every: 5m }`, `{ at: "09:00", days: weekdays }`, `{ github: ci_failed, repos: [o/n] }`
    /// or `{ github: [pr_review, pr_review_comment] }`.
    pub fn from_yaml(value: &serde_yaml_ng::Value) -> Result<Trigger> {
        if let Some(word) = value.as_str() {
            ensure!(word == "manual", "trigger `{word}` is not known; use manual, or a mapping with every, at or github");
            return Ok(Trigger::Manual);
        }
        ensure!(value.is_mapping(), "trigger must be `manual` or a mapping with one of: every, at, github");
        let raw: RawTrigger = serde_yaml_ng::from_value(value.clone()).context("trigger")?;
        if raw.connector.is_some() {
            return raw.connector_trigger();
        }
        let chosen = [raw.every.is_some(), raw.at.is_some(), raw.github.is_some()].iter().filter(|set| **set).count();
        ensure!(chosen == 1, "trigger needs exactly one of: every, at, github (found {chosen})");
        ensure!(raw.days.is_none() || raw.at.is_some(), "`days` only applies to an `at` trigger");
        ensure!(raw.repos.is_none() || raw.github.is_some(), "`repos` only applies to a `github` trigger");
        // YAML reads a bare `5` or `9` as a number; say what is wanted instead of a type error.
        let word = |v: serde_yaml_ng::Value| v.as_str().map(str::to_owned).unwrap_or_else(|| serde_yaml_ng::to_string(&v).unwrap_or_default().trim().to_owned());
        if let Some(every) = raw.every.map(word) {
            let seconds = parse_duration(&every)?;
            ensure!(seconds >= MIN_EVERY_SECONDS, "`every: {every}` is shorter than the {MIN_EVERY_SECONDS}s scheduler tick");
            return Ok(Trigger::Every { seconds });
        }
        if let Some(at) = raw.at.map(word) {
            let time = chrono::NaiveTime::parse_from_str(&at, "%H:%M").map_err(|_| anyhow::anyhow!("`at: {at}` must be a 24-hour time like \"09:00\""))?;
            use chrono::Timelike;
            return Ok(Trigger::At { hour: time.hour(), minute: time.minute(), days: parse_days(raw.days.as_ref())? });
        }
        ensure!(raw.label.is_none() || raw.github.is_some(), "`label` only applies to a `github` trigger");
        let names: Vec<String> = match raw.github.expect("one of three is set") {
            serde_yaml_ng::Value::Sequence(list) => list.into_iter().map(word).collect(),
            one => vec![word(one)],
        };
        ensure!(!names.is_empty(), "`github` names no event");
        let mut kinds = vec![];
        for name in names {
            let kind: GithubEventKind = name.parse().map_err(|_| {
                anyhow::anyhow!("github event `{name}` is not known; use pr_opened, pr_review_comment, issue_comment, pr_review, bot_review, ci_completed, ci_failed, review_requested, issue_assigned or label_added")
            })?;
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
        ensure!(raw.label.is_none() || kinds.contains(&GithubEventKind::LabelAdded), "`label` needs the `label_added` event");
        let repos = raw.repos.unwrap_or_default();
        for repo in &repos {
            let parts: Vec<&str> = repo.split('/').collect();
            ensure!(parts.len() == 2 && !parts[0].is_empty() && !parts[0].contains('*') && (parts[1] == "*" || (!parts[1].is_empty() && !parts[1].contains('*'))), "repo filter `{repo}` must be owner/name or owner/*");
        }
        Ok(Trigger::Github { kinds, repos, label: raw.label })
    }

    /// The mapping this trigger is written as in a workflow file (one line, flow style).
    pub fn to_yaml(&self) -> String {
        match self {
            Trigger::Manual => "manual".to_owned(),
            Trigger::Connector { connector, what, matching, every_seconds, max_new, include_existing, scheduled } => format!(
                "{{ connector: \"{connector}\", what: \"{what}\", matching: \"{}\", scheduled: {scheduled}, every: {every_seconds}s, max_new: {max_new}, include_existing: {include_existing} }}",
                matching.replace('\\', "").replace('"', "'")
            ),
            Trigger::Every { seconds } => format!("{{ every: {seconds}s }}"),
            Trigger::At { hour, minute, days } => format!("{{ at: \"{hour:02}:{minute:02}\", days: [{}] }}", days.iter().map(Day::to_string).collect::<Vec<_>>().join(", ")),
            Trigger::Github { kinds, repos, label } => {
                let mut parts = vec![format!("github: [{}]", kinds.iter().map(GithubEventKind::to_string).collect::<Vec<_>>().join(", "))];
                if !repos.is_empty() {
                    parts.push(format!("repos: [{}]", repos.iter().map(|r| format!("\"{r}\"")).collect::<Vec<_>>().join(", ")));
                }
                if let Some(label) = label {
                    parts.push(format!("label: \"{label}\""));
                }
                format!("{{ {} }}", parts.join(", "))
            }
        }
    }

    pub fn matches_repo(filters: &[String], repo: &str) -> bool {
        filters.is_empty() || filters.iter().any(|f| f == repo || f.strip_suffix("/*").is_some_and(|owner| repo.split('/').next() == Some(owner)))
    }
}

/// What the scheduler needs to know about a workflow.
#[derive(Debug, Clone, PartialEq)]
pub struct Schedule {
    pub name: String,
    pub trigger: Trigger,
    pub missed: Missed,
    /// The run is a headless agent session, so it counts against the concurrent cap.
    pub agent: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DueReason {
    /// `at` is the occurrence (RFC3339 UTC) this run stands for.
    Scheduled { at: String },
    Github { event_id: i64 },
    Manual,
    /// A connector check found this item for the first time.
    Connector { connector: String, item_id: String, title: String, url: Option<String> },
}

/// One run the caller should start now.
#[derive(Debug, Clone, PartialEq)]
pub struct Due {
    pub workflow: String,
    /// The issue or pull request the run is about (work item id, else `owner/name#n`); empty for none.
    pub scope: String,
    pub reason: DueReason,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowState {
    pub name: String,
    pub next_run: Option<String>,
    pub event_cursor: i64,
    pub trigger_sig: Option<String>,
    /// A run that holds one of this workflow's locks, if any.
    pub running_run_id: Option<String>,
    /// Failed runs in a row; any success resets it.
    pub consecutive_failures: u32,
    /// Why the automation paused itself. `None`: not paused.
    pub paused_reason: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trigger(yaml: &str) -> Result<Trigger> {
        Trigger::from_yaml(&serde_yaml_ng::from_str(yaml).unwrap())
    }

    #[test]
    fn parses_triggers() {
        assert_eq!(trigger("{ every: 5m }").unwrap(), Trigger::Every { seconds: 300 });
        assert_eq!(trigger("manual").unwrap(), Trigger::Manual);
        assert_eq!(trigger("{ at: \"09:00\", days: weekdays }").unwrap(), Trigger::At { hour: 9, minute: 0, days: Day::ALL[..5].to_vec() });
        assert_eq!(trigger("{ at: \"17:30\", days: [fri, sun] }").unwrap(), Trigger::At { hour: 17, minute: 30, days: vec![Day::Fri, Day::Sun] });
        assert_eq!(trigger("{ at: \"00:05\" }").unwrap(), Trigger::At { hour: 0, minute: 5, days: Day::ALL.to_vec() });
        assert_eq!(trigger("{ github: pr_review_comment, repos: [acme/*, o/n] }").unwrap(), Trigger::Github { kinds: vec![GithubEventKind::PrReviewComment], repos: vec!["acme/*".into(), "o/n".into()], label: None });
        let many = trigger("{ github: [pr_review, label_added, pr_review], label: agent }").unwrap();
        assert_eq!(many, Trigger::Github { kinds: vec![GithubEventKind::PrReview, GithubEventKind::LabelAdded], repos: vec![], label: Some("agent".into()) });
        // What the switch writes back reads the same.
        for t in [many, trigger("{ at: \"09:05\", days: weekdays }").unwrap(), trigger("{ every: 5m }").unwrap(), trigger("{ github: ci_failed, repos: [o/n] }").unwrap(), Trigger::Manual] {
            assert_eq!(trigger(&t.to_yaml()).unwrap(), t);
        }
    }

    #[test]
    fn rejects_bad_triggers_clearly() {
        let err = |yaml: &str| format!("{:#}", trigger(yaml).unwrap_err());
        assert!(err("{ every: 5m, at: \"09:00\" }").contains("exactly one"));
        assert!(err("{}").contains("exactly one"));
        assert!(err("{ every: 5 }").contains("not a duration"));
        assert!(err("{ every: 5s }").contains("shorter than"));
        assert!(err("{ at: \"9am\" }").contains("24-hour"));
        assert!(err("{ at: \"09:00\", days: [funday] }").contains("unknown day `funday`"));
        assert!(err("{ every: 5m, days: weekdays }").contains("only applies"));
        assert!(err("{ github: push }").contains("not known"));
        assert!(err("{ github: ci_failed, label: agent }").contains("label_added"));
        assert!(err("{ github: ci_failed, repos: [\"*/x\"] }").contains("owner/name or owner/*"));
        assert!(err("{ evry: 5m }").contains("evry"));
        assert!(err("hourly").contains("not known"));
        assert!(Trigger::matches_repo(&["acme/*".into()], "acme/web") && !Trigger::matches_repo(&["acme/*".into()], "other/web") && Trigger::matches_repo(&[], "x/y"));
    }
}
