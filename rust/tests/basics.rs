// Copyright (c) 2026 Erik Kline
// SPDX-License-Identifier: MIT

//! Public API and arithmetic boundary tests.

use core::time::Duration;
use libretry::{compute, FixedJitter, JitterSource, Params, State, Step, Termination};

const fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn wait(params: Params, prev: State, jitter: f64) -> State {
    match compute(&params, prev, &mut || jitter) {
        Step::Wait { rt, state } => {
            assert_eq!(rt, state.last_rt);
            state
        }
        other => panic!("expected Wait, got {other:?}"),
    }
}

fn jittered(base: Duration, jitter: f64) -> Duration {
    wait(Params::new(base), State::default(), jitter).last_rt
}

#[test]
fn doubling_and_rekey_mid_sequence() {
    let params = Params::new(ms(1000));
    let mut state = State::default();
    for want in [ms(1000), ms(2000), ms(4000), ms(8000)] {
        state = wait(params, state, 0.0);
        assert_eq!(state.last_rt, want);
    }
    let capped = params.with_max_interval(ms(3000));
    for _ in 0..2 {
        state = wait(capped, state, 0.0);
        assert_eq!(state.last_rt, ms(3000));
    }
}

#[test]
fn interval_cap_skips_initial_base_and_precedes_jitter() {
    let params = Params::new(ms(1000)).with_max_interval(ms(500));
    let first = wait(params, State::default(), 0.1);
    assert_eq!(first.last_rt, ms(1100));
    assert_eq!(wait(params, first, 0.1).last_rt, ms(550));
}

#[test]
fn zero_timeout_is_absorbing_not_a_restart() {
    let params = Params::new(ms(1000));
    for j in [-1.5, -1.0, f64::NEG_INFINITY] {
        let first = wait(params, State::default(), j);
        assert_eq!(first.last_rt, Duration::ZERO);
        assert_eq!(first.elapsed, Duration::ZERO);
        for next in [0.5, f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
            assert_eq!(wait(params, first, next).last_rt, Duration::ZERO);
        }
    }
}

#[test]
fn zero_and_nan_preserve_every_nanosecond() {
    for base in [
        Duration::from_nanos((1 << 52) + 1),
        Duration::from_nanos((1 << 53) + 1),
        Duration::new(u64::MAX, 123_456_789),
        Duration::MAX,
    ] {
        for j in [0.0, -0.0, f64::NAN] {
            assert_eq!(jittered(base, j), base);
        }
    }
}

#[test]
fn jitter_rounds_to_nearest_nanosecond_with_ties_up() {
    let ns = Duration::from_nanos;
    assert_eq!(jittered(ns(1), -0.75), ns(0));
    assert_eq!(jittered(ns(1), -0.5), ns(1));
    assert_eq!(jittered(ns(1), 0.5), ns(2));
    assert_eq!(jittered(ns(1), 0.75), ns(2));
    // 5 + 5 * -0.9 is exactly 0.5; 5 * (1 - 0.9) is just below it.
    assert_eq!(jittered(ns(5), -0.9), ns(1));
    // At this magnitude, adding 0.5 would round an odd integer up to even.
    assert_eq!(jittered(ns(1 << 52), f64::EPSILON), ns((1 << 52) + 1));
}

#[test]
fn jitter_uses_the_full_duration_range() {
    let wide = Duration::from_secs(1 << 40);
    assert_eq!(jittered(wide, 0.5), wide + wide / 2);
    assert_eq!(jittered(wide, -0.5), wide / 2);
    for j in [1.0, f64::MAX, f64::INFINITY] {
        assert_eq!(jittered(Duration::from_secs(1 << 63), j), Duration::MAX);
    }
}

#[test]
fn zero_retry_budget_still_consumes_jitter_and_records_candidate() {
    let params = Params::new(ms(1000)).with_max_retries(0);
    let mut calls = 0;
    let step = compute(&params, State::default(), &mut || {
        calls += 1;
        0.25
    });
    assert_eq!(calls, 1);
    assert_eq!(
        step,
        Step::GiveUp {
            reason: Termination::MaxRetries,
            state: State {
                retries: 1,
                last_rt: ms(1250),
                elapsed: ms(1250)
            },
        }
    );
}

