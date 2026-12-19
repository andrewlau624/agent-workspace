use crate::github::GithubEventKind;
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

cockpit_core::text_enum!(
    /// What to do with scheduled runs that came due while the Mac was asleep or cockpit was not running.
    Missed { Skip, RunOnce, RunAll }
);
cockpit_core::text_enum!(
    /// Why an automation paused itself: what decides whether the pause still holds.
    PauseKind { FailureStreak, ConnectorChecks }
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

cockpit_core::text_enum!(
    /// How often a recurrence rule repeats (RFC 5545 `FREQ`). Shorter periods are an `every` trigger.
    Freq { Daily, Weekly, Monthly }
);

/// A `BYDAY` entry: a weekday, and in a monthly rule optionally which one of the month (`1MO`: the
/// first Monday, `-1FR`: the last Friday).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WeekdayRule {
    pub nth: Option<i8>,
    pub day: Day,
}

/// A local wall-clock time of day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TimeOfDay {
    pub hour: u32,
    pub minute: u32,
}

/// An automation's `schedule:`: an iCalendar recurrence rule (RFC 5545 `RRULE`, the subset that
/// makes sense for a local automation), read in the Mac's local time. Kept apart from `trigger:`,
/// so an automation can both react to events and run on a calendar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Recurrence {
    /// The rule as normalised text (`FREQ=WEEKLY;INTERVAL=2;BYDAY=MO;BYHOUR=9;BYMINUTE=0`).
    pub rrule: String,
    pub freq: Freq,
    pub interval: u32,
    pub by_day: Vec<WeekdayRule>,
    /// Days of the month; negative counts from the end (`-1`: the last day).
    pub by_month_day: Vec<i8>,
    /// Every time of day it runs, sorted (`BYHOUR` × `BYMINUTE`).
    pub times: Vec<TimeOfDay>,
    /// The first day it may run, and what `INTERVAL` counts from (the rule's `DTSTART`).
    pub start: chrono::NaiveDate,
    /// The last day it may run (`UNTIL`).
    pub until: Option<chrono::NaiveDate>,
    /// The rule in words: "Every 2 weeks on Mon at 09:00".
    pub summary: String,
}

/// What `INTERVAL` counts from when the schedule names no `start`: a Monday, so weekly rules line up.
pub const DEFAULT_RULE_START: (i32, u32, u32) = (2024, 1, 1);
const MAX_INTERVAL: u32 = 99;

/// The YAML mapping form of a schedule: `{ rrule: "FREQ=...", start: 2026-01-05 }`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSchedule {
    rrule: String,
    start: Option<serde_yaml_ng::Value>,
}

fn rule_day(code: &str) -> Result<Day> {
    Ok(match code {
        "MO" => Day::Mon,
        "TU" => Day::Tue,
        "WE" => Day::Wed,
        "TH" => Day::Thu,
        "FR" => Day::Fri,
        "SA" => Day::Sat,
        "SU" => Day::Sun,
        _ => bail!("`{code}` is not a weekday; use MO, TU, WE, TH, FR, SA or SU"),
    })
}

fn rule_numbers<T: std::str::FromStr + PartialOrd + Copy + std::fmt::Display>(key: &str, value: &str, range: std::ops::RangeInclusive<T>) -> Result<Vec<T>> {
    let mut out: Vec<T> = vec![];
    for part in value.split(',') {
        let n: T = part.trim().parse().map_err(|_| anyhow::anyhow!("{key}: `{part}` is not a number"))?;
        ensure!(range.contains(&n), "{key}: {n} is out of range ({}..{})", range.start(), range.end());
        if !out.iter().any(|o| *o == n) {
            out.push(n);
        }
    }
    Ok(out)
}

