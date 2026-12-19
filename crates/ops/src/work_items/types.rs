use anyhow::{bail, Result};
use cockpit_core::types::WorkItemSource;
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

cockpit_core::text_enum!(WorkItemKind { Issue, Pr });
cockpit_core::text_enum!(
    /// GitHub's `mergeable` for a pull request.
    Mergeable { Mergeable, Conflicting, Unknown }
);
cockpit_core::text_enum!(
    /// GitHub's `mergeStateStatus`: `Behind` needs its base merged in, `Dirty` has conflicts, `Blocked` waits on
    /// required reviews or checks, `Unstable` has failing non-required checks, `Clean` can merge.
    MergeState { Behind, Blocked, Clean, Dirty, Draft, HasHooks, Unknown, Unstable }
);
cockpit_core::text_enum!(
    /// How one check run or commit status stands, decided once from GitHub's documented values (`CheckOutcome::of`).
    /// Only `Passed` is a pass. `Unrecognized` is a status or conclusion this app does not know: reported, never a pass.
    CheckOutcome { Passed, Failed, Cancelled, Skipped, Neutral, Stale, Running, Unrecognized }
);
cockpit_core::text_enum!(
    /// Where a check came from: a check run (GitHub Actions and other apps) or a commit status (Vercel, Buildkite,
    /// CircleCI, Jenkins ...). Their ids are separate sequences.
    CheckSource { CheckRun, Status }
);
cockpit_core::text_enum!(
    /// The project's own state. `Open`, or done in one of three ways: `Done` (the user said so),
    /// `Merged` / `Closed` (every issue and pull request it holds is merged or closed).
    WorkItemStatus { Open, Closed, Merged, Done }
);
cockpit_core::text_enum!(
    /// What GitHub says about one issue or pull request.
    UpstreamState { Open, Closed, Merged }
);
cockpit_core::text_enum!(
    /// What the agent is asked to do when work on an item starts or is handed to its session.
    /// `Explain`: the ticket, then wait. `Review`: someone else's pull request the user reviews.
    /// `FixChecks`: the failing checks. `AddressReview`: open threads and requested changes.
    /// `ResolveConflicts`: a pull request GitHub cannot merge because it conflicts with its base.
    WorkIntent { Explain, Review, FixChecks, AddressReview, ResolveConflicts }
);
cockpit_core::text_enum!(
    /// Why an issue or pull request is tracked. `Review`: someone asked for the user's review.
    /// `Linked`: the user attached it to a project by URL.
    WorkItemRole { Author, Assignee, Review, Linked }
);
cockpit_core::text_enum!(
    /// `Repo`: a clone the project works in through a worktree of its own. `Folder`: a folder used as it is.
    /// `Linear`: a Linear issue, by its URL. `Url`, `Github` and `Linear` are the project's connected sources.
    ResourceKind { Folder, File, Url, Github, Repo, Linear }
);

/// One `work_items` row: a project. A GitHub issue or pull request is a project too, unless it is
/// attached to another one (`parent_id`), in which case it is shown inside that project.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkItem {
    pub id: String,
    pub source: WorkItemSource,
    /// `None` for manual items.
    pub kind: Option<WorkItemKind>,
    pub title: String,
    pub url: Option<String>,
    /// `owner/name`.
    pub repo: Option<String>,
    pub number: Option<i64>,
    pub status: WorkItemStatus,
    pub created_at: String,
    pub updated_at: String,
    /// The user's own note on what this is and what they are doing.
    pub description: String,
    pub pinned_at: Option<String>,
    pub upstream_state: Option<UpstreamState>,
    pub role: Option<WorkItemRole>,
    pub author: Option<String>,
    /// The ticket text from GitHub.
    pub body: Option<String>,
    pub head_ref: Option<String>,
    pub head_sha: Option<String>,
    pub base_ref: Option<String>,
    /// `approved`, `changes_requested` or `review_required`; `None` when not known.
    pub review_decision: Option<String>,
    /// Review threads nobody resolved yet; `None` when not known.
    pub unresolved_threads: Option<i64>,
    pub seen_at: Option<String>,
    /// The project this issue or pull request is attached to. Such an item is not a card of its own.
    pub parent_id: Option<String>,
    /// Something on one of the project's pull requests or issues waits for the user: a failed
    /// check, an unresolved review thread, requested changes, or a comment or review not seen yet.
    pub needs_attention: bool,
    /// Something happened on GitHub (a comment, a review, a check result, merged, closed, reopened)
    /// since the user last opened the project (`mark_seen`).
    #[serde(default)]
    pub changed_since_seen: bool,
    /// Failed check runs on this pull request's head commit (0 for an issue or a project).
    #[serde(default)]
    pub checks_failed: i64,
    /// A pull request opened as a draft (GitHub's `isDraft`, synced with its review state).
    #[serde(default)]
    pub is_draft: bool,
    /// Whether GitHub can merge it as it stands; `None` when not known.
    #[serde(default)]
    pub mergeable: Option<Mergeable>,
    /// GitHub's `mergeStateStatus`: behind its base, blocked by rules, conflicting, ...; `None` when not known.
    #[serde(default)]
    pub merge_state: Option<MergeState>,
    /// Its last real activity: the latest of its own update (a push, review or comment moves GitHub's
    /// `updated_at`), its members' check runs and their GitHub events. A CI run on an old pull request moves it.
    #[serde(default)]
    pub activity_at: String,
    /// No activity for `project_sources::service::STALE_AFTER_DAYS`: Home folds it under "Older".
    #[serde(default)]
    pub stale: bool,
}

