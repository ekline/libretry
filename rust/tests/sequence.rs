// Copyright (c) 2026 Erik Kline
// SPDX-License-Identifier: MIT

//! Tests for the `Sequence` convenience driver.

use core::cell::Cell;
use core::iter::FusedIterator;
use core::time::Duration;

use libretry::{FixedJitter, Params, Sequence, State, Termination};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn sequence_basic() {
    let mut seq = Sequence::new(Params::new(ms(500)), || 0.0);
    let got: Vec<_> = seq.by_ref().take(3).collect();
    assert_eq!(got, [ms(500), ms(1000), ms(2000)]);
    assert_eq!(seq.state().retries, 3);
    assert_eq!(seq.reason(), None);
}

#[test]
fn sequence_is_fused_and_stops_consuming_jitter_after_give_up() {
    fn assert_fused(_: &impl FusedIterator) {}

    let calls = Cell::new(0);
    let params = Params::new(ms(1000)).with_max_retries(1);
    let mut seq = Sequence::new(params, || {
        calls.set(calls.get() + 1);
        0.0
    });
    assert_fused(&seq);
    assert_eq!(seq.next(), Some(ms(1000)));
    assert_eq!(calls.get(), 1);
    assert_eq!(seq.next(), None);
    assert_eq!(calls.get(), 2);
    let terminal = State {
        retries: 2,
        last_rt: ms(2000),
        elapsed: ms(3000),
    };
    assert_eq!(seq.state(), terminal);
    assert_eq!(seq.reason(), Some(Termination::MaxRetries));

    seq.set_params(Params::new(ms(1000)));
    assert_eq!(seq.next(), None);
    assert_eq!(seq.next(), None);
    assert_eq!(calls.get(), 2);
    assert_eq!(seq.state(), terminal);
    assert_eq!(seq.reason(), Some(Termination::MaxRetries));
}

#[test]
fn sequence_set_params_rekeys() {
    let params = Params::new(ms(1000)).with_max_interval(ms(5000));
    let mut seq = Sequence::new(params, || 0.0);
    assert_eq!(seq.by_ref().take(3).last(), Some(ms(4000)));
    seq.set_params(params.with_max_interval(ms(3000)));
    assert_eq!(seq.next(), Some(ms(3000)));
}

#[test]
fn from_state_resumes_with_the_supplied_jitter_position() {
    let params = Params::new(ms(100)).with_max_duration(ms(500));
    let mut original = Sequence::new(params, FixedJitter::new([0.5, -0.25, 0.0]));
    assert_eq!(original.next(), Some(ms(150)));
    let checkpoint = original.state();
    let mut resumed = Sequence::from_state(params, checkpoint, FixedJitter::new([-0.25, 0.0]));
    assert_eq!(resumed.state(), checkpoint);
    assert_eq!(resumed.reason(), None);
    for expected in [Some(ms(225)), None] {
        assert_eq!(resumed.next(), expected);
        assert_eq!(original.next(), expected);
        assert_eq!(resumed.state(), original.state());
        assert_eq!(resumed.reason(), original.reason());
    }
    assert_eq!(resumed.reason(), Some(Termination::MaxDuration));
}
