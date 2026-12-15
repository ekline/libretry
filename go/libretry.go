// Copyright (c) 2026 Erik Kline
// SPDX-License-Identifier: MIT

// Package libretry implements a sans-I/O retransmission backoff
// calculator, generic over protocol. The shape of the parameters and the
// doubling-with-jitter algorithm are drawn from RFC 9915 §15, but this
// package has no DHCPv6, CoAP, TLS, or other protocol-specific behavior.
//
// See SPEC.md at the repository root for the full design specification.
package libretry

import (
	"math"
	"math/rand/v2"
	"slices"
	"time"
)

// Params describes an immutable retransmission schedule. Pass a new Params
// to Compute to re-key mid-sequence (e.g. when a server advertises a new
// MRT); State carries forward unchanged.
//
// Nonpositive MaxInterval and MaxDuration values are unbounded. A negative
// MaxRetries is unbounded; zero permits no retransmissions.
type Params struct {
	// InitialRT is the nominal first retransmission timeout (RFC 9915 IRT),
	// used without applying MaxInterval. Negative values are treated as zero.
	InitialRT time.Duration

	// MaxInterval caps the pre-jitter base after the first interval
	// (RFC 9915 MRT). Nonpositive means unbounded.
	MaxInterval time.Duration

	// MaxRetries gives up once this many retransmissions have been
	// scheduled (RFC 9915 MRC). Negative means unbounded; zero means no
	// retransmissions are permitted at all.
	MaxRetries int

	// MaxDuration gives up once cumulative scheduled elapsed time would
	// exceed this (RFC 9915 MRD). Nonpositive means unbounded.
	MaxDuration time.Duration
}

func (p Params) maxIntervalBounded() bool { return p.MaxInterval > 0 }
func (p Params) maxRetriesBounded() bool  { return p.MaxRetries >= 0 }
func (p Params) maxDurationBounded() bool { return p.MaxDuration > 0 }

// Option configures an optional Params field. See NewParams.
type Option func(*Params)

// WithMaxInterval sets MaxInterval (RFC 9915 MRT), the upper bound on the
// pre-jitter base interval after the first call.
func WithMaxInterval(d time.Duration) Option {
	return func(p *Params) { p.MaxInterval = d }
}

// WithMaxRetries sets MaxRetries (RFC 9915 MRC), the retry budget. Use 0
// to permit no retransmissions at all.
func WithMaxRetries(n int) Option {
	return func(p *Params) { p.MaxRetries = n }
}

// WithMaxDuration sets MaxDuration (RFC 9915 MRD), the cumulative
// scheduled-time budget.
func WithMaxDuration(d time.Duration) Option {
	return func(p *Params) { p.MaxDuration = d }
}

// NewParams returns Params with initialRT and every optional field
// unbounded unless overridden by opts:
//
//	params := libretry.NewParams(time.Second,
//		libretry.WithMaxInterval(30*time.Second),
//		libretry.WithMaxRetries(10),
//	)
//
// This differs from the zero value Params{}, whose zero MaxRetries means
// "no retransmissions permitted" -- NewParams defaults MaxRetries to
// unbounded instead, so forgetting an option never silently forbids
// retries.
func NewParams(initialRT time.Duration, opts ...Option) Params {
	p := Params{InitialRT: initialRT, MaxRetries: -1}
	for _, opt := range opts {
		opt(&p)
	}
	return p
}

// State carries history between Compute calls. Start with the zero value.
// Retries and Elapsed retain their signs on input and saturate at their
// respective maxima on addition. Both include a terminal step's rejected
// candidate, not just the waits the caller scheduled.
type State struct {
	// Retries counts candidates. Only zero selects InitialRT.
	Retries int

	// LastRT is the most recent candidate RT. Negative values are treated
	// as zero before doubling.
	LastRT time.Duration

	// Elapsed is the sum of candidate RTs, not wall-clock time.
	Elapsed time.Duration
}

// Termination enumerates the reasons Compute can give up. Future variants
// may be added in a minor release.
type Termination int

const (
	// notDone is the zero value of Termination; Reason is meaningless on
	// a Step where Done is false.
	notDone Termination = iota

	// MaxRetriesExceeded means the configured MaxRetries (MRC) was
	// exhausted.
	MaxRetriesExceeded

	// MaxDurationExceeded means the configured MaxDuration (MRD) was
	// exceeded.
	MaxDurationExceeded
)

// String implements fmt.Stringer.
func (t Termination) String() string {
	switch t {
	case MaxRetriesExceeded:
		return "max_retries"
	case MaxDurationExceeded:
		return "max_duration"
	default:
		return "not_done"
	}
}

// Step is the result of a Compute call: either a wait instruction or a
// terminal give-up signal. If Done, do not wait or retransmit: RT is zero
// and State.LastRT holds the rejected candidate.
type Step struct {
	// RT is the computed retransmission timeout. Meaningful only when
	// Done is false.
	RT time.Duration

	// Done reports whether the caller should give up instead of
	// scheduling a retransmission.
	Done bool

	// Reason explains why Done is true. Meaningful only when Done is
	// true.
	Reason Termination

	// State is the updated state, valid regardless of Done.
	State State
}

