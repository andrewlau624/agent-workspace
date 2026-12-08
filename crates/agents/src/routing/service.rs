//! Routing: when a plan usage window nears its limit, child sessions that nobody chose a model for
//! move to the user's fallback models (cheaper, usually slower). The setting, the state, and the
//! sentence an agent reads.
use super::facts::ModelFactsService;
use super::types::{Fallback, ModelFacts, ModelRef, RoutingSettings, RoutingState, UsageWindow};
use super::windows::UsageWindowService;
use crate::profiles::store::{set_setting, setting};
use anyhow::{Context, Result};
use chrono::{DateTime, Local, Utc};
use cockpit_core::types::Harness;
use cockpit_core::Db;

const THRESHOLD_KEY: &str = "routing.prefer_fallback_at";
const FALLBACKS_KEY: &str = "routing.fallback_models";

/// Whether a harness can run a child here: Claude Code is the app's own sidecar; OpenCode and Codex
/// when their binary is found.
pub fn harness_installed(harness: Harness) -> bool {
    match harness {
        Harness::ClaudeCode => true,
        Harness::Opencode => crate::opencode::client::find_binary().is_some(),
        Harness::Codex => crate::codex::CodexAdapter::discover().installed(),
    }
}

pub struct RoutingService<'a> {
    db: &'a Db,
}

impl<'a> RoutingService<'a> {
    pub fn new(db: &'a Db) -> Self {
        Self { db }
    }

    pub fn settings(&self) -> Result<RoutingSettings> {
        let default = RoutingSettings::default();
        let prefer_fallback_at = match setting(self.db, THRESHOLD_KEY)? {
            Some(v) => v.parse().with_context(|| format!("stored {THRESHOLD_KEY} {v:?}"))?,
            None => default.prefer_fallback_at,
        };
        let fallback_models = match setting(self.db, FALLBACKS_KEY)? {
            Some(v) => serde_json::from_str(&v).with_context(|| format!("stored {FALLBACKS_KEY}"))?,
            None => default.fallback_models,
        };
        Ok(RoutingSettings { prefer_fallback_at, fallback_models })
    }

    pub fn set_settings(&self, settings: &RoutingSettings) -> Result<RoutingSettings> {
        anyhow::ensure!((1..=100).contains(&settings.prefer_fallback_at), "the routing threshold is a share used between 1 and 100%, got {}", settings.prefer_fallback_at);
        let mut models: Vec<ModelRef> = Vec::new();
        for m in &settings.fallback_models {
            let model = ModelRef { harness: m.harness, model: m.model.trim().to_owned() };
            anyhow::ensure!(!model.model.is_empty(), "a fallback model needs a model id");
            if model.harness == Harness::Opencode {
                anyhow::ensure!(model.model.split_once('/').is_some_and(|(p, id)| !p.is_empty() && !id.is_empty()), "an OpenCode model is providerID/modelID, got {:?}", model.model);
            }
            if !models.contains(&model) {
                models.push(model);
            }
        }
        set_setting(self.db, THRESHOLD_KEY, &settings.prefer_fallback_at.to_string())?;
        set_setting(self.db, FALLBACKS_KEY, &serde_json::to_string(&models)?)?;
        self.settings()
    }

    /// Where routing stands at `now`. `current`: the model the asking session runs, to compare the
    /// fallbacks with in the guidance.
    pub fn state(&self, now: DateTime<Utc>, installed: &dyn Fn(Harness) -> bool, current: Option<&ModelRef>) -> Result<RoutingState> {
        let settings = self.settings()?;
        let usage = UsageWindowService::new(self.db).current(now)?;
        let facts = ModelFactsService::new(self.db).lookup()?;
        let fallbacks: Vec<Fallback> = settings.fallback_models.iter().map(|m| Fallback { model: m.clone(), installed: installed(m.harness), facts: facts.get(m) }).collect();
        // `usage` is most used first.
        let trigger = usage.iter().find(|w| w.used_percent.is_some_and(|u| u >= f64::from(settings.prefer_fallback_at))).cloned();
        let active = trigger.is_some() && fallbacks.iter().any(|f| f.installed);
        let current = current.map(|m| facts.get(m));
        let guidance = match (&trigger, active) {
            (Some(t), true) => guidance(t, fallbacks.iter().find(|f| f.installed).map(|f| &f.facts), current.as_ref()),
            _ => "Stay on the current provider.".to_owned(),
        };
        Ok(RoutingState { prefer_fallback_at: settings.prefer_fallback_at, active, trigger, usage, fallbacks, guidance })
    }
}