fn rule_date(key: &str, text: &str) -> Result<chrono::NaiveDate> {
    let text = text.trim();
    // `UNTIL` may carry a time (`20261231T235959Z`); a schedule only needs the day.
    let digits: String = text.chars().take_while(|c| c.is_ascii_digit() || *c == '-').filter(char::is_ascii_digit).collect();
    ensure!(digits.len() == 8, "{key}: `{text}` is not a date; use 2026-01-05 or 20260105");
    chrono::NaiveDate::parse_from_str(&digits, "%Y%m%d").map_err(|_| anyhow::anyhow!("{key}: `{text}` is not a date"))
}

fn day_word(day: Day) -> String {
    let s = day.to_string();
    s[..1].to_uppercase() + &s[1..]
}

impl Recurrence {
    /// Parses `schedule:`: the rule text (`"FREQ=DAILY;BYHOUR=9"`, an `RRULE:` prefix is allowed),
    /// or `{ rrule: ..., start: 2026-01-05 }`.
    pub fn from_yaml(value: &serde_yaml_ng::Value) -> Result<Recurrence> {
        if let Some(text) = value.as_str() {
            return Recurrence::parse(text, None);
        }
        ensure!(value.is_mapping(), "schedule must be a rule like \"FREQ=WEEKLY;BYDAY=MO;BYHOUR=9\" or a mapping with `rrule` and `start`");
        let raw: RawSchedule = serde_yaml_ng::from_value(value.clone()).context("schedule")?;
        let start = raw.start.map(|v| v.as_str().map(str::to_owned).unwrap_or_else(|| serde_yaml_ng::to_string(&v).unwrap_or_default().trim().to_owned()));
        Recurrence::parse(&raw.rrule, start.as_deref())
    }

