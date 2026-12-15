# libretry: Specification

## 1. Overview

`libretry` calculates the next retransmission timeout (RT) for a message
already sent by the caller. Its parameters and doubling-with-jitter shape
are inspired by [RFC 9915 §15](https://www.rfc-editor.org/rfc/rfc9915#section-15).
It does not implement any specific protocol's complete retransmission rules.

The library returns either a wait instruction or a give-up reason. It does
not send, schedule, sleep, read a clock, generate entropy, persist state,
rate-limit callers, or decide how to handle late responses. The caller
supplies jitter and decides when to invoke the calculation.

## 2. Repository

[github.com/ekline/libretry](https://github.com/ekline/libretry) contains:

- `go/`: Go module `github.com/ekline/libretry/go`, package `libretry`.
- `rust/`: Rust crate `libretry` and optional `retry` CLI.
- `testvectors/`: shared JSON schedules and their Python generator.
- `Makefile` and `.github/workflows/`: local and CI checks.

Release tags are `go/vX.Y.Z` and `rust/vX.Y.Z`, independently versioned
against the same specification.

## 3. License

MIT. Source files carry a copyright notice and SPDX identifier.

## 4. Types

`Params`, `State` and `Step` are copyable values. The fields below use Go
names; Rust uses the corresponding `snake_case` names.

### 4.1 Params

| Field | RFC name | Semantics |
|---|---|---|
| `InitialRT` | IRT | First base interval, not subject to `MaxInterval`. |
| `MaxInterval` | MRT | Optional cap on subsequent doubled bases **before** jitter. |
| `MaxRetries` | MRC | Maximum number of permitted retransmissions, excluding the initial send. |
| `MaxDuration` | MRD | Maximum cumulative timeout budget, not wall-clock time. |

Rust durations are `core::time::Duration`, counts are `u64`. Optional fields
use `Option`; `None` means unbounded. `Some(Duration::ZERO)` is a real limit.

Go durations are `time.Duration`, counts are `int`. Nonpositive optional
duration limits and negative retry limits mean unbounded. Both languages
interpret an explicit retry limit of zero as permitting no retransmissions.

### 4.2 State

Start with the zero value (`State::default()` in Rust). Callers can
construct, save and restore it without hidden fields.

| Field | Semantics |
|---|---|
| `Retries` | Count of candidates evaluated, including a rejected candidate. |
| `LastRT` | Most recently computed candidate timeout. |
| `Elapsed` | Sum of candidate timeouts, not measured time. |

`GiveUp` includes the **rejected** candidate in all three fields. Thus
`Retries` can exceed the number of retransmissions actually scheduled and
`Elapsed` can exceed the duration budget. Neither termination nor the
position of the jitter source is stored in `State`.

Go treats negative `InitialRT` and `LastRT` as zero before arithmetic.
An externally supplied `Retries` or `Elapsed` retains its sign and is
incremented as supplied. Only `Retries == 0` selects the initial base.

### 4.3 Step

- Rust: `Step::Wait { rt, state }` or `Step::GiveUp { reason, state }`;
  `step.state()` extracts the state from either variant.
- Go: `Step{RT, Done, Reason, State}`. Only `RT` is meaningful when
  `Done == false`, only `Reason` when `Done == true`. `State` is always valid.

### 4.4 Termination

Rust's non-exhaustive `Termination` has `MaxRetries` and `MaxDuration`.
Go's `MaxRetriesExceeded` and `MaxDurationExceeded` format as `max_retries`
and `max_duration`. More reasons may be added in a minor release.

### 4.5 JitterSource

`NextJitter() float64` / `next_jitter(&mut self) -> f64` supplies a fractional
adjustment: `0.1` adds 10% of the base. Its distribution is caller policy.

- `FixedJitter` replays a list, then repeats its last sample forever. An
  empty list always returns `0.0`. Go copies the input slice.
- `UniformJitter` samples within `[-factor, +factor]` using a caller-supplied
  PRNG. Use a finite nonnegative factor. Go accepts `*math/rand/v2.Rand`;
  Rust's `rand` feature accepts `rand_core::RngCore` (0.6).
- Functions and closures can serve as sources (§11.3).

## 5. Algorithm

`compute(params, prev, jitter) -> Step` is deterministic given the input
values and next jitter sample. It consumes **exactly one** draw per call,
including calls that return `GiveUp`. It does not mutate `params` or `prev`.

### 5.1 Base interval selection

```text
if prev.Retries == 0:
    base = nonnegative(params.InitialRT)
else:
    base = saturating_multiply(nonnegative(prev.LastRT), 2)
    if MaxInterval is bounded:
        base = min(base, MaxInterval)
```

Doubling is fixed, not a configurable growth factor. An initial interval
above `MaxInterval` is not reduced. A positive jitter sample can produce a
timeout above `MaxInterval` even when the base was capped.

### 5.2 Jitter application

```text
j = jitter.NextJitter()
if base == 0 or j == 0 or is_nan(j):
    rt = base
else:
    b = binary64(base in integer nanoseconds)
    adjustment = binary64(b * j)
    candidate = binary64(b + adjustment)
    rt = clamp(round_to_nearest_ns(candidate), 0, Duration.MAX)
```

The identity path preserves every nanosecond, even beyond the exact integer
precision of binary64. It also handles `0 * ±Inf` without producing NaN.
For positive bases, positive infinity saturates at the native duration
maximum and negative infinity yields zero.

Use IEEE 754 binary64, rounding each operation separately to nearest, ties
to even. Do **not** fuse multiply and add or reassociate as `b * (1 + j)`.
The final conversion to integer nanoseconds rounds nearest with half ties
away from zero. Adding `0.5` and truncating unconditionally is not equivalent:
it can increase an already integral odd value at or above 2^52 ns.

For a normal sequence, once `rt` reaches zero, doubling it will always yield
zero. Even changing `InitialRT` will not restart it. **A duration budget alone
cannot guarantee termination.** Bound retries if zero waits are possible.

### 5.3 State update

```text
count = prev.Retries + 1
total = prev.Elapsed + rt
new_state = State(min(count, Count.MAX), rt, min(total, Duration.MAX))
```

`count` and `total` above are mathematical sums. Only their stored
representations saturate. Implementations may use checked operations or
compare before addition. Go saturates at `math.MaxInt` and `math.MaxInt64`
nanoseconds. Rust saturates at `u64::MAX` and the full `Duration::MAX`, not
`u64::MAX` nanoseconds.

### 5.4 Termination check

Test the candidate totals from §5.3 **before saturation**, in this order:

1. If `MaxRetries` is bounded and `count > MaxRetries`, give up for `MaxRetries`.
2. Otherwise, if `MaxDuration` is bounded and `total > MaxDuration`, give up for `MaxDuration`.
3. Otherwise wait for `rt`.

All cases return `new_state`. Equality is permitted. An overflow exceeds
even a limit set to the largest representable value. Unbounded limits never
cause termination. With zero permitted retries, the first call gives up but
still records candidate 1.

### 5.5 Re-keying

Pass new parameters to the next calculation without resetting `State`.
A lower interval cap applies immediately to the next doubled base. Limits
apply to the entire carried-forward history, not just the new phase.

## 6. Caller pattern

```text
transmit(message)
state = zero_state
loop:
    step = compute(params, state, jitter)
    state = step.state
    if step is GiveUp: break
    wait for a response, cancellation, or step.rt to expire
    if response received or cancelled: break
    retransmit(message)
```

The caller decides whether to wait for a final response after the last
permitted send. The library neither schedules that wait nor cancels I/O.
See the [quick start](README.md#quick-start) for both languages.

## 7. Conformance test vectors

Both suites read every `testvectors/*.json` file following the
[phase schema](testvectors/README.md#schema). Use integer milliseconds for
input durations and compare **exact integer nanoseconds** for returned RT,
`LastRT` and `Elapsed`. Compare the count, action and reason exactly too.
Start each file with zero state, carry state across phases, and initialize a
new `FixedJitter` per phase.

The common domain uses finite binary64 jitter samples, nonnegative inputs,
positive bounded duration limits, counts fitting a signed 32-bit integer,
and durations and intermediate totals fitting signed 64-bit nanoseconds.
Only require identical outputs where neither implementation encounters a
different native bound. Native overflow, signed inputs and nonfinite jitter
are additionally tested in each applicable language.

### 7.1 Required vectors

- `dhcpv6_solicit` and `dhcpv6_request`: seeded jitter and a capped schedule.
- `mrc_zero`, `mrd_exhaustion`, `budget_boundaries`: immediate rejection,
  cumulative exhaustion, equality and simultaneous exhaustion.
- `rekey` and `interval_cap`: history across phases, first-call bypass and
  jitter after capping.
- `zero_jitter`, `negative_saturation`, `jitter_exhaustion_repeats_last`:
  doubling, persistent zero timeouts and source exhaustion.
- `half_nanosecond` and `integral_nanoseconds`: separate floating-point
  operations, half ties and large odd integers.

### 7.2 Vector generation

`testvectors/generate.py` implements the common-domain reference using
integer bookkeeping and a seeded portable PCG32 generator. Both the script
and its JSON output are checked in. `make vectors-check` verifies them
without writing. Running either language's tests does not require Python.

## 8. Per-language requirements

### 8.1 Rust

- Rust 1.70 for the library, including `rand`. `no_std` + `alloc`, no default
  dependencies. `#![deny(missing_docs)]` and `#![forbid(unsafe_code)]`.
- Public API: `Params`, `State`, `Step`, `Termination`, `JitterSource`,
  `FixedJitter`, `compute`, `Sequence`, plus `UniformJitter` under `rand`.
- `cli` enables the `retry` binary and optional Clap dependency. The CLI
  and test tooling may require newer Rust than the library (see README).

### 8.2 Go

- Go 1.22+, standard library only.
- Public API: `Params`, `State`, `Step`, `Termination`, `JitterSource`,
  `FixedJitter`, `UniformJitter`, `Compute`, `Sequence`, `JitterFunc`,
  constructors, `Option` and `With*` functions.

## 9. CI

The root `Makefile` owns the commands. `make check` runs `vectors-check`,
`go-check` and `rust-check` using the installed toolchains. CI also runs
`go-test` on Go 1.22 and `rust-lib-check` on Rust 1.70.

- Go: formatting, vet, pinned Staticcheck and tests.
- Rust: formatting, Clippy with warnings denied and tests with default,
  `rand`, `cli` and combined features. Use the checked-in lockfile.
- Bound ordinary test runs at 60 seconds.
- Each language's workflow watches its own source tree and workflow file
  (`go/` and `.github/workflows/go.yml` for Go, `rust/` and
  `.github/workflows/rust.yml` for Rust). Both also watch `testvectors/`,
  `SPEC.md`, `README.md` and `Makefile`.

## 10. SemVer

The two releases follow SemVer independently. The public API (§8, §11) and
algorithm (§5) are protected. Adding a termination reason or jitter source
is minor. Renaming public fields, changing the `compute` signature, altering
floating-point evaluation order, or changing specified conformance outputs
requires a major release. The diagnostic CLI is not part of this contract.

Compared with v0.1.0, this revision specifies exact zero/NaN identity,
separate binary64 rounding, full native duration ranges, overflow-aware
budgets and Go negative timeout handling. These affect boundary behavior;
the original schedules retain their previous millisecond results. The JSON
expectation fields now use `_ns` rather than `_ms`.

## 11. Convenience API (additive)

### 11.1 Params construction

Both constructors leave all limits unbounded by default. Rust uses
`Params::new(initial_rt)` and consuming `with_max_interval`, `with_max_retries`
and `with_max_duration` builders. Go uses `NewParams(initialRT, opts...)`
with `WithMaxInterval`, `WithMaxRetries` and `WithMaxDuration`. In particular,
Go's `Params{}` literal permits **zero** retries, unlike `NewParams`.
Protocol-specific presets belong outside the library.

### 11.2 Sequence: a stateful driver

`Sequence` threads state through §5 without scheduling or I/O:

- Rust: `Sequence::new(params, jitter)` implements `Iterator<Item = Duration>`
  and `FusedIterator`. Use `reason()`, `state()` and `set_params(params)`.
- Go: `NewSequence(params, jitter)` returns a scanner-style `*Sequence`.
  `Next()` reports whether to wait; read `RT()` only after a true result.
  Use `Reason() (Termination, bool)`, `State()` and `SetParams(params)`.

The first `None`/`false` records the rejected candidate and reason.
Subsequent calls do not draw jitter or change state, even after re-keying.
Stopping iteration early does not set a give-up reason.

Use `Sequence::from_state(params, state, jitter)` or
`NewSequenceFromState(params, state, jitter)` to start an **active** sequence
from a checkpoint. To continue exactly, save a nonterminal state and restore
the jitter source separately at its next sample.

### 11.3 Closures as JitterSource

Rust implements `JitterSource` for `FnMut() -> f64`. Go adapts a function
with `JitterFunc(func() float64 { ... })`.

## 12. Property-based and fuzz testing

For any parameters and state with a functioning jitter source, calculation
must not panic. Elapsed time never decreases; retry counts increment or
saturate; the candidate appears in the returned state; termination follows
§5.4 even at numeric limits; NaN jitter is equivalent to zero jitter.

### 12.1 Go

`go/fuzz_test.go` runs the seed corpus in ordinary tests. `make go-fuzz`
runs mutation-guided fuzzing for 30 seconds. Check discovered regressions
into `go/testdata/fuzz/FuzzCompute/`.

### 12.2 Rust

`rust/tests/properties.rs` uses `proptest` to sample full-range durations,
boundaries and arbitrary jitter. It also checks sequence parity with direct
calls. `make rust-proptest-deep` runs 100,000 cases per property.

## 13. Command-line utility (`retry`)

The optional Rust CLI prints computed timeouts, one per line. See
`retry --help` for the interface. Default output is truncated whole
milliseconds; `-H` uses Rust duration debug formatting. `--jitter` accepts
comma-separated samples, including a leading negative value. `-n` bounds
output (default 20); zero produces no output and consumes no candidates.
The CLI stops at the count without probing for a later termination reason.

Only values go to stdout. A give-up reason goes to stderr. An early pipe
close exits successfully. `rust/tests/cli.rs` exercises the binary with the
`cli` feature enabled.
