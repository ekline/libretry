#!/usr/bin/env python3
# Copyright (c) 2026 Erik Kline
# SPDX-License-Identifier: MIT
"""Generate (or --check) shared vectors in the common, nonsaturating range."""
from __future__ import annotations

import argparse
import dataclasses
import json
import math
import pathlib
from typing import Any

NS_PER_MS = 1_000_000
SCALE_FACTOR = 2


class Pcg32:
    """Portable PCG-XSH-RR with explicit seed and stream (pcg-random.org)."""

    _MULT = 6364136223846793005
    _MASK64 = (1 << 64) - 1

    def __init__(self, seed: int, seq: int):
        self._state = 0
        self._inc = ((seq << 1) | 1) & self._MASK64
        self._next_u32()
        self._state = (self._state + seed) & self._MASK64
        self._next_u32()

    def _next_u32(self) -> int:
        old = self._state
        self._state = (old * self._MULT + self._inc) & self._MASK64
        xorshifted = (((old >> 18) ^ old) >> 27) & 0xFFFFFFFF
        rot = old >> 59
        return ((xorshifted >> rot) | (xorshifted << ((-rot) & 31))) & 0xFFFFFFFF

    def uniform(self, lo: float, hi: float) -> float:
        return lo + self._next_u32() / 2**32 * (hi - lo)


@dataclasses.dataclass(frozen=True)
class Params:
    initial_rt_ms: int
    max_interval_ms: int | None = None
    max_retries: int | None = None
    max_duration_ms: int | None = None


@dataclasses.dataclass(frozen=True)
class State:
    retries: int = 0
    last_rt_ns: int = 0
    elapsed_ns: int = 0


def apply_jitter(base: int, j: float) -> int:
    if not base or not j or math.isnan(j):
        return base
    b = float(base)
    rt = max(0.0, b + b * j)
    # Adding 0.5 can change an already integral binary64 value.
    whole = int(rt)
    return whole + (rt - whole >= 0.5)


def compute(p: Params, prev: State, j: float) -> tuple[State, str | None]:
    if prev.retries == 0:
        base = p.initial_rt_ms * NS_PER_MS
    else:
        base = prev.last_rt_ns * SCALE_FACTOR
        if p.max_interval_ms is not None:
            base = min(base, p.max_interval_ms * NS_PER_MS)

    rt = apply_jitter(base, j)
    state = State(prev.retries + 1, rt, prev.elapsed_ns + rt)
    if p.max_retries is not None and state.retries > p.max_retries:
        return state, "max_retries"
    if p.max_duration_ms is not None and state.elapsed_ns > p.max_duration_ms * NS_PER_MS:
        return state, "max_duration"
    return state, None


# A phase changes the parameters and jitter source, not the accumulated state.
@dataclasses.dataclass(frozen=True)
class Phase:
    params: Params
    steps: int
    jitter: tuple[float, ...] = ()


def vector(name: str, description: str, *phases: Phase) -> dict[str, Any]:
    state = State()
    results = []
    for phase in phases:
        expected = []
        j = 0.0
        for i in range(phase.steps):
            if i < len(phase.jitter):
                j = phase.jitter[i]
            state, reason = compute(phase.params, state, j)
            if reason is None:
                entry = {"kind": "wait", "rt_ns": state.last_rt_ns}
            else:
                entry = {"kind": "giveup", "reason": reason}
            expected.append({**entry, **dataclasses.asdict(state)})
            if reason is not None:
                break
        results.append({
            "params": dataclasses.asdict(phase.params),
            "jitter": phase.jitter,
            "expected": expected,
        })
    return {"name": name, "description": description, "phases": results}


def vectors():
    rng = Pcg32(seed=915_1969, seq=1)
    samples = tuple(round(rng.uniform(-0.1, 0.1), 6) for _ in range(16))
    yield vector(
        "dhcpv6_solicit", "Solicit-shaped schedule with 16 seeded PCG32 samples.",
        Phase(Params(1000, max_interval_ms=3_600_000), 16, samples),
    )
    yield vector(
        "dhcpv6_request", "Request-shaped schedule: cap at 30s, give up on call 11.",
        Phase(Params(1000, max_interval_ms=30_000, max_retries=10), 11),
    )
    yield vector("mrc_zero", "Reject the first candidate.", Phase(Params(1000, max_retries=0), 1))
    yield vector(
        "mrd_exhaustion", "Reject the 4s wait that would exceed a 5s budget.",
        Phase(Params(1000, max_interval_ms=10_000, max_duration_ms=5000), 3),
    )
    yield vector(
        "rekey", "Lower the interval cap after three steps without resetting state.",
        Phase(Params(1000, max_interval_ms=5000), 3),
        Phase(Params(1000, max_interval_ms=3000), 2),
    )
    yield vector("zero_jitter", "Unbounded doubling with no jitter.", Phase(Params(500), 6))
    yield vector(
        "negative_saturation", "Once a negative result clamps to zero, even positive jitter cannot restore it.",
        Phase(Params(1000), 3, (-1.5, 0.5)),
    )
    yield vector(
        "jitter_exhaustion_repeats_last", "Steps 4-6 reuse the final jitter of -0.25.",
        Phase(Params(1000), 6, (0.0, 0.5, -0.25)),
    )
    yield vector(
        "budget_boundaries", "Equality is allowed; exceeding both limits favors max_retries.",
        Phase(Params(1000, max_retries=2, max_duration_ms=3000), 3),
    )
    yield vector(
        "interval_cap", "Initial timeout bypasses the cap; subsequent jitter can exceed it.",
        Phase(Params(2000, max_interval_ms=1000), 2, (0.0, 0.25)),
    )
    yield vector(
        "half_nanosecond", "Separate multiply and add give 0.5ns, rounded to 1ns rather than zero.",
        Phase(Params(1), 3, (-0.9999995, 0.0)),
    )
    yield vector(
        "integral_nanoseconds", "Do not round an already integral odd result above 2^52 ns upward.",
        Phase(Params(4_503_599_628), 2, (2**-52, 0.0)),
    )


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="report drift without writing")
    args = parser.parse_args()
    directory = pathlib.Path(__file__).parent
    unexpected = set(directory.glob("*.json"))
    stale = []
    for doc in vectors():
        path = directory / (doc["name"] + ".json")
        unexpected.discard(path)
        data = (json.dumps(doc, indent=2, allow_nan=False) + "\n").encode()
        if args.check:
            if not path.is_file() or path.read_bytes() != data:
                stale.append(path.name)
        else:
            path.write_bytes(data)
    if args.check and (stale or unexpected):
        names = stale + [p.name for p in unexpected]
        raise SystemExit("Missing, stale or unexpected vectors: " + ", ".join(sorted(names)))


if __name__ == "__main__":
    main()
