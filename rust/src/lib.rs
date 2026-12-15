// Copyright (c) 2026 Erik Kline
// SPDX-License-Identifier: MIT

//! A protocol-independent, sans-I/O retransmission backoff calculator.
//!
//! The shape of the parameters and the doubling-with-jitter algorithm are
//! drawn from RFC 9915 section 15, but this crate has no DHCPv6, CoAP,
//! TLS, or other protocol-specific behavior: it is the arithmetic core
//! that any retransmitting protocol can wrap. It computes one
//! retransmission timeout per [`compute`] call, tracks scheduled (not
//! wall-clock) elapsed time for MRD enforcement, and reports termination
//! as part of its return value. It performs no I/O, scheduling,
//! sleeping, or randomness generation of its own -- callers supply a
//! [`JitterSource`].
//!
//! See `SPEC.md` at the repository root for the full design
//! specification.
#![no_std]
#![deny(missing_docs)]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::vec::Vec;
use core::time::Duration;

mod sequence;
pub use sequence::Sequence;

/// Describes an immutable retransmission schedule.
///
/// Pass a new `Params` to [`compute`] to re-key mid-sequence (e.g. when a
/// server advertises a new MRT); [`State`] carries forward unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Params {
    /// Nominal first retransmission timeout (RFC 9915 IRT), used as the
    /// base in the first `compute` call.
    pub initial_rt: Duration,

    /// Upper bound on the doubled base before jitter (RFC 9915 MRT).
    /// The initial timeout bypasses this cap. `None` means unbounded.
    pub max_interval: Option<Duration>,

    /// Give up once this many retransmissions have been scheduled
    /// (RFC 9915 MRC). `None` means unbounded; `Some(0)` means no
    /// retransmissions are permitted at all.
    pub max_retries: Option<u64>,

    /// Give up once cumulative scheduled elapsed time would exceed this
    /// (RFC 9915 MRD). `None` means unbounded.
    pub max_duration: Option<Duration>,
}

impl Params {
    /// Creates `Params` with `initial_rt` and every optional field
    /// unbounded, ready for `with_*` overrides:
    ///
    /// ```
    /// # use core::time::Duration;
    /// # use libretry::Params;
    /// let params = Params::new(Duration::from_secs(1))
    ///     .with_max_interval(Duration::from_secs(30))
    ///     .with_max_retries(10);
    /// ```
    #[must_use]
    pub const fn new(initial_rt: Duration) -> Self {
        Self {
            initial_rt,
            max_interval: None,
            max_retries: None,
            max_duration: None,
        }
    }

    /// Sets `max_interval` (RFC 9915 MRT), the upper bound on the
    /// pre-jitter base interval after the first call.
    #[must_use]
    pub const fn with_max_interval(mut self, max_interval: Duration) -> Self {
        self.max_interval = Some(max_interval);
        self
    }

    /// Sets `max_retries` (RFC 9915 MRC), the retry budget. `0` permits no
    /// retransmissions at all.
    #[must_use]
    pub const fn with_max_retries(mut self, max_retries: u64) -> Self {
        self.max_retries = Some(max_retries);
        self
    }

    /// Sets `max_duration` (RFC 9915 MRD), the cumulative scheduled-time
    /// budget.
    #[must_use]
    pub const fn with_max_duration(mut self, max_duration: Duration) -> Self {
        self.max_duration = Some(max_duration);
        self
    }
}

/// History carried between [`compute`] calls.
///
/// The [`Default`] value is the initial state, which the caller passes
/// for the first call. States may be freely constructed and serialized
/// by callers. The state returned on [`Step::GiveUp`] includes the rejected
/// candidate, even though the caller must not wait or retransmit for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct State {
    /// Number of candidates computed, saturating at `u64::MAX`.
    /// Only zero selects the initial timeout.
    pub retries: u64,

    /// Most recently computed RT. Once computed, a zero RT stays zero
    /// on subsequent calls, regardless of jitter.
    pub last_rt: Duration,

    /// Sum of candidate RTs, saturating at [`Duration::MAX`].
    pub elapsed: Duration,
}

/// Give-up reasons returned by [`compute`]. More variants may be added in
/// a minor release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Termination {
    /// The configured `max_retries` (RFC 9915 MRC) was exhausted.
    MaxRetries,
    /// The configured `max_duration` (RFC 9915 MRD) was exceeded.
    MaxDuration,
}

/// The result of a [`compute`] call: either a wait instruction or a
/// terminal give-up signal. Carries the updated [`State`] in both cases.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum Step {
    /// Wait `rt` before retransmitting.
    Wait {
        /// The computed retransmission timeout.
        rt: Duration,
        /// The updated state.
        state: State,
    },
    /// Give up; do not retransmit again.
    GiveUp {
        /// Why the caller should give up.
        reason: Termination,
        /// The updated state, including the rejected candidate.
        state: State,
    },
}

impl Step {
    /// Returns the updated [`State`], regardless of variant.
    pub fn state(&self) -> State {
        match *self {
            Step::Wait { state, .. } | Step::GiveUp { state, .. } => state,
        }
    }
}

/// Supplies the multiplier applied to a candidate base RT to produce the
/// actual RT.
///
/// The library is agnostic to the distribution; bounds, shape, and bias
/// are entirely the source's concern. For example, for DHCPv6 the source
/// would yield uniform values in `[-0.1, +0.1]`.
pub trait JitterSource {
    /// Returns the multiplier for the next [`compute`] call.
    fn next_jitter(&mut self) -> f64;
}