    /// Parses an RFC 5545 rule. Supported: `FREQ` (DAILY, WEEKLY, MONTHLY), `INTERVAL`, `BYDAY`
    /// (with an ordinal in monthly rules), `BYMONTHDAY`, `BYHOUR` (required: a schedule says when),
    /// `BYMINUTE`, `UNTIL`, `WKST=MO`. Anything else is an error rather than silently ignored.
    pub fn parse(rule: &str, start: Option<&str>) -> Result<Recurrence> {
        let text = rule.trim();
        let text = text.strip_prefix("RRULE:").or_else(|| text.strip_prefix("rrule:")).unwrap_or(text).trim().to_ascii_uppercase();
        ensure!(!text.is_empty(), "schedule: the rule is empty");
        let (mut freq, mut interval, mut by_day, mut by_month_day, mut hours, mut minutes, mut until) = (None, 1, vec![], vec![], vec![], vec![0u32], None);
        let mut seen: Vec<String> = vec![];
        for part in text.split(';').map(str::trim).filter(|p| !p.is_empty()) {
            let (key, value) = part.split_once('=').with_context(|| format!("schedule: `{part}` is not KEY=VALUE"))?;
            ensure!(!seen.iter().any(|s| s == key), "schedule: {key} is given twice");
            seen.push(key.to_owned());
            match key {
                "FREQ" => {
                    freq = Some(match value {
                        "DAILY" => Freq::Daily,
                        "WEEKLY" => Freq::Weekly,
                        "MONTHLY" => Freq::Monthly,
                        "HOURLY" | "MINUTELY" | "SECONDLY" => bail!("schedule: FREQ={value} is an interval; use `trigger: {{ every: 2h }}`"),
                        _ => bail!("schedule: FREQ={value} is not supported; use DAILY, WEEKLY or MONTHLY"),
                    })
                }
                "INTERVAL" => {
                    interval = value.parse().map_err(|_| anyhow::anyhow!("schedule: INTERVAL `{value}` is not a number"))?;
                    ensure!((1..=MAX_INTERVAL).contains(&interval), "schedule: INTERVAL must be between 1 and {MAX_INTERVAL}");
                }
                "BYDAY" => {
                    for entry in value.split(',').map(str::trim) {
                        ensure!(entry.len() >= 2, "schedule: BYDAY `{entry}` is not a weekday");
                        let (nth, code) = entry.split_at(entry.len() - 2);
                        let nth = match nth {
                            "" => None,
                            n => {
                                let n: i8 = n.trim_start_matches('+').parse().map_err(|_| anyhow::anyhow!("schedule: BYDAY `{entry}` has no valid ordinal"))?;
                                ensure!(n != 0 && (-5..=5).contains(&n), "schedule: BYDAY `{entry}`: the ordinal must be 1..5 or -5..-1");
                                Some(n)
                            }
                        };
                        by_day.push(WeekdayRule { nth, day: rule_day(code)? });
                    }
                }
                "BYMONTHDAY" => {
                    by_month_day = rule_numbers::<i8>("BYMONTHDAY", value, -31..=31)?;
                    ensure!(!by_month_day.contains(&0), "schedule: BYMONTHDAY 0 is not a day");
                }
                "BYHOUR" => hours = rule_numbers::<u32>("BYHOUR", value, 0..=23)?,
                "BYMINUTE" => minutes = rule_numbers::<u32>("BYMINUTE", value, 0..=59)?,
                "UNTIL" => until = Some(rule_date("UNTIL", value)?),
                "WKST" => ensure!(value == "MO", "schedule: only WKST=MO is supported"),
                "COUNT" => bail!("schedule: COUNT is not supported; end the schedule with UNTIL"),
                _ => bail!("schedule: {key} is not supported; use FREQ, INTERVAL, BYDAY, BYMONTHDAY, BYHOUR, BYMINUTE, UNTIL"),
            }
        }
        let freq = freq.context("schedule: the rule needs FREQ (DAILY, WEEKLY or MONTHLY)")?;
        ensure!(!hours.is_empty(), "schedule: the rule needs BYHOUR, the hour (0-23) it runs at");
        ensure!(by_month_day.is_empty() || freq == Freq::Monthly, "schedule: BYMONTHDAY only applies to FREQ=MONTHLY");
        ensure!(freq == Freq::Monthly || by_day.iter().all(|d| d.nth.is_none()), "schedule: an ordinal BYDAY (like 1MO) only applies to FREQ=MONTHLY");
        let start = match start {
            Some(s) => rule_date("start", s)?,
            None => chrono::NaiveDate::from_ymd_opt(DEFAULT_RULE_START.0, DEFAULT_RULE_START.1, DEFAULT_RULE_START.2).expect("valid date"),
        };
        ensure!(until.is_none_or(|u| u >= start), "schedule: UNTIL is before the start");
        let mut times: Vec<TimeOfDay> = hours.iter().flat_map(|h| minutes.iter().map(|m| TimeOfDay { hour: *h, minute: *m })).collect();
        times.sort();
        hours.sort();
        minutes.sort();
        let mut parts = vec![format!("FREQ={}", freq.to_string().to_uppercase())];
        if interval > 1 {
            parts.push(format!("INTERVAL={interval}"));
        }
        if !by_day.is_empty() {
            let code = |d: &WeekdayRule| format!("{}{}", d.nth.map(|n| n.to_string()).unwrap_or_default(), &d.day.to_string().to_uppercase()[..2]);
            parts.push(format!("BYDAY={}", by_day.iter().map(code).collect::<Vec<_>>().join(",")));
        }
        if !by_month_day.is_empty() {
            parts.push(format!("BYMONTHDAY={}", by_month_day.iter().map(ToString::to_string).collect::<Vec<_>>().join(",")));
        }
        parts.push(format!("BYHOUR={}", hours.iter().map(ToString::to_string).collect::<Vec<_>>().join(",")));
        parts.push(format!("BYMINUTE={}", minutes.iter().map(ToString::to_string).collect::<Vec<_>>().join(",")));
        if let Some(u) = until {
            parts.push(format!("UNTIL={}", u.format("%Y%m%d")));
        }
        let mut rule = Recurrence { rrule: parts.join(";"), freq, interval, by_day, by_month_day, times, start, until, summary: String::new() };
        rule.summary = rule.words();
        Ok(rule)
    }

