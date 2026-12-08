//! Failed turns and closed processes → the stop they are. Decided from typed fields only (the SDK's
//! error enum, the API status, the rate-limit event, the sidecar's close reason), never from text.
use super::types::{AssistantError, CloseReason, TurnFailure};
use cockpit_core::lifecycle::{from_unix, Retry, Stop};
use cockpit_core::types::{SessionState, StopCause};

/// The stop a failed turn is. `failure` is `None` for a harness that reports no detail (OpenCode):
/// a failed turn then is not retried. `error` is what the harness said, kept as the detail.
pub fn turn_stop(failure: Option<&TurnFailure>, error: Option<&str>) -> Stop {
    let detail = error.map(str::trim).filter(|e| !e.is_empty()).map(str::to_owned);
    let Some(f) = failure else { return Stop { cause: StopCause::TurnFailed, detail, retry: Retry::Never } };
    if f.interrupted {
        return Stop { cause: StopCause::UserInterrupt, detail: None, retry: Retry::Never };
    }
    let kind = f.assistant_error();
    let status = f.api_error_status;
    if f.rate_limited || kind == Some(AssistantError::RateLimit) || status == Some(429) {
        let retry = f.rate_limit_resets_at.and_then(from_unix).map(Retry::At).unwrap_or(Retry::Backoff);
        return Stop { cause: StopCause::RateLimited, detail, retry };
    }
    // The account has to be fixed by the user (signed in again, paid): trying again changes nothing.
    let account = matches!(kind, Some(AssistantError::AuthenticationFailed | AssistantError::OauthOrgNotAllowed | AssistantError::AccountOnHold | AssistantError::VerificationRequired | AssistantError::BillingError | AssistantError::CloudCredentialError))
        || matches!(status, Some(401 | 402 | 403));
    // The service failed for a moment: the same turn can go through later.
    let transient = matches!(kind, Some(AssistantError::Overloaded | AssistantError::ServerError)) || status.is_some_and(|s| s >= 500);
    let retry = if transient && !account { Retry::Backoff } else { Retry::Never };
    Stop { cause: StopCause::TurnFailed, detail, retry }
}