/// "Usage is at 86% of the 5-hour window (resets 15:40): prefer the fallback models below for new
/// child sessions; they are cheaper but slower (measured 22 tok/s vs 85 tok/s), so keep
/// latency-critical work on the current provider." Only what was measured is compared.
fn guidance(trigger: &UsageWindow, fallback: Option<&ModelFacts>, current: Option<&ModelFacts>) -> String {
    let resets = trigger
        .resets_at
        .as_deref()
        .and_then(|r| DateTime::parse_from_rfc3339(r).ok())
        .map(|r| format!(" (resets {})", r.with_timezone(&Local).format("%H:%M")))
        .unwrap_or_default();
    let mut text = format!("Usage is at {:.0}% of the {} window{resets}: prefer the fallback models below for new child sessions", trigger.used_percent.unwrap_or(0.0), trigger.kind.label());
    let pair = |f: fn(&ModelFacts) -> Option<f64>| fallback.and_then(f).zip(current.and_then(f));
    let cost = pair(ModelFacts::cost_per_m_output).map(|(fb, cur)| if fb < cur { "cheaper" } else { "not cheaper" });
    let speed = pair(ModelFacts::speed);
    let slower = speed.is_some_and(|(fb, cur)| fb < cur);
    let speed_text = speed.map(|(fb, cur)| format!("{} (measured {fb:.0} tok/s vs {cur:.0} tok/s)", if slower { "slower" } else { "as fast or faster" }));
    match (cost, speed_text) {
        (Some(cost), Some(speed)) => text += &format!("; they are {cost} {} {speed}", if (cost == "cheaper") == slower { "but" } else { "and" }),
        (Some(cost), None) => text += &format!("; they are {cost} (their speed is not measured yet)"),
        (None, Some(speed)) => text += &format!("; they are {speed}"),
        (None, None) => {}
    }
    text += if slower || speed.is_none() { ", so keep latency-critical work on the current provider." } else { "." };
    text + " spawn_session runs the first one when you name no model. Your Agent tool's subagents run on Claude models only, so send work meant for a fallback model through spawn_session."
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routing::types::{ListPrice, ModelTurn, UsageWindowKind};
    use crate::routing::windows::RateLimitReport;

    fn db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("t.db")).unwrap();
        db.migrate(crate::NAMESPACE, crate::MIGRATIONS).unwrap();
        (dir, db)
    }

    pub(crate) fn deepseek() -> ModelRef {
        ModelRef { harness: Harness::Opencode, model: "opencode-go/deepseek-v4.1".into() }
    }

    #[test]
    fn settings_default_to_off_at_80_and_are_checked() {
        let (_dir, db) = db();
        let svc = RoutingService::new(&db);
        assert_eq!(svc.settings().unwrap(), RoutingSettings { prefer_fallback_at: 80, fallback_models: vec![] });
        assert!(svc.set_settings(&RoutingSettings { prefer_fallback_at: 0, fallback_models: vec![] }).is_err());
        assert!(svc.set_settings(&RoutingSettings { prefer_fallback_at: 80, fallback_models: vec![ModelRef { harness: Harness::Opencode, model: "deepseek".into() }] }).is_err());
        let saved = svc.set_settings(&RoutingSettings { prefer_fallback_at: 70, fallback_models: vec![deepseek(), ModelRef { model: " opencode-go/deepseek-v4.1 ".into(), ..deepseek() }] }).unwrap();
        assert_eq!(saved, RoutingSettings { prefer_fallback_at: 70, fallback_models: vec![deepseek()] });
    }

    #[test]
    fn routing_is_active_at_the_threshold_with_an_installed_fallback_and_says_what_was_measured() {
        let (_dir, db) = db();
        let svc = RoutingService::new(&db);
        let windows = UsageWindowService::new(&db);
        let opus = ModelRef { harness: Harness::ClaudeCode, model: "claude-opus-5".into() };
        let all = |_: Harness| true;
        let now = Utc::now();
        let report = |u: f64| RateLimitReport { status: "allowed_warning", rate_limit_type: Some("five_hour"), resets_at: Some((now.timestamp() + 3600) as u64), utilization: Some(u), is_using_overage: None };

        // No fallback: never active, whatever the usage.
        windows.record_event(&report(0.95)).unwrap();
        let off = svc.state(now, &all, Some(&opus)).unwrap();
        assert_eq!((off.active, off.guidance.as_str(), off.trigger.map(|t| t.kind)), (false, "Stay on the current provider.", Some(UsageWindowKind::FiveHour)));

        svc.set_settings(&RoutingSettings { prefer_fallback_at: 80, fallback_models: vec![deepseek()] }).unwrap();
        windows.record_event(&report(0.79)).unwrap();
        let below = svc.state(now, &all, Some(&opus)).unwrap();
        assert_eq!((below.active, below.trigger.is_none(), below.guidance.as_str()), (false, true, "Stay on the current provider."));
        assert_eq!(below.fallbacks[0].facts.summary(), "not measured yet");

        windows.record_event(&report(0.86)).unwrap();
        let at = svc.state(now, &all, Some(&opus)).unwrap();
        assert!(at.active && at.routed_choices().count() == 1);
        assert!(at.guidance.starts_with("Usage is at 86% of the 5-hour window (resets "), "{}", at.guidance);
        assert!(at.guidance.contains("for new child sessions, so keep latency-critical work on the current provider."), "nothing measured, nothing compared: {}", at.guidance);
        // Not installed: nothing to route to.
        let none = svc.state(now, &|h| h == Harness::ClaudeCode, Some(&opus)).unwrap();
        assert_eq!((none.active, none.routed_choices().count(), none.fallbacks[0].installed), (false, 0, false));

        // Measured: cheaper but slower, with the numbers.
        let facts = ModelFactsService::new(&db);
        facts.record("s", Harness::ClaudeCode, &ModelTurn { model: opus.model.clone(), output_tokens: 8_500, cost_usd: Some(0.2), timed_output_tokens: 8_500, generation_ms: Some(100_000), ..Default::default() }).unwrap();
        facts.record("c", Harness::Opencode, &ModelTurn { model: deepseek().model, output_tokens: 2_200, cost_usd: Some(0.002), timed_output_tokens: 2_200, generation_ms: Some(100_000), ..Default::default() }).unwrap();
        let measured = svc.state(now, &all, Some(&opus)).unwrap();
        assert!(measured.guidance.contains("; they are cheaper but slower (measured 22 tok/s vs 85 tok/s), so keep latency-critical work on the current provider. spawn_session runs the first one"), "{}", measured.guidance);
        // A list price alone is no measured speed.
        facts.set_list_prices(Harness::Opencode, &[(deepseek().model, ListPrice { input_per_m: 0.3, output_per_m: 1.2 })]).unwrap();
        assert!(svc.state(now, &all, None).unwrap().guidance.contains("for new child sessions, so keep"));
    }
}