/// One check run on a pull request's head commit, as of the last sync (running ones included).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Check {
    /// The pull request the check ran on (a project can hold several).
    pub work_item_id: String,
    pub number: Option<i64>,
    pub name: String,
    /// `queued`, `in_progress` or `completed`.
    pub status: String,
    /// GitHub's conclusion once completed: `success`, `failure`, `cancelled`, `skipped`, ... Empty while running.
    pub conclusion: String,
    /// How the run stands (decided in the backend, once, for every screen).
    pub outcome: CheckOutcome,
    /// `outcome` is `Failed`.
    pub failed: bool,
    pub url: Option<String>,
    pub completed_at: Option<String>,
}

impl CheckOutcome {
    /// GitHub documents the conclusions of a check run as a closed set (REST "check runs"); a status or conclusion
    /// outside it is an error for the caller to report, never a guess.
    pub fn of(status: &str, conclusion: &str) -> Result<Self> {
        match (status, conclusion) {
            ("queued" | "in_progress" | "waiting" | "requested" | "pending", _) => Ok(CheckOutcome::Running),
            ("completed", "success") => Ok(CheckOutcome::Passed),
            ("completed", "failure" | "timed_out" | "action_required" | "startup_failure") => Ok(CheckOutcome::Failed),
            ("completed", "cancelled") => Ok(CheckOutcome::Cancelled),
            ("completed", "skipped") => Ok(CheckOutcome::Skipped),
            ("completed", "neutral") => Ok(CheckOutcome::Neutral),
            ("completed", "stale") => Ok(CheckOutcome::Stale),
            ("completed", other) => bail!("unknown check conclusion {other:?}"),
            (other, _) => bail!("unknown check status {other:?}"),
        }
    }

    /// A commit status: GitHub documents its `state` as `error`, `failure`, `pending` or `success`.
    pub fn of_status_state(state: &str) -> Result<Self> {
        match state {
            "success" => Ok(CheckOutcome::Passed),
            "failure" | "error" => Ok(CheckOutcome::Failed),
            "pending" => Ok(CheckOutcome::Running),
            other => bail!("unknown commit status state {other:?}"),
        }
    }
}

/// What a set of checks came to, and whether GitHub confirms the pull request can merge.
#[derive(Debug, Clone, PartialEq)]
pub struct ChecksSummary {
    pub total: i64,
    /// How many are `Passed`: counted, never derived from what is left over.
    pub passed: i64,
    /// The names of the checks that did not pass, by how they ended.
    pub failed: Vec<String>,
    pub cancelled: Vec<String>,
    pub skipped: Vec<String>,
    pub neutral: Vec<String>,
    pub stale: Vec<String>,
    pub running: Vec<String>,
    /// Checks whose status or conclusion this app does not know, with what GitHub said.
    pub unrecognized: Vec<String>,
    /// GitHub's `mergeStateStatus` of the pull request's head commit; `None` when not known for it.
    pub merge_state: Option<MergeState>,
}

