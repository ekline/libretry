# Conformance vectors

Both implementations replay every `*.json` file here, starting each file with
zero state. Each phase replaces the parameters and starts a fresh `FixedJitter`
while keeping the previous phase's state. An empty jitter list means zero; a
nonempty list repeats its final value after exhaustion.

## Schema

Inputs use integer **milliseconds** for readability. Results use integer
**nanoseconds** for exact comparison, including the candidate rejected on
termination. For example:

```json
{
  "name": "example",
  "description": "One wait, then stop.",
  "phases": [
    {
      "params": {
        "initial_rt_ms": 1,
        "max_interval_ms": null,
        "max_retries": 1,
        "max_duration_ms": null
      },
      "jitter": [],
      "expected": [
        {"kind": "wait", "rt_ns": 1000000, "retries": 1, "last_rt_ns": 1000000, "elapsed_ns": 1000000},
        {"kind": "giveup", "reason": "max_retries", "retries": 2, "last_rt_ns": 2000000, "elapsed_ns": 3000000}
      ]
    }
  ]
}
```

Each file has at least one phase with at least one expected step. Only `wait`
has `rt_ns`; only `giveup` has `reason` (`max_retries` or `max_duration`).
Use `null` for unbounded limits and positive values for bounded duration
limits. A retry limit may be zero. Keep samples finite and all counts and
durations within the common range in [SPEC.md §7](../SPEC.md#7-conformance-test-vectors).
Parsers must preserve integer values above 2^53 and round JSON jitter to the
nearest binary64 value. Native overflow cases belong in language tests.

## Regenerating

From the repository root, edit `testvectors/generate.py`, then run:

```sh
python3 testvectors/generate.py
make vectors-check
```

Generation replaces the named JSON files. The check is read-only and fails
on missing, stale or unexpected JSON. Review generated changes against the
[algorithm](../SPEC.md#5-algorithm) before accepting them; the library tests
read the checked-in files directly, not the generator.
