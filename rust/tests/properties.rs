// Copyright (c) 2026 Erik Kline
// SPDX-License-Identifier: MIT

//! Property-based tests for `compute` and `Sequence`.
//!
//! Run `PROPTEST_CASES=100000 cargo test --test properties` locally for a
//! deeper search than CI's default (256 cases per property).

use core::time::Duration;

use proptest::prelude::*;
use proptest::test_runner::FileFailurePersistence;

use libretry::{compute, FixedJitter, Params, Sequence, State, Step, Termination};

fn duration_strategy() -> impl Strategy<Value = Duration> {
    prop_oneof![
        4 => (any::<u64>(), 0..1_000_000_000u32).prop_map(|(s, ns)| Duration::new(s, ns)),
        2 => any::<u64>().prop_map(Duration::from_nanos),
        1 => Just(Duration::ZERO),
        1 => Just(Duration::MAX),
    ]
}

fn retries_strategy() -> impl Strategy<Value = u64> {
    prop_oneof![any::<u64>(), Just(0), Just(u64::MAX)]
}

fn jitter_strategy() -> impl Strategy<Value = f64> {
    prop_oneof![
        6 => -1.5..1.5f64,
        1 => Just(0.0),
        1 => Just(f64::NAN),
        1 => Just(f64::INFINITY),
        1 => Just(f64::NEG_INFINITY),
        1 => any::<u64>().prop_map(f64::from_bits),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_failure_persistence(
        FileFailurePersistence::WithSource("regressions"),
    ))]

    #[test]
    fn candidate_state_saturates_but_budget_checks_do_not(
        initial_rt in duration_strategy(),
        max_interval in prop::option::of(duration_strategy()),
        max_retries in prop::option::of(retries_strategy()),
        max_duration in prop::option::of(duration_strategy()),
        retries in retries_strategy(),
        last_rt in duration_strategy(),
        elapsed in duration_strategy(),
        jitter in jitter_strategy(),
    ) {
        let params = Params { initial_rt, max_interval, max_retries, max_duration };
        let prev = State { retries, last_rt, elapsed };
        let step = compute(&params, prev, &mut || jitter);
        let state = step.state();

        // Both mathematical totals fit in u128, even if neither fits in State.
        let count = u128::from(retries) + 1;
        let total = elapsed.as_nanos() + state.last_rt.as_nanos();
        prop_assert_eq!(state.retries, retries.saturating_add(1));
        prop_assert_eq!(state.elapsed.as_nanos(), total.min(Duration::MAX.as_nanos()));
        let expected = if max_retries.is_some_and(|n| count > u128::from(n)) {
            Step::GiveUp { reason: Termination::MaxRetries, state }
        } else if max_duration.is_some_and(|d| total > d.as_nanos()) {
            Step::GiveUp { reason: Termination::MaxDuration, state }
        } else {
            Step::Wait { rt: state.last_rt, state }
        };
        prop_assert_eq!(step, expected);
    }

    #[test]
    fn zero_and_nan_preserve_the_exact_base(
        initial_rt in duration_strategy(),
        max_interval in prop::option::of(duration_strategy()),
        retries in retries_strategy(),
        last_rt in duration_strategy(),
    ) {
        let params = Params { max_interval, ..Params::new(initial_rt) };
        let prev = State { retries, last_rt, ..State::default() };
        let base = if retries == 0 {
            initial_rt.as_nanos()
        } else {
            (2 * last_rt.as_nanos()).min(max_interval.unwrap_or(Duration::MAX).as_nanos())
        };
        for j in [0.0, -0.0, f64::NAN] {
            let step = compute(&params, prev, &mut || j);
            prop_assert_eq!(step.state().last_rt.as_nanos(), base);
        }
    }

    #[test]
    fn jitter_matches_std_rounding(base in duration_strategy(), j in jitter_strategy()) {
        let step = compute(&Params::new(base), State::default(), &mut || j);
        let nanos = base.as_nanos();
        let expected = if j == 0.0 || j.is_nan() || base.is_zero() {
            nanos
        } else {
            let b = nanos as f64;
            ((b + b * j).round() as u128).min(Duration::MAX.as_nanos())
        };
        prop_assert_eq!(step.state().last_rt.as_nanos(), expected);
    }

    #[test]
    fn sequence_matches_compute_through_give_up(
        initial_rt in duration_strategy(),
        max_interval in prop::option::of(duration_strategy()),
        max_duration in prop::option::of(duration_strategy()),
        limit in 0..=16u64,
        values in prop::collection::vec(jitter_strategy(), 0..=16),
    ) {
        let params = Params { initial_rt, max_interval, max_duration, max_retries: Some(limit) };
        let mut jitter = FixedJitter::new(values);
        let mut seq = Sequence::new(params, jitter.clone());
        let mut state = State::default();
        for _ in 0..=limit {
            let step = compute(&params, state, &mut jitter);
            state = step.state();
            let (timeout, reason) = match step {
                Step::Wait { rt, .. } => (Some(rt), None),
                Step::GiveUp { reason, .. } => (None, Some(reason)),
            };
            prop_assert_eq!(seq.next(), timeout);
            prop_assert_eq!(seq.state(), state);
            prop_assert_eq!(seq.reason(), reason);
            if reason.is_some() {
                break;
            }
        }
        prop_assert!(seq.reason().is_some());
    }
}