    fn words(&self) -> String {
        let unit = match self.freq {
            Freq::Daily => "day",
            Freq::Weekly => "week",
            Freq::Monthly => "month",
        };
        let mut out = match self.interval {
            1 => match self.freq {
                Freq::Daily => "Daily".to_owned(),
                Freq::Weekly => "Weekly".to_owned(),
                Freq::Monthly => "Monthly".to_owned(),
            },
            n => format!("Every {n} {unit}s"),
        };
        let ordinal = |n: i8| match n {
            1 => "first".to_owned(),
            2 => "second".to_owned(),
            3 => "third".to_owned(),
            4 => "fourth".to_owned(),
            5 => "fifth".to_owned(),
            -1 => "last".to_owned(),
            n => format!("{} from last", -n),
        };
        if !self.by_day.is_empty() {
            let days: Vec<String> = self.by_day.iter().map(|d| match d.nth {
                Some(n) => format!("the {} {}", ordinal(n), day_word(d.day)),
                None => day_word(d.day),
            }).collect();
            out.push_str(&format!(" on {}", days.join(", ")));
        }
        if !self.by_month_day.is_empty() {
            let days: Vec<String> = self.by_month_day.iter().map(|d| if *d == -1 { "the last day".to_owned() } else if *d < 0 { format!("{} days before the end", -d - 1) } else { format!("day {d}") }).collect();
            out.push_str(&format!(" on {}", days.join(", ")));
        }
        out.push_str(&format!(" at {}", self.times.iter().map(|t| format!("{:02}:{:02}", t.hour, t.minute)).collect::<Vec<_>>().join(", ")));
        if let Some(until) = self.until {
            out.push_str(&format!(", until {until}"));
        }
        out
    }

    /// Whether the rule runs on this local date (the times aside).
    pub fn on(&self, date: chrono::NaiveDate) -> bool {
        use chrono::Datelike;
        if date < self.start || self.until.is_some_and(|u| date > u) {
            return false;
        }
        let interval = i64::from(self.interval);
        let weekday = Day::of(date.weekday());
        let plain_day = |d: &WeekdayRule| d.nth.is_none() && d.day == weekday;
        match self.freq {
            Freq::Daily => (date - self.start).num_days() % interval == 0 && (self.by_day.is_empty() || self.by_day.iter().any(plain_day)),
            Freq::Weekly => {
                let monday = |d: chrono::NaiveDate| d - chrono::Duration::days(i64::from(d.weekday().num_days_from_monday()));
                let weeks = (monday(date) - monday(self.start)).num_days() / 7;
                weeks % interval == 0 && if self.by_day.is_empty() { weekday == Day::of(self.start.weekday()) } else { self.by_day.iter().any(plain_day) }
            }
            Freq::Monthly => {
                let months = i64::from(date.year() * 12 + date.month() as i32 - (self.start.year() * 12 + self.start.month() as i32));
                if months % interval != 0 {
                    return false;
                }
                let last = chrono::NaiveDate::from_ymd_opt(date.year() + i32::from(date.month() == 12), date.month() % 12 + 1, 1).expect("first of next month").pred_opt().expect("a day before").day();
                let day = date.day();
                let month_day = |d: &i8| if *d > 0 { day == *d as u32 } else { i64::from(last) + i64::from(*d) + 1 == i64::from(day) };
                let week_day = |d: &WeekdayRule| {
                    d.day == weekday
                        && match d.nth {
                            None => true,
                            Some(n) if n > 0 => (day - 1) / 7 + 1 == n as u32,
                            Some(n) => (last - day) / 7 + 1 == n.unsigned_abs() as u32,
                        }
                };
                match (self.by_month_day.is_empty(), self.by_day.is_empty()) {
                    (true, true) => day == self.start.day(),
                    (false, true) => self.by_month_day.iter().any(month_day),
                    (true, false) => self.by_day.iter().any(week_day),
                    // Both given: RFC 5545 keeps the days that match both.
                    (false, false) => self.by_month_day.iter().any(month_day) && self.by_day.iter().any(week_day),
                }
            }
        }
    }

