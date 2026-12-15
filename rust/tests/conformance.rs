// Copyright (c) 2026 Erik Kline
// SPDX-License-Identifier: MIT

//! Replay the shared schedules and compare complete steps at nanosecond precision.

use std::fs;
use std::path::Path;
use std::time::Duration;

use libretry::{compute, FixedJitter, Params, State, Step, Termination};
use serde::Deserialize;

#[derive(Deserialize)]
struct Vector {
    phases: Vec<Phase>,
}

#[derive(Deserialize)]
struct Phase {
    params: VectorParams,
    jitter: Vec<f64>,
    expected: Vec<Expected>,
}

#[derive(Deserialize)]
struct VectorParams {
    initial_rt_ms: u64,
    max_interval_ms: Option<u64>,
    max_retries: Option<u64>,
    max_duration_ms: Option<u64>,
}

impl From<VectorParams> for Params {
    fn from(p: VectorParams) -> Self {
        Self {
            initial_rt: Duration::from_millis(p.initial_rt_ms),
            max_interval: p.max_interval_ms.map(Duration::from_millis),
            max_retries: p.max_retries,
            max_duration: p.max_duration_ms.map(Duration::from_millis),
        }
    }
}

#[derive(Deserialize)]
struct Expected {
    #[serde(flatten)]
    action: Action,
    retries: u64,
    last_rt_ns: u64,
    elapsed_ns: u64,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Action {
    Wait { rt_ns: u64 },
    GiveUp { reason: Reason },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Reason {
    MaxRetries,
    MaxDuration,
}

impl Expected {
    fn step(self) -> Step {
        let state = State {
            retries: self.retries,
            last_rt: Duration::from_nanos(self.last_rt_ns),
            elapsed: Duration::from_nanos(self.elapsed_ns),
        };
        match self.action {
            Action::Wait { rt_ns } => Step::Wait {
                rt: Duration::from_nanos(rt_ns),
                state,
            },
            Action::GiveUp { reason } => Step::GiveUp {
                reason: match reason {
                    Reason::MaxRetries => Termination::MaxRetries,
                    Reason::MaxDuration => Termination::MaxDuration,
                },
                state,
            },
        }
    }
}

#[test]
fn conformance() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../testvectors");
    let mut paths: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "json"))
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "no vectors in {}", dir.display());

    for path in paths {
        let name = path.display();
        let vector: Vector = serde_json::from_slice(&fs::read(&path).unwrap())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(!vector.phases.is_empty(), "{name}: no phases");
        let mut state = State::default();
        for (pi, phase) in vector.phases.into_iter().enumerate() {
            let params = phase.params.into();
            let mut jitter = FixedJitter::new(phase.jitter);
            assert!(!phase.expected.is_empty(), "{name} phase {pi}: no steps");
            for (i, expected) in phase.expected.into_iter().enumerate() {
                let step = compute(&params, state, &mut jitter);
                assert_eq!(step, expected.step(), "{name} phase {pi} step {i}");
                state = step.state();
            }
        }
    }
}
