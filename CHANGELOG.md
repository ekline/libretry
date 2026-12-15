# Changelog

## 0.2.0

### Go and Rust

- Resume a retry sequence from a checkpoint with `NewSequenceFromState`
  (Go) or `Sequence::from_state` (Rust). Supply the jitter source positioned
  at its next sample; `State` does not store the source or termination status.
- Zero and NaN jitter now preserve every nanosecond of the base interval.
  Nonzero jitter uses separate binary64 multiplication and addition, then
  rounds to the nearest nanosecond with ties away from zero.
- Retry and duration limits now detect overruns even at the largest
  representable values. Exact equality is still allowed, and the returned
  state still saturates and includes the rejected candidate.

### Go

- Negative `InitialRT` and `LastRT` values are treated as zero before
  doubling or applying jitter, preventing signed overflow in restored states.
- `Sequence.RT()` returns zero after termination. Read it only when `Next()`
  returns true.

### Rust

- Jitter calculations now support the full `Duration` range instead of
  capping timeouts at `u64::MAX` nanoseconds.
- `Params` constructors and builders are `const`. Discarding their results
  or a `Step` now triggers a `must_use` warning. `Sequence` implements
  `FusedIterator`.
- The `retry` CLI accepts lists starting with negative jitter and emits no
  output for `--count 0`.

### Conformance vectors

- Expected durations now use `rt_ns`, `last_rt_ns` and `elapsed_ns` instead
  of the corresponding `_ms` fields. Inputs remain in milliseconds. The
  original eight schedules retain their previous millisecond results.
- Added four schedules covering rounding, interval caps and budget boundaries.