// JitterSource supplies the fractional adjustment j in base + base*j.
// The source controls the distribution. Zero and NaN leave the base unchanged.
type JitterSource interface {
	// NextJitter returns the next fractional adjustment.
	NextJitter() float64
}

// FixedJitter replays a fixed sequence of jitter values. Once exhausted,
// it keeps repeating the last value forever (or 0.0, if it was
// constructed with no values at all) rather than silently switching to
// unjittered behavior. Used for deterministic testing and conformance
// vector replay.
type FixedJitter struct {
	values []float64
}

// NewFixedJitter returns a FixedJitter that replays values in order. The
// slice is copied; later mutations of values by the caller have no effect.
func NewFixedJitter(values []float64) *FixedJitter {
	return &FixedJitter{values: slices.Clone(values)}
}

// NextJitter implements JitterSource.
func (f *FixedJitter) NextJitter() float64 {
	if len(f.values) == 0 {
		return 0.0
	}
	v := f.values[0]
	if len(f.values) > 1 {
		f.values = f.values[1:]
	}
	return v
}

// UniformJitter wraps a *math/rand/v2.Rand and returns uniform values in
// [-Factor, +Factor]. Go's stdlib makes this dependency free, so unlike
// the Rust crate's equivalent, it is not gated behind a build tag.
type UniformJitter struct {
	Rng    *rand.Rand
	Factor float64
}

// NewUniformJitter returns a UniformJitter using rng and the given bound.
func NewUniformJitter(rng *rand.Rand, factor float64) *UniformJitter {
	return &UniformJitter{Rng: rng, Factor: factor}
}

// NextJitter implements JitterSource.
func (u *UniformJitter) NextJitter() float64 {
	return -u.Factor + u.Rng.Float64()*2*u.Factor
}

// JitterFunc adapts a plain function to a JitterSource, mirroring
// http.HandlerFunc. Useful for one-off jitter sources that don't warrant
// a named type:
//
//	jitter := libretry.JitterFunc(func() float64 {
//		return rng.Float64()*0.2 - 0.1
//	})
type JitterFunc func() float64

// NextJitter implements JitterSource.
func (f JitterFunc) NextJitter() float64 { return f() }

// Compute consumes exactly one jitter value, even for a terminal step.
// It uses InitialRT when prev.Retries is zero; otherwise it doubles LastRT
// and applies MaxInterval before jitter. A zero RT is absorbing: subsequent
// retries also have zero RT, so a duration budget alone may never stop them.
//
// The candidate may exactly exhaust either budget. If it exceeds both,
// MaxRetries takes precedence. See SPEC.md §5.
func Compute(params Params, prev State, jitter JitterSource) Step {
	rt := applyJitter(selectBase(params, prev), jitter.NextJitter())

	// Compare before saturation can hide an overrun. For a positive limit
	// and nonnegative RT, limit - rt fits even when Elapsed + rt would not.
	var reason Termination
	switch {
	case params.maxRetriesBounded() && prev.Retries >= params.MaxRetries:
		reason = MaxRetriesExceeded
	case params.maxDurationBounded() && prev.Elapsed > params.MaxDuration-rt:
		reason = MaxDurationExceeded
	}

	retries := prev.Retries
	if retries < math.MaxInt {
		retries++
	}
	newState := State{
		Retries: retries,
		LastRT:  rt,
		Elapsed: saturatingAdd(prev.Elapsed, rt),
	}

	if reason != notDone {
		return Step{Done: true, Reason: reason, State: newState}
	}
	return Step{RT: rt, State: newState}
}

// selectBase implements SPEC.md §5.1.
func selectBase(params Params, prev State) time.Duration {
	if prev.Retries == 0 {
		return max(0, params.InitialRT)
	}
	candidate := saturatingScale(max(0, prev.LastRT))
	if params.maxIntervalBounded() && candidate > params.MaxInterval {
		return params.MaxInterval
	}
	return candidate
}

// applyJitter rounds to the nearest nanosecond, ties away from zero.
func applyJitter(base time.Duration, j float64) time.Duration {
	// Avoid 0 * Inf and preserve exact durations beyond float64 precision.
	if base == 0 || j == 0 || math.IsNaN(j) {
		return base
	}
	baseF := float64(base)
	// SPEC.md §5.2 requires a separately rounded product. The explicit
	// conversion prevents fusion into an FMA, which can change the result.
	rtF := baseF + float64(baseF*j)
	if rtF < 0 {
		return 0
	}
	// float64(math.MaxInt64) rounds up to 2^63, already out of range.
	if rtF >= float64(math.MaxInt64) {
		return math.MaxInt64
	}
	return time.Duration(math.Round(rtF))
}

// Intervals double before capping and jitter (SPEC.md §5.1).
const scaleFactor = 2

// saturatingScale multiplies d by scaleFactor, saturating at the maximum
// representable time.Duration instead of overflowing.
func saturatingScale(d time.Duration) time.Duration {
	if d > math.MaxInt64/scaleFactor {
		return math.MaxInt64
	}
	return d * scaleFactor
}

// saturatingAdd adds a nonnegative RT to a possibly negative elapsed time.
func saturatingAdd(elapsed, rt time.Duration) time.Duration {
	if elapsed > math.MaxInt64-rt {
		return math.MaxInt64
	}
	return elapsed + rt
}
