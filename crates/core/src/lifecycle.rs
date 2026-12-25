use crate::UnixMillis;
use vstd::prelude::*;

verus! {

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub enum ExecutionMode {
    DryRun,
    Live,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub enum Submission {
    Ready,
    DryRun,
    Sending { attempted_at: UnixMillis },
    Unknown { attempted_at: UnixMillis, first_absence: Option<UnixMillis> },
    Accepted { broker_id: i64 },
    Rejected,
    Absent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub enum LifecycleError {
    Conflict,
    AlreadyClaimed,
    Expired,
    InvalidTransition,
    InvalidEvidence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub enum Claim {
    New(Submission),
    Replay(Submission),
}

/// Existing is the persisted result for the same idempotency key. Its boolean
/// records whether the persisted preview and immutable intent match this request.
pub open spec fn claim_spec(
    existing: Option<(bool, Submission)>,
    claimed: bool,
    expires_at: UnixMillis,
    now: UnixMillis,
    mode: ExecutionMode,
) -> Result<Claim, LifecycleError> {
    match existing {
        Some((true, Submission::Ready)) => Err(LifecycleError::AlreadyClaimed),
        Some((true, state)) => Ok(Claim::Replay(state)),
        Some((false, _)) => Err(LifecycleError::Conflict),
        None if claimed => Err(LifecycleError::AlreadyClaimed),
        None if now >= expires_at => Err(LifecycleError::Expired),
        None if mode == ExecutionMode::Live => Ok(Claim::New(Submission::Ready)),
        None => Ok(Claim::New(Submission::DryRun)),
    }
}

/// Commit the new state and preview claim in one transaction. A replay can
/// observe a durable result but cannot start a send from a stored Ready state.
pub fn claim_preview(
    existing: Option<(bool, Submission)>,
    claimed: bool,
    expires_at: UnixMillis,
    now: UnixMillis,
    mode: ExecutionMode,
) -> (out: Result<Claim, LifecycleError>)
    ensures
        out == claim_spec(existing, claimed, expires_at, now, mode),
        out != Ok(Claim::Replay(Submission::Ready)),
{
    match existing {
        Some((true, Submission::Ready)) => Err(LifecycleError::AlreadyClaimed),
        Some((true, state)) => Ok(Claim::Replay(state)),
        Some((false, _)) => Err(LifecycleError::Conflict),
        None if claimed => Err(LifecycleError::AlreadyClaimed),
        None if now >= expires_at => Err(LifecycleError::Expired),
        None if mode == ExecutionMode::Live => Ok(Claim::New(Submission::Ready)),
        None => Ok(Claim::New(Submission::DryRun)),
    }
}

pub open spec fn begin_send_spec(state: Submission, now: UnixMillis) -> Result<
    Submission,
    LifecycleError,
> {
    if state == Submission::Ready {
        Ok(Submission::Sending { attempted_at: now })
    } else {
        Err(LifecycleError::InvalidTransition)
    }
}

/// Atomically consume the durable Ready state and commit Sending before
/// contacting the broker. Only the caller that commits the transition may send.
pub fn begin_send(state: Submission, now: UnixMillis) -> (out: Result<Submission, LifecycleError>)
    ensures
        out == begin_send_spec(state, now),
{
    if state == Submission::Ready {
        Ok(Submission::Sending { attempted_at: now })
    } else {
        Err(LifecycleError::InvalidTransition)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub enum SendOutcome {
    Accepted(i64),
    Rejected,
    Unknown,
}

pub open spec fn outcome_spec(state: Submission, outcome: SendOutcome) -> Result<
    Submission,
    LifecycleError,
> {
    match state {
        Submission::Sending { attempted_at } => match outcome {
            SendOutcome::Accepted(broker_id) if broker_id > 0 => Ok(
                Submission::Accepted { broker_id },
            ),
            SendOutcome::Rejected => Ok(Submission::Rejected),
            _ => Ok(Submission::Unknown { attempted_at, first_absence: None }),
        },
        _ => Err(LifecycleError::InvalidTransition),
    }
}

/// Use Unknown when recovering a persisted send without a durable outcome.
pub fn record_outcome(state: Submission, outcome: SendOutcome) -> (out: Result<
    Submission,
    LifecycleError,
>)
    ensures
        out == outcome_spec(state, outcome),
{
    match state {
        Submission::Sending { attempted_at } => match outcome {
            SendOutcome::Accepted(broker_id) if broker_id > 0 => Ok(
                Submission::Accepted { broker_id },
            ),
            SendOutcome::Rejected => Ok(Submission::Rejected),
            _ => Ok(Submission::Unknown { attempted_at, first_absence: None }),
        },
        _ => Err(LifecycleError::InvalidTransition),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub enum Reconciliation {
    Inconclusive,
    UniqueMatch(i64),
    CompleteNoMatch { scanned_at: UnixMillis },
}

pub const ABSENCE_DELAY_MS: i128 = 300_000;

pub open spec fn reconcile_spec(state: Submission, evidence: Reconciliation) -> Result<
    Submission,
    LifecycleError,
> {
    match state {
        Submission::Unknown { attempted_at, first_absence } => match evidence {
            Reconciliation::Inconclusive => Ok(
                Submission::Unknown { attempted_at, first_absence: None },
            ),
            Reconciliation::UniqueMatch(broker_id) if broker_id > 0 => Ok(
                Submission::Accepted { broker_id },
            ),
            Reconciliation::UniqueMatch(_) => Err(LifecycleError::InvalidEvidence),
            Reconciliation::CompleteNoMatch { scanned_at } => {
                if scanned_at < attempted_at {
                    Err(LifecycleError::InvalidEvidence)
                } else if scanned_at - attempted_at < ABSENCE_DELAY_MS {
                    Ok(state)
                } else {
                    match first_absence {
                        None => Ok(
                            Submission::Unknown { attempted_at, first_absence: Some(scanned_at) },
                        ),
                        Some(first) if first - attempted_at < ABSENCE_DELAY_MS || scanned_at
                            < first => Err(LifecycleError::InvalidEvidence),
                        Some(first) if scanned_at - first >= ABSENCE_DELAY_MS => Ok(
                            Submission::Absent,
                        ),
                        Some(_) => Ok(state),
                    }
                }
            },
        },
        _ => Err(LifecycleError::InvalidTransition),
    }
}

/// Call after the host validates history completeness and match uniqueness.
/// Absent is terminal for this intent. A new intent requires a new preview.
pub fn reconcile(state: Submission, evidence: Reconciliation) -> (out: Result<
    Submission,
    LifecycleError,
>)
    ensures
        out == reconcile_spec(state, evidence),
        out != Ok(Submission::Ready),
{
    match state {
        Submission::Unknown { attempted_at, first_absence } => match evidence {
            Reconciliation::Inconclusive => Ok(
                Submission::Unknown { attempted_at, first_absence: None },
            ),
            Reconciliation::UniqueMatch(broker_id) if broker_id > 0 => Ok(
                Submission::Accepted { broker_id },
            ),
            Reconciliation::UniqueMatch(_) => Err(LifecycleError::InvalidEvidence),
            Reconciliation::CompleteNoMatch { scanned_at } => {
                if scanned_at < attempted_at {
                    Err(LifecycleError::InvalidEvidence)
                } else if scanned_at as i128 - (attempted_at as i128) < ABSENCE_DELAY_MS {
                    Ok(state)
                } else {
                    match first_absence {
                        None => Ok(
                            Submission::Unknown { attempted_at, first_absence: Some(scanned_at) },
                        ),
                        Some(first) if first as i128 - (attempted_at as i128) < ABSENCE_DELAY_MS
                            || scanned_at < first => Err(LifecycleError::InvalidEvidence),
                        Some(first) if scanned_at as i128 - (first as i128)
                            >= ABSENCE_DELAY_MS => Ok(Submission::Absent),
                        Some(_) => Ok(state),
                    }
                }
            },
        },
        _ => Err(LifecycleError::InvalidTransition),
    }
}

pub enum LifecycleAction {
    Begin(UnixMillis),
    Outcome(SendOutcome),
    Reconcile(Reconciliation),
}

pub open spec fn committed_step(state: Submission, action: LifecycleAction) -> Submission {
    let result = match action {
        LifecycleAction::Begin(now) => begin_send_spec(state, now),
        LifecycleAction::Outcome(outcome) => outcome_spec(state, outcome),
        LifecycleAction::Reconcile(evidence) => reconcile_spec(state, evidence),
    };
    match result {
        Ok(next) => next,
        Err(_) => state,
    }
}

pub open spec fn send_committed(state: Submission, action: LifecycleAction) -> bool {
    action is Begin && begin_send_spec(state, action->Begin_0).is_ok()
}

pub open spec fn trace_state(
    initial: Submission,
    actions: Seq<LifecycleAction>,
    n: nat,
) -> Submission
    decreases n,
{
    if n == 0 {
        initial
    } else {
        committed_step(trace_state(initial, actions, (n - 1) as nat), actions[n - 1])
    }
}

pub open spec fn trace_sends(initial: Submission, actions: Seq<LifecycleAction>, n: nat) -> nat
    decreases n,
{
    if n == 0 {
        0
    } else {
        let prior = (n - 1) as nat;
        trace_sends(initial, actions, prior) + if send_committed(
            trace_state(initial, actions, prior),
            actions[n - 1],
        ) {
            1nat
        } else {
            0nat
        }
    }
}

/// Durable transitions for a single preview claim. A failed transition leaves
/// the state unchanged. Each broker send consumes one committed Begin.
pub proof fn lifecycle_trace_safety(initial: Submission, actions: Seq<LifecycleAction>, n: nat)
    requires
        n <= actions.len(),
    ensures
        trace_sends(initial, actions, n) <= 1,
        initial != Submission::Ready ==> trace_sends(initial, actions, n) == 0,
        trace_state(initial, actions, n) == Submission::Ready ==> initial == Submission::Ready
            && trace_sends(initial, actions, n) == 0,
        initial == Submission::DryRun ==> trace_state(initial, actions, n) == Submission::DryRun,
    decreases n,
{
    if n > 0 {
        lifecycle_trace_safety(initial, actions, (n - 1) as nat);
        let state = trace_state(initial, actions, (n - 1) as nat);
        let action = actions[n - 1];
        match action {
            LifecycleAction::Begin(_) => {},
            LifecycleAction::Outcome(_) => {},
            LifecycleAction::Reconcile(_) => {},
        }
    }
}

/// Every suffix starting from Unknown has zero sends, including after either
/// reconciliation outcome. Restart recovery is an Outcome(Unknown) action.
pub proof fn unknown_never_resends(state: Submission, future: Seq<LifecycleAction>)
    requires
        state is Unknown,
    ensures
        trace_sends(state, future, future.len()) == 0,
{
    lifecycle_trace_safety(state, future, future.len());
}

} // verus!
