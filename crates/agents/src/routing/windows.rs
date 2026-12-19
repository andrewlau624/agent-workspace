//! The plan's usage windows, app-wide: the latest state of each, kept whenever a session reports a
//! `rate_limit_event` or the plan usage is read.
use super::store;
use super::types::{LimitStatus, UsageWindow, UsageWindowKind};
use anyhow::{ensure, Result};
use chrono::{DateTime, Utc};
use cockpit_core::Db;
use serde::Deserialize;

/// One window of the SDK's `usage().rate_limits` (`SDKControlGetUsageResponse`): utilization is a
/// percentage 0..100, `resets_at` ISO 8601.
#[derive(Debug, Deserialize)]
struct PlanWindow {
    utilization: Option<f64>,
    resets_at: Option<String>,
}

/// The windows of `usage().rate_limits` this app keeps. (`model_scoped` and `extra_usage` have other shapes.)
#[derive(Debug, Default, Deserialize)]
struct PlanLimits {
    five_hour: Option<PlanWindow>,
    seven_day: Option<PlanWindow>,
    seven_day_opus: Option<PlanWindow>,
    seven_day_sonnet: Option<PlanWindow>,
    seven_day_oauth_apps: Option<PlanWindow>,
}

#[derive(Debug, Deserialize)]
struct PlanUsage {
    /// False when plan limits do not apply (an API key, Bedrock, Vertex): then `rate_limits` is null.
    rate_limits_available: Option<bool>,
    rate_limits: Option<PlanLimits>,
}

/// A `rate_limit_event`'s `rate_limit_info`, as `LiveEvent::RateLimit` carries it.
pub struct RateLimitReport<'a> {
    pub status: &'a str,
    pub rate_limit_type: Option<&'a str>,
    /// Unix seconds.
    pub resets_at: Option<u64>,
    /// 0..1 of the window used.
    pub utilization: Option<f64>,
    pub is_using_overage: Option<bool>,
}

pub struct UsageWindowService<'a> {
    db: &'a Db,
}

impl<'a> UsageWindowService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    /// Keeps what a `rate_limit_event` says about its window. An event that names no window says
    /// nothing this can keep; a window or status this app does not know is an error (logged by the caller).
    pub fn record_event(&self, report: &RateLimitReport) -> Result<()> {
        let Some(kind) = report.rate_limit_type else { return Ok(()) };
        let kind: UsageWindowKind = kind.parse().map_err(|_| anyhow::anyhow!("rate_limit_event names an unknown usage window {kind:?}"))?;
        let status: LimitStatus = report.status.parse().map_err(|_| anyhow::anyhow!("rate_limit_event has an unknown status {:?}", report.status))?;
        let resets_at = report.resets_at.map(|s| i64::try_from(s).ok().and_then(|s| DateTime::<Utc>::from_timestamp(s, 0)).map(rfc3339).ok_or_else(|| anyhow::anyhow!("rate_limit_event resetsAt {s} is not a time"))).transpose()?;
        store::upsert_window(
            self.db,
            &UsageWindow { kind, used_percent: report.utilization.map(|u| u * 100.0), resets_at, status: Some(status), is_using_overage: report.is_using_overage, updated_at: cockpit_core::now() },
        )
    }

    /// Keeps the windows of a plan usage answer (`usage()`). One with no share reported is left as it was.
    pub fn record_plan(&self, usage: &serde_json::Value) -> Result<()> {
        let usage: PlanUsage = serde_json::from_value(usage.clone()).map_err(|e| anyhow::anyhow!("the plan usage answer has an unexpected shape: {e}"))?;
        let Some(limits) = usage.rate_limits else {
            // Plan windows do not exist for this account: nothing to keep. Any other answer without them is not one this reads.
            ensure!(usage.rate_limits_available == Some(false), "the plan usage answer has no rate_limits and does not say plan limits are unavailable (rate_limits_available: {:?})", usage.rate_limits_available);
            return Ok(());
        };
        let windows = [
            (UsageWindowKind::FiveHour, limits.five_hour),
            (UsageWindowKind::SevenDay, limits.seven_day),
            (UsageWindowKind::SevenDayOpus, limits.seven_day_opus),
            (UsageWindowKind::SevenDaySonnet, limits.seven_day_sonnet),
            (UsageWindowKind::SevenDayOauthApps, limits.seven_day_oauth_apps),
        ];
        let known: Vec<UsageWindow> = store::windows(self.db)?;
        for (kind, window) in windows {
            let Some(PlanWindow { utilization: Some(used), resets_at }) = window else { continue };
            let resets_at = resets_at.map(|r| DateTime::parse_from_rfc3339(&r).map(|t| rfc3339(t.with_timezone(&Utc))).map_err(|e| anyhow::anyhow!("plan usage resets_at {r:?}: {e}"))).transpose()?;
            // Plan usage has no status: the last event's stands while the window is the same one.
            let before = known.iter().find(|w| w.kind == kind && w.resets_at == resets_at);
            store::upsert_window(
                self.db,
                &UsageWindow { kind, used_percent: Some(used), resets_at, status: before.and_then(|w| w.status), is_using_overage: before.and_then(|w| w.is_using_overage), updated_at: cockpit_core::now() },
            )?;
        }
        Ok(())
    }

    /// Every window's latest state as of `now`, most used first; a window past its reset time reads as reset.
    pub fn current(&self, now: DateTime<Utc>) -> Result<Vec<UsageWindow>> {
        let mut windows: Vec<UsageWindow> = store::windows(self.db)?.into_iter().map(|w| as_of(w, now)).collect();
        windows.sort_by(|a, b| b.used_percent.unwrap_or(0.0).total_cmp(&a.used_percent.unwrap_or(0.0)).then(a.kind.to_string().cmp(&b.kind.to_string())));
        Ok(windows)
    }
}