impl ChecksSummary {
    pub fn new(checks: &[Check], merge_state: Option<MergeState>) -> Self {
        let named = |outcome: CheckOutcome| checks.iter().filter(|c| c.outcome == outcome).map(|c| c.name.clone()).collect();
        Self {
            total: checks.len() as i64,
            passed: checks.iter().filter(|c| c.outcome == CheckOutcome::Passed).count() as i64,
            failed: named(CheckOutcome::Failed),
            cancelled: named(CheckOutcome::Cancelled),
            skipped: named(CheckOutcome::Skipped),
            neutral: named(CheckOutcome::Neutral),
            stale: named(CheckOutcome::Stale),
            running: named(CheckOutcome::Running),
            unrecognized: checks
                .iter()
                .filter(|c| c.outcome == CheckOutcome::Unrecognized)
                .map(|c| format!("{} ({})", c.name, [c.status.as_str(), c.conclusion.as_str()].iter().filter(|part| !part.is_empty()).copied().collect::<Vec<_>>().join(" ")))
                .collect(),
            merge_state,
        }
    }

    /// Positive evidence only: every check passed and GitHub says the head commit is mergeable (`Clean`, or
    /// `HasHooks`, which only adds pre-receive hooks). Anything else, an unknown merge state included, is not a pass.
    pub fn all_passed(&self) -> bool {
        self.passed == self.total && self.running.is_empty() && self.merge_problem().is_none()
    }

    /// Every check passed and the only thing missing is GitHub's merge state, which it computes in the background:
    /// worth waiting for, not worth reporting.
    pub fn awaits_merge_state(&self) -> bool {
        self.passed == self.total && matches!(self.merge_state, None | Some(MergeState::Unknown))
    }

    /// Why GitHub's merge state is not a pass, as the clause that ends the news; `None` for `Clean` and `HasHooks`.
    fn merge_problem(&self) -> Option<&'static str> {
        match self.merge_state {
            Some(MergeState::Clean | MergeState::HasHooks) => None,
            Some(MergeState::Blocked) => Some("GitHub says it can't merge yet (blocked: a required review or check is missing)"),
            Some(MergeState::Dirty) => Some("GitHub says it can't merge yet (it has conflicts with its base branch)"),
            Some(MergeState::Behind) => Some("GitHub says it can't merge yet (its base branch has moved on and must be merged in)"),
            Some(MergeState::Unstable) => Some("GitHub says a check is failing that Agent Cockpit did not read (unstable)"),
            Some(MergeState::Draft) => Some("it is a draft, so GitHub does not confirm that its required checks passed"),
            Some(MergeState::Unknown) | None => Some("GitHub has not finished computing whether it can merge"),
        }
    }

    /// Every group that did not pass with its names, then what GitHub says about merging: a partial result must
    /// never read as "N of N passed".
    fn describe(&self) -> String {
        let groups = [("failed", &self.failed), ("cancelled", &self.cancelled), ("skipped", &self.skipped), ("neutral", &self.neutral), ("stale", &self.stale), ("still running", &self.running), ("with a status Agent Cockpit does not recognise", &self.unrecognized)];
        let mut parts: Vec<String> = groups
            .iter()
            .filter(|(_, names)| !names.is_empty())
            .map(|(what, names)| if *what == "failed" { format!("{} of {} failed: {}", names.len(), self.total, names.join(", ")) } else { format!("{} {what}: {}", names.len(), names.join(", ")) })
            .collect();
        let unknown_merge_state = matches!(self.merge_state, None | Some(MergeState::Unknown));
        parts.push(match (parts.is_empty(), unknown_merge_state) {
            (true, true) => format!("all {} checks succeeded, but GitHub hasn't reported whether it can merge; confirm with `gh pr checks` and `gh pr view --json mergeStateStatus`", self.total),
            (true, false) => format!("all {} checks passed", self.total),
            (false, _) => format!("{} passed", self.passed),
        });
        let mut text = parts.join("; ");
        // An unknown merge state is no news next to a check that already failed.
        if let Some(problem) = self.merge_problem().filter(|_| !matches!(self.merge_state, None | Some(MergeState::Unknown))) {
            text.push_str(&format!(", but {problem}"));
        }
        text
    }
}

/// A pull request with no check reported this long after the wait began has none (or CI never started on it). CI queues
/// (shared runners, a busy org) can run past a quarter of an hour before the first check shows; the repo's own start
/// latency is not recorded anywhere to base this on.
pub const NO_CHECKS_WAIT_SECS: i64 = 30 * 60;