    /// How many days ahead an occurrence can be at most: beyond it the rule never runs again.
    pub fn horizon_days(&self) -> i64 {
        let period = match self.freq {
            Freq::Daily => 1,
            Freq::Weekly => 7,
            Freq::Monthly => 31 * 12,
        };
        period * i64::from(self.interval) + 400
    }
}

/// When a clock-driven automation comes due: an `every` or `at` trigger, a scheduled connector
/// check, or a `schedule:` rule. Serialised as the persisted signature that tells an edit apart.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Clock {
    Every { seconds: u32 },
    /// Local wall-clock time on the given days.
    At { hour: u32, minute: u32, days: Vec<Day> },
    Rule { rule: Recurrence },
}

impl Trigger {
    /// The clock this trigger runs on, if any. A connector trigger's clock is its check interval,
    /// only when it is switched on.
    pub fn clock(&self) -> Option<Clock> {
        match self {
            Trigger::Every { seconds } => Some(Clock::Every { seconds: *seconds }),
            Trigger::At { hour, minute, days } => Some(Clock::At { hour: *hour, minute: *minute, days: days.clone() }),
            Trigger::Connector { scheduled: true, every_seconds, .. } => Some(Clock::Every { seconds: *every_seconds }),
            Trigger::Connector { .. } | Trigger::Github { .. } | Trigger::Manual => None,
        }
    }
}

/// What the scheduler needs to know about a workflow.
#[derive(Debug, Clone, PartialEq)]
pub struct Schedule {
    pub name: String,
    pub trigger: Trigger,
    /// When it comes due on the clock: its trigger's clock or its `schedule:` rule.
    pub clock: Option<Clock>,
    pub missed: Missed,
    /// The run is a headless agent session, so it counts against the concurrent cap.
    pub agent: bool,
}

impl Schedule {
    /// A workflow scheduled by its trigger alone (no `schedule:` rule).
    pub fn of_trigger(name: &str, trigger: Trigger, missed: Missed, agent: bool) -> Schedule {
        Schedule { name: name.to_owned(), clock: trigger.clock(), trigger, missed, agent }
    }
}

/// What one scheduler pass decided: the runs to start, and the events it saw that did not start one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SchedulerTick {
    pub due: Vec<Due>,
    /// GitHub events that arrived and wait for their item's lock or an agent slot.
    pub queued: Vec<Due>,
    /// Events that will never run: a newer event on the same item replaced them (`Superseded`),
    /// or occurrences missed while the Mac slept that the `missed` policy does not replay (`Missed`).
    pub dropped: Vec<(Due, DropCause)>,
}