fn rfc3339(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// A window whose reset time has passed has started over.
fn as_of(w: UsageWindow, now: DateTime<Utc>) -> UsageWindow {
    let reset = w.resets_at.as_deref().and_then(|r| DateTime::parse_from_rfc3339(r).ok()).is_some_and(|r| r <= now);
    match reset {
        true => UsageWindow { used_percent: Some(0.0), resets_at: None, status: None, is_using_overage: None, ..w },
        false => w,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        db.migrate(crate::NAMESPACE, crate::MIGRATIONS).unwrap();
        (dir, db)
    }

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn windows_keep_their_latest_report_and_read_as_reset_once_past_it() {
        let (_dir, db) = db();
        let svc = UsageWindowService::new(&db);
        assert!(svc.current(Utc::now()).unwrap().is_empty());
        // 2026-12-08T15:40:00Z
        let five = RateLimitReport { status: "allowed_warning", rate_limit_type: Some("five_hour"), resets_at: Some(1_796_744_400), utilization: Some(0.86), is_using_overage: Some(false) };
        svc.record_event(&five).unwrap();
        svc.record_plan(&json!({"session": {}, "rate_limits": {"five_hour": {"utilization": 87.0, "resets_at": "2026-12-08T15:40:00+00:00"}, "seven_day": {"utilization": 31.5, "resets_at": "2026-12-12T09:00:00Z"}, "seven_day_opus": null, "extra_usage": {"is_enabled": false}}})).unwrap();
        // No window named, nothing to keep; an unknown window or status is an error.
        svc.record_event(&RateLimitReport { rate_limit_type: None, ..five }).unwrap();
        assert!(svc.record_event(&RateLimitReport { rate_limit_type: Some("ten_minute"), ..five }).unwrap_err().to_string().contains("ten_minute"));
        assert!(svc.record_event(&RateLimitReport { status: "maybe", ..five }).is_err());

        let now = svc.current(at("2026-12-08T15:00:00Z")).unwrap();
        assert_eq!(now.iter().map(|w| (w.kind, w.used_percent, w.status)).collect::<Vec<_>>(), [(UsageWindowKind::FiveHour, Some(87.0), Some(LimitStatus::AllowedWarning)), (UsageWindowKind::SevenDay, Some(31.5), None)]);
        assert_eq!(now[0].resets_at.as_deref(), Some("2026-12-08T15:40:00Z"));

        // After 15:40 the 5-hour window has started over; the weekly one has not.
        let later = svc.current(at("2026-12-08T16:00:00Z")).unwrap();
        assert_eq!(later.iter().map(|w| (w.kind, w.used_percent, w.status, w.resets_at.is_some())).collect::<Vec<_>>(), [(UsageWindowKind::SevenDay, Some(31.5), None, true), (UsageWindowKind::FiveHour, Some(0.0), None, false)]);
        assert!(svc.record_plan(&json!({"rate_limits": {"five_hour": {"utilization": "lots"}}})).is_err());
    }

    #[test]
    fn plan_usage_without_windows_is_an_error_unless_the_account_has_none() {
        let (_dir, db) = db();
        let svc = UsageWindowService::new(&db);
        // An API-key or third-party account: the SDK says so, and there is nothing to keep.
        svc.record_plan(&json!({"rate_limits_available": false, "rate_limits": null})).unwrap();
        // Anything else without windows is an answer this does not read, not an empty meter.
        let err = svc.record_plan(&json!({"rate_limits_available": true, "rate_limits": null})).unwrap_err();
        assert!(err.to_string().contains("rate_limits"), "{err}");
        assert!(svc.record_plan(&json!({"session": {}})).is_err());
        assert!(svc.current(Utc::now()).unwrap().is_empty());
    }

    #[test]
    fn the_sdk_answer_of_a_max_plan_between_five_hour_windows_keeps_the_weekly_one() {
        // What `usage()` answered live for a Max account with no five-hour window open (other windows and their extra keys elided).
        let (_dir, db) = db();
        let svc = UsageWindowService::new(&db);
        svc.record_plan(&json!({
            "session": {"total_cost_usd": 0}, "subscription_type": "max", "rate_limits_available": true,
            "rate_limits": {"five_hour": null, "seven_day": {"utilization": 32, "utilization_precise": 31.4, "resets_at": "2026-12-22T02:00:00+00:00", "limit_dollars": null, "locked_reason": null}, "seven_day_oauth_apps": null, "pace": null, "extra_usage": {"is_enabled": false}}
        })).unwrap();
        let kept = svc.current(at("2026-12-19T00:00:00Z")).unwrap();
        assert_eq!(kept.iter().map(|w| (w.kind, w.used_percent, w.resets_at.as_deref())).collect::<Vec<_>>(), [(UsageWindowKind::SevenDay, Some(32.0), Some("2026-12-22T02:00:00Z"))]);
    }
}