/// How a pull request's CI checks stand for an agent that started waiting on them at a given time
/// (`WorkItemService::checks_outcome`; the app bridges it to the agents crate's check watches).
#[derive(Debug, Clone, PartialEq)]
pub enum ChecksOutcome {
    /// No sync of its repository started since the wait began: the stored checks may be an earlier commit's.
    NotReadYet,
    /// Nothing reads its checks: its repository is not linked, or a sync since the wait began did not track it.
    NotFollowed,
    /// A check is queued or running, none has been reported yet, or every check passed and GitHub has not yet said
    /// whether the head commit can merge.
    Running,
    /// Every check completed; the summary says how each ended and whether GitHub can merge.
    Finished(ChecksSummary),
    /// Closed or merged: there is nothing left to wait for.
    Ended { state: UpstreamState },
    /// The wait has gone on long enough (`NO_CHECKS_WAIT_SECS`) and no check was ever reported.
    NoChecks,
    /// Checks were reported and some are still queued or running after the longest a job may run (`PENDING_CHECKS_WAIT_SECS`).
    StillRunning { running: Vec<String> },
}

impl ChecksOutcome {
    /// What the waiting agent is told about the pull request at `url`; `None` while it should go on waiting.
    pub fn news(&self, url: &str) -> Option<String> {
        match self {
            ChecksOutcome::NotReadYet | ChecksOutcome::Running => None,
            ChecksOutcome::NotFollowed => Some(format!(
                "Agent Cockpit cannot watch the checks of {url}: it does not follow that pull request (its repository is not linked under Settings → Repositories, or the pull request is neither yours, assigned to you, waiting for your review nor attached to a project)."
            )),
            ChecksOutcome::Finished(summary) if summary.all_passed() => Some(format!("The CI checks of {url} finished and passed ({total} of {total}).", total = summary.total)),
            ChecksOutcome::Finished(summary) => Some(format!("The CI checks of {url} finished: {}.", summary.describe())),
            ChecksOutcome::Ended { state } => Some(format!("{url} was {state}; its checks are no longer watched.")),
            ChecksOutcome::NoChecks => Some(format!("No CI check was reported on {url} in the {} minutes since the wait began, so Agent Cockpit stops waiting. The branch may have no CI, or it did not start; confirm with `gh pr checks`.", NO_CHECKS_WAIT_SECS / 60)),
            ChecksOutcome::StillRunning { running } => Some(format!("These CI checks of {url} were still queued or running 6 hours after the wait began, so Agent Cockpit stops waiting: {}. Confirm with `gh pr checks`.", running.join(", "))),
        }
    }
}

/// The state of a linked issue or pull request, as shown next to its resource row.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LinkedItem {
    pub id: String,
    pub kind: Option<WorkItemKind>,
    pub repo: Option<String>,
    pub number: Option<i64>,
    pub title: String,
    pub upstream_state: Option<UpstreamState>,
    pub head_ref: Option<String>,
    pub review_decision: Option<String>,
    pub unresolved_threads: Option<i64>,
    pub checks_total: i64,
    pub checks_failed: i64,
    pub checks_passed: i64,
    pub checks_running: i64,
    /// GitHub's merge state of the pull request's current head commit; `None` when it was read for another one.
    pub merge_state: Option<MergeState>,
}

/// Something a project points at.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProjectResource {
    /// `self:<work item id>` for the project's own issue or pull request, which cannot be removed.
    pub id: String,
    pub work_item_id: String,
    pub kind: ResourceKind,
    /// Absolute path, URL, or issue / pull request URL.
    pub value: String,
    pub label: Option<String>,
    /// Folder or repo: where new sessions of the project start.
    pub is_primary: bool,
    pub created_at: String,
    /// GitHub resources: the linked issue or pull request and its state.
    pub item: Option<LinkedItem>,
    /// Linear: the issue's state as last read ("In Progress"); `None` when not read yet.
    #[serde(default)]
    pub state: Option<String>,
}

/// What `project_update` may change. Absent fields stay as they are.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ProjectPatch {
    pub title: Option<String>,
    pub description: Option<String>,
    pub pinned: Option<bool>,
    /// `true` marks the project done, `false` reopens it.
    pub done: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct NewProject {
    pub title: String,
    /// Becomes the primary folder: where the project's sessions start.
    pub folder: Option<String>,
    /// An issue or pull request URL: the project tracks it.
    pub github_url: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
}

cockpit_core::text_enum!(ActivityKind { ReviewComment, Review, BotReview, Comment, Check, ReviewRequested, Merged, Closed, Reopened });