impl<F: FnMut() -> f64> JitterSource for F {
    fn next_jitter(&mut self) -> f64 {
        self()
    }
}

/// Replays a fixed sequence of jitter values. Once exhausted, it keeps
/// repeating the last value forever (or `0.0`, if it was constructed with
/// no values at all) rather than silently switching to unjittered
/// behavior.
///
/// Used for deterministic testing and conformance vector replay.
#[derive(Debug, Clone, Default)]
pub struct FixedJitter {
    values: Vec<f64>,
    next: usize,
}

impl FixedJitter {
    /// Creates a `FixedJitter` that replays `values` in order.
    pub fn new(values: impl Into<Vec<f64>>) -> Self {
        Self {
            values: values.into(),
            next: 0,
        }
    }
}

impl JitterSource for FixedJitter {
    fn next_jitter(&mut self) -> f64 {
        if self.values.is_empty() {
            return 0.0;
        }
        let idx = self.next.min(self.values.len() - 1);
        let v = self.values[idx];
        if self.next < self.values.len() {
            self.next += 1;
        }
        v
    }
}

/// Computes one candidate timeout, consuming exactly one jitter value even
/// when returning [`Step::GiveUp`]. Both variants include the candidate in
/// their state, but only [`Step::Wait`] authorizes a retransmission.
///
/// The first base is `initial_rt`; later bases double the previous timeout
/// and apply `max_interval` before jitter. A zero base stays zero. Zero and
/// NaN jitter preserve the base exactly. Otherwise `base + base * jitter` is
/// evaluated in `f64` nanoseconds, rounded to nearest (ties away from zero)
/// and clamped to the range of [`Duration`].
///
/// Meeting a budget exactly is allowed. Exceeding it, even by overflowing
/// the stored count or elapsed time, is not. The retry limit takes precedence.
///
/// See `SPEC.md` section 5 for the full algorithm description.
pub fn compute<J: JitterSource + ?Sized>(params: &Params, prev: State, jitter: &mut J) -> Step {
    let rt = apply_jitter(select_base(params, &prev), jitter.next_jitter());
    let elapsed = prev.elapsed.checked_add(rt);
    let state = State {
        retries: prev.retries.saturating_add(1),
        last_rt: rt,
        elapsed: elapsed.unwrap_or(Duration::MAX),
    };

    // Saturated state cannot distinguish reaching a maximum from exceeding it.
    if params
        .max_retries
        .is_some_and(|limit| prev.retries >= limit)
    {
        Step::GiveUp {
            reason: Termination::MaxRetries,
            state,
        }
    } else if params
        .max_duration
        .is_some_and(|limit| elapsed.map_or(true, |sum| sum > limit))
    {
        Step::GiveUp {
            reason: Termination::MaxDuration,
            state,
        }
    } else {
        Step::Wait { rt, state }
    }
}

/// Implements SPEC.md section 5.1.
fn select_base(params: &Params, prev: &State) -> Duration {
    if prev.retries == 0 {
        return params.initial_rt;
    }
    prev.last_rt
        .saturating_mul(SCALE_FACTOR)
        .min(params.max_interval.unwrap_or(Duration::MAX))
}

fn apply_jitter(base: Duration, j: f64) -> Duration {
    // Avoid losing low bits to f64, and avoid 0 * infinity.
    if base.is_zero() || j == 0.0 || j.is_nan() {
        return base;
    }

    // Factoring this as base * (1 + j) changes rounding (SPEC.md §5.2).
    let base = base.as_nanos() as f64;
    let rt = base + base * j;
    if rt <= 0.0 {
        return Duration::ZERO;
    }
    let whole = rt as u128;
    if whole >= Duration::MAX.as_nanos() {
        return Duration::MAX;
    }

    // Adding 0.5 before truncation can change an already integral odd f64.
    let nanos = whole + u128::from(rt - whole as f64 >= 0.5);
    const NANOS_PER_SEC: u128 = 1_000_000_000;
    Duration::new(
        (nanos / NANOS_PER_SEC) as u64,
        (nanos % NANOS_PER_SEC) as u32,
    )
}

// Intervals double before capping and jitter (SPEC.md §5.1).
const SCALE_FACTOR: u32 = 2;

#[cfg(feature = "rand")]
mod uniform {
    use super::JitterSource;
    use rand_core::RngCore;

    /// Wraps a PRNG and returns uniform values in `[-factor, +factor]`.
    ///
    /// Enabled by the `rand` feature. Depends only on `rand_core::RngCore`
    /// rather than a specific generator, so callers may plug in any
    /// `rand`-ecosystem RNG (or a custom one).
    #[derive(Debug, Clone, Copy)]
    pub struct UniformJitter<R> {
        rng: R,
        factor: f64,
    }

    impl<R: RngCore> UniformJitter<R> {
        /// Creates a `UniformJitter` using `rng` and the given bound.
        pub fn new(rng: R, factor: f64) -> Self {
            Self { rng, factor }
        }

        fn next_f64(&mut self) -> f64 {
            // 53 bits of randomness, matching f64's mantissa precision.
            let hi53 = self.rng.next_u64() >> 11;
            hi53 as f64 / (1u64 << 53) as f64
        }
    }

    impl<R: RngCore> JitterSource for UniformJitter<R> {
        fn next_jitter(&mut self) -> f64 {
            -self.factor + self.next_f64() * 2.0 * self.factor
        }
    }
}

#[cfg(feature = "rand")]
pub use uniform::UniformJitter;