#[test]
fn duration_budget_includes_the_candidate_and_allows_equality() {
    let params = Params::new(ms(1000)).with_max_duration(ms(3000));
    let first = wait(params, State::default(), 0.0);
    let second = wait(params, first, 0.0);
    assert_eq!(second.elapsed, ms(3000));
    assert_eq!(
        compute(&params, second, &mut || 0.0),
        Step::GiveUp {
            reason: Termination::MaxDuration,
            state: State {
                retries: 3,
                last_rt: ms(4000),
                elapsed: ms(7000)
            },
        }
    );
}

#[test]
fn first_timeout_can_exceed_duration_budget() {
    let params = Params::new(ms(1000)).with_max_duration(ms(500));
    assert!(matches!(
        compute(&params, State::default(), &mut || 0.0),
        Step::GiveUp {
            reason: Termination::MaxDuration,
            ..
        }
    ));
}

#[test]
fn maximum_budgets_distinguish_equality_from_overflow() {
    let unbounded = Params::new(ms(1));
    let duration_only = unbounded.with_max_duration(Duration::MAX);
    let both = duration_only.with_max_retries(u64::MAX);
    let prev = State {
        retries: u64::MAX - 1,
        last_rt: ms(1),
        elapsed: Duration::MAX - ms(2),
    };
    let at_limit = wait(both, prev, 0.0);
    assert_eq!(at_limit.retries, u64::MAX);
    assert_eq!(at_limit.elapsed, Duration::MAX);

    let saturated = State {
        last_rt: ms(4),
        ..at_limit
    };
    assert_eq!(wait(unbounded, at_limit, 0.0), saturated);
    assert_eq!(
        compute(&duration_only, at_limit, &mut || 0.0),
        Step::GiveUp {
            reason: Termination::MaxDuration,
            state: saturated
        }
    );
    // Both budgets overflow; retry exhaustion takes precedence.
    assert_eq!(
        compute(&both, at_limit, &mut || 0.0),
        Step::GiveUp {
            reason: Termination::MaxRetries,
            state: saturated
        }
    );
    assert_eq!(wait(duration_only, at_limit, -1.0).elapsed, Duration::MAX);
}

#[test]
fn doubling_saturates_before_applying_the_cap() {
    let params = Params::new(Duration::from_secs(1 << 63));
    let first = wait(params, State::default(), 0.0);
    let second = wait(params, first, 0.0);
    assert_eq!(second.last_rt, Duration::MAX);
    assert_eq!(second.elapsed, Duration::MAX);
    let cap = Duration::MAX - Duration::from_nanos(1);
    assert_eq!(wait(params.with_max_interval(cap), first, 0.0).last_rt, cap);
}

#[test]
fn fixed_jitter_exhaustion_repeats_last_value() {
    let mut fj = FixedJitter::new(vec![0.5, -0.25]);
    assert_eq!(fj.next_jitter(), 0.5);
    for _ in 0..3 {
        assert_eq!(fj.next_jitter(), -0.25);
    }
}

#[test]
fn fixed_jitter_empty_returns_zero() {
    let mut fj = FixedJitter::new(Vec::new());
    for _ in 0..3 {
        assert_eq!(fj.next_jitter(), 0.0);
    }
}

#[test]
fn fixed_jitter_accepts_vec_or_slice() {
    let mut from_vec = FixedJitter::new(vec![1.0, 2.0]);
    let mut from_slice = FixedJitter::new([1.0, 2.0].as_slice());
    assert_eq!(from_vec.next_jitter(), from_slice.next_jitter());
}

#[test]
fn params_new_defaults_to_unbounded() {
    let params = Params::new(ms(1000));
    assert_eq!(params.max_interval, None);
    assert_eq!(params.max_retries, None);
    assert_eq!(params.max_duration, None);
}

#[test]
fn params_builders_work_in_constants() {
    const PARAMS: Params = Params::new(ms(1000))
        .with_max_interval(ms(30_000))
        .with_max_retries(10)
        .with_max_duration(ms(60_000));
    assert_eq!(
        PARAMS,
        Params {
            initial_rt: ms(1000),
            max_interval: Some(ms(30_000)),
            max_retries: Some(10),
            max_duration: Some(ms(60_000)),
        }
    );
}
