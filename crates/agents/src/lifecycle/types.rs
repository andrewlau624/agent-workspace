use cockpit_core::text_enum;
use serde::{Deserialize, Serialize};
use strum::{Display, EnumString};

text_enum!(
    /// Why the sidecar closed a session's process (`closed.reason`, sidecar/claude/lifecycle.ts).
    /// `Idle`/`Cap`: hibernated at rest. `Rewind`/`Bypass`: closed to reopen at once. `Close`: asked to.
    /// `Shutdown`: the app is quitting. `ProcessExit`: the Claude Code process died. `SidecarExit`:
    /// the sidecar itself died (synthesized here for every session it hosted). `Lost`: the sidecar no
    /// longer hosts it and its `closed` event was among events this side fell behind on.
    CloseReason { Idle, Cap, Shutdown, Rewind, Bypass, Close, ProcessExit, SidecarExit, Lost }
);

impl CloseReason {
    /// Whether the close event carries what the session held (its queue, its running tasks). The
    /// ones synthesized here do not: what was mirrored from the session's events stays.
    pub fn reports_held(self) -> bool {
        !matches!(self, CloseReason::SidecarExit | CloseReason::Lost)
    }

    /// The sleep a hibernation leaves the session in (it reopens on the next send); `None` for every other close.
    pub fn sleep(self) -> Option<cockpit_core::types::SleepCause> {
        use cockpit_core::types::SleepCause;
        match self {
            CloseReason::Idle => Some(SleepCause::Idle),
            CloseReason::Cap => Some(SleepCause::Cap),
            CloseReason::Shutdown | CloseReason::Rewind | CloseReason::Bypass | CloseReason::Close | CloseReason::ProcessExit | CloseReason::SidecarExit | CloseReason::Lost => None,
        }
    }
}

text_enum!(
    /// Why a response failed: the SDK's `SDKAssistantMessageError`.
    AssistantError { AuthenticationFailed, OauthOrgNotAllowed, AccountOnHold, VerificationRequired, BillingError, RateLimit, Overloaded, InvalidRequest, ModelNotFound, ServerError, Unknown, MaxOutputTokens, CloudCredentialError }
);

/// How a turn that did not succeed ended, from the SDK's typed fields (`finished.failure`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TurnFailure {
    /// The result's subtype: error_during_execution | error_max_turns | error_max_budget_usd | ...
    #[serde(default)]
    pub subtype: Option<String>,
    #[serde(default)]
    pub terminal_reason: Option<String>,
    /// The HTTP status of the API error that ended the turn.
    #[serde(default)]
    pub api_error_status: Option<u16>,
    /// The `error` of the turn's last failed main-thread response, as the SDK names it. A value this
    /// build does not know is kept as text and treated as no information.
    #[serde(default)]
    pub assistant_error: Option<String>,
    /// A rate-limit event with status `rejected` came during the turn.
    #[serde(default)]
    pub rate_limited: bool,
    /// When that limit resets, unix seconds.
    #[serde(default)]
    pub rate_limit_resets_at: Option<u64>,
    /// The user interrupted the turn.
    #[serde(default)]
    pub interrupted: bool,
}

impl TurnFailure {
    pub fn assistant_error(&self) -> Option<AssistantError> {
        self.assistant_error.as_deref().and_then(|e| e.parse().ok())
    }
}