/// The stop a closed process is, given the state its session was in. `None`: nothing stopped (it was
/// hibernated at rest, or closed to be reopened at once). A session that was waiting for the user is
/// not retried: the answer resumes it.
pub fn close_stop(reason: CloseReason, state: Option<SessionState>, error: Option<&str>) -> Option<Stop> {
    let active = matches!(state, Some(SessionState::Working | SessionState::Waiting | SessionState::Background));
    let waiting = state == Some(SessionState::Waiting);
    let detail = |fallback: &str| Some(error.map(str::trim).filter(|e| !e.is_empty()).unwrap_or(fallback).to_owned());
    match reason {
        CloseReason::Idle | CloseReason::Cap | CloseReason::Rewind | CloseReason::Bypass => None,
        CloseReason::Close => active.then(|| Stop { cause: StopCause::UserInterrupt, detail: None, retry: Retry::Never }),
        CloseReason::Shutdown => active.then(|| Stop { cause: StopCause::AppStopped, detail: None, retry: if waiting { Retry::Never } else { Retry::Now } }),
        CloseReason::ProcessExit => Some(Stop { cause: StopCause::ProcessLost, detail: detail("the Claude Code process exited"), retry: if waiting { Retry::Never } else { Retry::Backoff } }),
        CloseReason::SidecarExit => Some(Stop { cause: StopCause::ProcessLost, detail: detail("the Claude sidecar exited"), retry: if waiting { Retry::Never } else { Retry::Backoff } }),
        // Why it went is unknown; the transition records a stop only if the row was still at work.
        CloseReason::Lost => Some(Stop { cause: StopCause::ProcessLost, detail: detail("its Claude Code process went away while the app was not following"), retry: if waiting { Retry::Never } else { Retry::Backoff } }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(f: impl FnOnce(&mut TurnFailure)) -> TurnFailure {
        let mut out = TurnFailure { subtype: Some("error_during_execution".into()), ..Default::default() };
        f(&mut out);
        out
    }

    #[test]
    fn each_failed_turn_is_classified_from_its_typed_fields() {
        let stop = |f: TurnFailure| turn_stop(Some(&f), Some("API Error: whatever the text says"));
        // A rejected limit: retried when it resets; without a reset time, backed off.
        let limited = stop(failure(|f| (f.rate_limited, f.rate_limit_resets_at) = (true, Some(1_796_742_000))));
        assert_eq!((limited.cause, limited.retry), (StopCause::RateLimited, Retry::At("2026-12-08T15:00:00Z".into())));
        assert_eq!(stop(failure(|f| f.api_error_status = Some(429))).retry, Retry::Backoff);
        assert_eq!(stop(failure(|f| f.assistant_error = Some("rate_limit".into()))).cause, StopCause::RateLimited);
        // The service failing for a moment is tried again; the account needing the user is not.
        assert_eq!(stop(failure(|f| f.assistant_error = Some("overloaded".into()))).retry, Retry::Backoff);
        assert_eq!(stop(failure(|f| f.api_error_status = Some(529))).retry, Retry::Backoff);
        for account in ["authentication_failed", "billing_error"] {
            let s = stop(failure(|f| (f.assistant_error, f.api_error_status) = (Some(account.into()), Some(500))));
            assert_eq!((s.cause, s.retry), (StopCause::TurnFailed, Retry::Never), "{account}");
        }
        assert_eq!(stop(failure(|f| f.api_error_status = Some(401))).retry, Retry::Never);
        // Limits the turn itself hit, an error this build does not know: not retried.
        assert_eq!(stop(failure(|f| f.subtype = Some("error_max_turns".into()))).retry, Retry::Never);
        assert_eq!(stop(failure(|f| f.assistant_error = Some("brand_new".into()))).retry, Retry::Never);
        // The user's own stop.
        let interrupted = stop(failure(|f| (f.interrupted, f.rate_limited) = (true, true)));
        assert_eq!((interrupted.cause, interrupted.detail), (StopCause::UserInterrupt, None));
        // The text is kept to show, and is never what decides.
        assert_eq!(stop(failure(|_| ())).detail.as_deref(), Some("API Error: whatever the text says"));
        assert_eq!(turn_stop(None, Some("boom")), Stop { cause: StopCause::TurnFailed, detail: Some("boom".into()), retry: Retry::Never });
    }

    #[test]
    fn a_closed_process_is_a_stop_only_when_work_was_going_on() {
        use SessionState::*;
        assert_eq!(close_stop(CloseReason::Idle, Some(Idle), None), None);
        assert_eq!(close_stop(CloseReason::Rewind, Some(Idle), None), None);
        assert_eq!(close_stop(CloseReason::Shutdown, Some(Idle), None), None);
        assert_eq!(close_stop(CloseReason::Shutdown, Some(Background), None).unwrap(), Stop { cause: StopCause::AppStopped, detail: None, retry: Retry::Now });
        assert_eq!(close_stop(CloseReason::Shutdown, Some(Waiting), None).unwrap().retry, Retry::Never, "the answer resumes it");
        let lost = close_stop(CloseReason::ProcessExit, Some(Working), Some("exited with code 1")).unwrap();
        assert_eq!((lost.cause, lost.detail.as_deref(), lost.retry), (StopCause::ProcessLost, Some("exited with code 1"), Retry::Backoff));
        assert_eq!(close_stop(CloseReason::SidecarExit, None, None).unwrap().detail.as_deref(), Some("the Claude sidecar exited"));
        assert_eq!(close_stop(CloseReason::Close, Some(Working), None).unwrap().cause, StopCause::UserInterrupt);
    }
}
