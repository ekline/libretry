// Copyright (c) 2026 Erik Kline
// SPDX-License-Identifier: MIT

//! The [`Sequence`] convenience driver.

use core::iter::FusedIterator;
use core::time::Duration;

use crate::{compute, JitterSource, Params, State, Step, Termination};

/// Drives a retransmission schedule, threading [`State`] between
/// [`compute`] calls so the caller doesn't have to. It performs no I/O,
/// scheduling, or sleeping itself -- it only replaces the manual
/// state-threading in the caller pattern described in `SPEC.md` section 6:
///
/// ```
/// # use core::time::Duration;
/// # use libretry::{Params, Sequence};
/// # fn transmit(_msg: &str) {}
/// # fn wait_for_response(_timeout: Duration) -> bool { true }
/// # fn retransmit(_msg: &str) {}
/// let params = Params::new(Duration::from_secs(1)).with_max_retries(5);
/// let mut seq = Sequence::new(params, || 0.0);
///
/// transmit("hello");
/// for timeout in &mut seq {
///     if wait_for_response(timeout) {
///         break;
///     }
///     retransmit("hello");
/// }
/// if let Some(reason) = seq.reason() {
///     eprintln!("gave up: {reason:?}");
/// }
/// ```
///
/// Each [`next`](Iterator::next) calls [`compute`] once until it gives up.
/// The first `None` consumes jitter and records the rejected candidate and
/// [`reason`](Sequence::reason). Later calls return `None` without consuming
/// jitter or changing state.
pub struct Sequence<J> {
    params: Params,
    state: State,
    jitter: J,
    reason: Option<Termination>,
}

impl<J: JitterSource> Sequence<J> {
    /// Returns a `Sequence` starting from the zero [`State`], ready for
    /// its first [`next`](Iterator::next) call.
    pub fn new(params: Params, jitter: J) -> Self {
        Self::from_state(params, State::default(), jitter)
    }

    /// Starts an active sequence from a checkpoint. [`State`] records neither
    /// termination nor the position of the jitter source. To resume the same
    /// schedule, supply `jitter` positioned at the next value to consume.
    pub fn from_state(params: Params, state: State, jitter: J) -> Self {
        Self {
            params,
            state,
            jitter,
            reason: None,
        }
    }

    /// The current [`State`], including the rejected candidate after give-up.
    pub fn state(&self) -> State {
        self.state
    }

    /// Why iteration stopped, once it has. `None` until the underlying
    /// [`compute`] call returns [`Step::GiveUp`].
    pub fn reason(&self) -> Option<Termination> {
        self.reason
    }

    /// Re-keys the schedule for subsequent steps (`SPEC.md` section 5.5),
    /// most commonly in response to a server-advertised MRT. Accumulated
    /// [`State`] carries forward unchanged, and a `Sequence` that has
    /// already given up stays given up.
    pub fn set_params(&mut self, params: Params) {
        self.params = params;
    }
}

impl<J: JitterSource> Iterator for Sequence<J> {
    type Item = Duration;

    fn next(&mut self) -> Option<Duration> {
        if self.reason.is_some() {
            return None;
        }
        let step = compute(&self.params, self.state, &mut self.jitter);
        self.state = step.state();
        match step {
            Step::Wait { rt, .. } => Some(rt),
            Step::GiveUp { reason, .. } => {
                self.reason = Some(reason);
                None
            }
        }
    }
}

impl<J: JitterSource> FusedIterator for Sequence<J> {}