/// One thing that happened on a project's pull requests and issues.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ActivityItem {
    /// `event:<n>` or `check:<work item id>:<source>:<GitHub's id>`.
    pub id: String,
    pub kind: ActivityKind,
    /// The pull request or issue it happened on, and how to name it.
    pub work_item_id: String,
    pub repo: Option<String>,
    pub number: Option<i64>,
    pub item_title: String,
    pub item_kind: Option<WorkItemKind>,
    pub author: Option<String>,
    pub body: String,
    /// A review's state (`approved`, `changes_requested`, `commented`), or a check's conclusion or status.
    pub state: Option<String>,
    /// A check's name.
    pub name: Option<String>,
    /// An inline comment's file and line.
    pub path: Option<String>,
    pub line: Option<i64>,
    pub url: Option<String>,
    pub occurred_at: String,
    pub needs_attention: bool,
    /// The `github_events` row behind it; a workflow can be run on it. `None` for checks.
    pub event_id: Option<i64>,
    /// What the agent can be asked to do about it, while it is unresolved: a failed check, an
    /// inline or bot review on a pull request with open threads, a review requesting changes.
    /// `None` once resolved, and on pull requests the user only reviews.
    pub intent: Option<WorkIntent>,
}

/// What `work_item_start` did, or found already done.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StartedWork {
    pub work_item: WorkItem,
    pub session_id: String,
    /// One worktree per repo of the project.
    pub workspaces: Vec<crate::workspaces::Workspace>,
    pub place: cockpit_core::project::SessionPlace,
    /// `false`: the project already had a session, which is the one returned.
    pub created_session: bool,
    /// What the session was asked to do.
    pub intent: WorkIntent,
    /// `false` only when the project's existing session was returned with nothing sent to it.
    pub prompted: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_outcome_follows_githubs_status_and_conclusion() {
        let of = |status, conclusion| CheckOutcome::of(status, conclusion).ok();
        for (status, conclusion, expected) in [
            ("completed", "success", CheckOutcome::Passed),
            ("completed", "failure", CheckOutcome::Failed),
            ("completed", "timed_out", CheckOutcome::Failed),
            ("completed", "action_required", CheckOutcome::Failed),
            ("completed", "startup_failure", CheckOutcome::Failed),
            ("completed", "cancelled", CheckOutcome::Cancelled),
            ("completed", "skipped", CheckOutcome::Skipped),
            ("completed", "neutral", CheckOutcome::Neutral),
            ("completed", "stale", CheckOutcome::Stale),
            ("queued", "", CheckOutcome::Running),
            ("in_progress", "", CheckOutcome::Running),
            ("waiting", "", CheckOutcome::Running),
        ] {
            assert_eq!(of(status, conclusion), Some(expected), "{status} {conclusion}");
        }
        assert_eq!(of("completed", ""), None, "completed with no conclusion");
        assert_eq!(of("completed", "surprise"), None);
        assert_eq!(of("exploded", ""), None);
    }

    #[test]
    fn a_commit_status_follows_githubs_four_states() {
        let of = |state| CheckOutcome::of_status_state(state).ok();
        assert_eq!([of("success"), of("failure"), of("error"), of("pending"), of("flaky")], [Some(CheckOutcome::Passed), Some(CheckOutcome::Failed), Some(CheckOutcome::Failed), Some(CheckOutcome::Running), None]);
    }

    fn check(name: &str, outcome: CheckOutcome) -> Check {
        Check { work_item_id: "pr".into(), number: Some(1), name: name.into(), status: "completed".into(), conclusion: String::new(), outcome, failed: outcome == CheckOutcome::Failed, url: None, completed_at: None }
    }

    #[test]
    fn only_passed_checks_with_a_mergeable_head_are_a_pass() {
        let green = [check("a", CheckOutcome::Passed), check("b", CheckOutcome::Passed)];
        let summary = |state| ChecksSummary::new(&green, state);
        for (state, passes) in [(Some(MergeState::Clean), true), (Some(MergeState::HasHooks), true), (Some(MergeState::Unstable), false), (Some(MergeState::Unknown), false), (None, false), (Some(MergeState::Draft), false), (Some(MergeState::Blocked), false), (Some(MergeState::Dirty), false), (Some(MergeState::Behind), false)] {
            assert_eq!(summary(state).all_passed(), passes, "{state:?}");
        }
        let running = ChecksSummary::new(&[check("a", CheckOutcome::Passed), check("b", CheckOutcome::Running)], Some(MergeState::Clean));
        assert_eq!((running.passed, running.total, running.all_passed()), (1, 2, false), "a running row is never a pass");
    }
}