cockpit_core::text_enum!(
    /// Why the scheduler dropped an event.
    DropCause { Superseded, Missed }
);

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
    /// The kind of that pause. `None` exactly when `paused_reason` is.
    pub pause_kind: Option<PauseKind>,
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

    fn date(s: &str) -> chrono::NaiveDate {
        s.parse().unwrap()
    }

    #[test]
    fn parses_recurrence_rules_into_a_normal_form() {
        let weekly = Recurrence::parse("RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=WE,MO;BYHOUR=14,9;BYMINUTE=30", Some("2026-01-05")).unwrap();
        assert_eq!(weekly.rrule, "FREQ=WEEKLY;INTERVAL=2;BYDAY=WE,MO;BYHOUR=9,14;BYMINUTE=30");
        assert_eq!(weekly.times, [TimeOfDay { hour: 9, minute: 30 }, TimeOfDay { hour: 14, minute: 30 }]);
        assert_eq!(weekly.summary, "Every 2 weeks on Wed, Mon at 09:30, 14:30");
        let monthly = Recurrence::from_yaml(&serde_yaml_ng::from_str("\"freq=monthly;byday=1MO,-1FR;byhour=8;until=20261231T000000Z\"").unwrap()).unwrap();
        assert_eq!((monthly.freq, monthly.until, monthly.summary.as_str()), (Freq::Monthly, Some(date("2026-12-31")), "Monthly on the first Mon, the last Fri at 08:00, until 2026-12-31"));
        let mapped = Recurrence::from_yaml(&serde_yaml_ng::from_str("{ rrule: \"FREQ=MONTHLY;BYMONTHDAY=1,-1;BYHOUR=7\", start: 2026-03-01 }").unwrap()).unwrap();
        assert_eq!((mapped.start, mapped.by_month_day.clone()), (date("2026-03-01"), vec![1, -1]));
        // What is written back reads the same.
        assert_eq!(Recurrence::parse(&weekly.rrule, Some("2026-01-05")).unwrap(), weekly);

        let err = |rule: &str| format!("{:#}", Recurrence::parse(rule, None).unwrap_err());
        assert!(err("BYHOUR=9").contains("needs FREQ"));
        assert!(err("FREQ=DAILY").contains("needs BYHOUR"));
        assert!(err("FREQ=HOURLY;BYHOUR=9").contains("every"));
        assert!(err("FREQ=DAILY;COUNT=3;BYHOUR=9").contains("UNTIL"));
        assert!(err("FREQ=DAILY;BYSETPOS=1;BYHOUR=9").contains("not supported"));
        assert!(err("FREQ=WEEKLY;BYDAY=1MO;BYHOUR=9").contains("only applies to FREQ=MONTHLY"));
        assert!(err("FREQ=DAILY;BYMONTHDAY=3;BYHOUR=9").contains("only applies to FREQ=MONTHLY"));
        assert!(err("FREQ=DAILY;BYHOUR=24").contains("out of range"));
        assert!(err("FREQ=DAILY;BYDAY=XX;BYHOUR=9").contains("not a weekday"));
        assert!(err("FREQ=DAILY;FREQ=WEEKLY;BYHOUR=9").contains("twice"));
    }

    #[test]
    fn recurrence_rules_pick_their_days() {
        let rule = |text: &str, start: Option<&str>| Recurrence::parse(text, start).unwrap();
        let fortnightly = rule("FREQ=WEEKLY;INTERVAL=2;BYDAY=MO;BYHOUR=9", Some("2026-01-05"));
        assert!(fortnightly.on(date("2026-01-05")) && !fortnightly.on(date("2026-01-12")) && fortnightly.on(date("2026-01-19")) && !fortnightly.on(date("2025-12-22")), "every other Monday from the start");
        let first_monday = rule("FREQ=MONTHLY;BYDAY=1MO;BYHOUR=9", None);
        assert!(first_monday.on(date("2026-06-01")) && !first_monday.on(date("2026-06-08")) && first_monday.on(date("2026-07-06")));
        let last_friday = rule("FREQ=MONTHLY;BYDAY=-1FR;BYHOUR=9", None);
        assert!(last_friday.on(date("2026-02-27")) && !last_friday.on(date("2026-02-20")));
        let month_end = rule("FREQ=MONTHLY;BYMONTHDAY=-1;BYHOUR=9", None);
        assert!(month_end.on(date("2026-02-28")) && month_end.on(date("2028-02-29")) && !month_end.on(date("2028-02-28")));
        let quarterly = rule("FREQ=MONTHLY;INTERVAL=3;BYMONTHDAY=15;BYHOUR=9;UNTIL=20260801", Some("2026-01-01"));
        assert!(quarterly.on(date("2026-04-15")) && !quarterly.on(date("2026-05-15")) && !quarterly.on(date("2026-10-15")), "quarterly, and nothing after UNTIL");
        let weekdays = rule("FREQ=DAILY;BYDAY=MO,TU,WE,TH,FR;BYHOUR=9", None);
        assert!(weekdays.on(date("2026-06-05")) && !weekdays.on(date("2026-06-06")));
    }
}
