use cockpit_core::text_enum;
use cockpit_core::types::Harness;
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

text_enum!(
    /// A plan usage window, named as the Claude Agent SDK names it: `rate_limit_info.rateLimitType`
    /// of a `rate_limit_event`, and the keys of `usage().rate_limits`.
    UsageWindowKind { FiveHour, SevenDay, SevenDayOpus, SevenDaySonnet, SevenDayOverageIncluded, SevenDayOauthApps, Overage }
);

impl UsageWindowKind {
    /// How the window reads in a sentence ("of the 5-hour window").
    pub fn label(self) -> &'static str {
        match self {
            UsageWindowKind::FiveHour => "5-hour",
            UsageWindowKind::SevenDay => "weekly",
            UsageWindowKind::SevenDayOpus => "weekly Opus",
            UsageWindowKind::SevenDaySonnet => "weekly Sonnet",
            UsageWindowKind::SevenDayOverageIncluded => "weekly with extra usage",
            UsageWindowKind::SevenDayOauthApps => "weekly apps",
            UsageWindowKind::Overage => "extra usage",
        }
    }
}

text_enum!(
    /// `rate_limit_info.status` of a `rate_limit_event`.
    LimitStatus { Allowed, AllowedWarning, Rejected }
);

text_enum!(
    /// Who decided the model a child session runs. `Agent`: the agent named it in `spawn_session`.
    /// `User`: picked on the approval card. `Profile`: the profile's pinned model. `Default`: the
    /// harness's own default. `Routed`: the app chose the first fallback model because usage was at
    /// or above the routing threshold.
    ModelSource { Agent, User, Profile, Default, Routed }
);

/// A model on a harness: what a fallback names, and what facts are kept per.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct ModelRef {
    pub harness: Harness,
    /// Claude Code: a model id or alias; OpenCode: `providerID/modelID`; Codex: a Codex model id.
    pub model: String,
}

/// One model's share of one finished turn, as the harness reported it (`UsageEvent::models`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ModelTurn {
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    /// What this turn cost on this model; `None` when the harness reports no cost.
    pub cost_usd: Option<f64>,
    /// Output tokens of the responses whose generation was timed (from their first to last stream event).
    pub timed_output_tokens: u64,
    /// How long those responses took to write; `None` when none was timed.
    pub generation_ms: Option<u64>,
}

/// What the recorded turns of one model add up to.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Measured {
    pub turns: u64,
    pub output_tokens: u64,
    /// All that was paid per million output tokens written (input and cache included), over the
    /// turns that reported a cost. `None`: no turn reported one.
    pub usd_per_m_output: Option<f64>,
    /// Output tokens per second while writing, over the timed responses. `None`: none was timed.
    pub tokens_per_second: Option<f64>,
    pub last_used: String,
}

/// The provider's published price (OpenCode's model metadata), US$ per million tokens.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct ListPrice {
    pub input_per_m: f64,
    pub output_per_m: f64,
}

/// What is known about a model from data: measured from its turns, and its list price. Both `None`:
/// not measured yet (never guessed).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelFacts {
    pub harness: Harness,
    pub model: String,
    pub measured: Option<Measured>,
    pub list_price: Option<ListPrice>,
}

impl ModelFacts {
    pub fn unknown(model: &ModelRef) -> Self {
        ModelFacts { harness: model.harness, model: model.model.clone(), measured: None, list_price: None }
    }

    pub fn speed(&self) -> Option<f64> {
        self.measured.as_ref().and_then(|m| m.tokens_per_second)
    }

    /// US$ per million output tokens: measured all-in when measured, else the list output price.
    pub fn cost_per_m_output(&self) -> Option<f64> {
        self.measured.as_ref().and_then(|m| m.usd_per_m_output).or(self.list_price.map(|p| p.output_per_m))
    }

    /// One line for an agent or a row: "85 tok/s, $14.20 per M output tokens (40 turns)".
    pub fn summary(&self) -> String {
        let speed = self.speed().map(|s| format!("{s:.0} tok/s"));
        let cost = match (self.measured.as_ref().and_then(|m| m.usd_per_m_output), self.list_price) {
            (Some(paid), _) => Some(format!("${paid:.2} per M output tokens all-in")),
            (None, Some(list)) => Some(format!("list price ${:.2} in / ${:.2} out per M tokens", list.input_per_m, list.output_per_m)),
            (None, None) => None,
        };
        let parts: Vec<String> = [speed, cost].into_iter().flatten().collect();
        match (parts.is_empty(), &self.measured) {
            (true, _) => "not measured yet".to_owned(),
            (false, Some(m)) => format!("{} (measured over {} turn{})", parts.join(", "), m.turns, if m.turns == 1 { "" } else { "s" }),
            (false, None) => format!("{}; speed not measured yet", parts.join(", ")),
        }
    }
}

/// The latest state of one plan usage window. A window whose reset time has passed reads as reset:
/// 0% used, no status, no reset time.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct UsageWindow {
    pub kind: UsageWindowKind,
    /// 0..100; `None` when the report gave no share.
    pub used_percent: Option<f64>,
    pub resets_at: Option<String>,
    pub status: Option<LimitStatus>,
    pub is_using_overage: Option<bool>,
    pub updated_at: String,
}

/// How child sessions move to cheaper models near the plan's limit (Settings → Usage).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RoutingSettings {
    /// Routing is active when a usage window is at or above this share used, 1..=100.
    pub prefer_fallback_at: u8,
    /// The models a child moves to, first preferred. Empty: routing is off.
    pub fallback_models: Vec<ModelRef>,
}

impl Default for RoutingSettings {
    fn default() -> Self {
        RoutingSettings { prefer_fallback_at: 80, fallback_models: Vec::new() }
    }
}

/// A fallback model with what is known about it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Fallback {
    #[serde(flatten)]
    pub model: ModelRef,
    /// Its harness is installed here, so a child can run it.
    pub installed: bool,
    pub facts: ModelFacts,
}

/// Where routing stands now: what `list_agents` tells the agent and Settings → Usage shows.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RoutingState {
    pub prefer_fallback_at: u8,
    /// A fallback is configured and some window is at or above the threshold.
    pub active: bool,
    /// The most used window at or above the threshold, when one is.
    pub trigger: Option<UsageWindow>,
    pub usage: Vec<UsageWindow>,
    pub fallbacks: Vec<Fallback>,
    /// One plain sentence for the agent.
    pub guidance: String,
}

impl RoutingState {
    /// The first installed fallback, with the choice that records why: what a child runs when
    /// routing is active and nothing chose its model. `None` when routing is not active.
    pub fn routed_choices(&self) -> impl Iterator<Item = (&ModelRef, ModelChoice)> {
        let trigger = self.trigger.as_ref().filter(|_| self.active);
        trigger.into_iter().flat_map(move |t| {
            self.fallbacks.iter().filter(|f| f.installed).map(move |f| (&f.model, ModelChoice { source: ModelSource::Routed, window: Some(t.kind), used_percent: t.used_percent }))
        })
    }
}

/// Why a child runs the model it runs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ModelChoice {
    pub source: ModelSource,
    /// `Routed`: the window that was at or above the threshold, and how much of it was used.
    #[serde(default)]
    pub window: Option<UsageWindowKind>,
    #[serde(default)]
    pub used_percent: Option<f64>,
}

impl ModelChoice {
    pub fn by(source: ModelSource) -> Self {
        ModelChoice { source, window: None, used_percent: None }
    }
}
