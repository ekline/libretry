// Copyright (c) 2026 Erik Kline
// SPDX-License-Identifier: MIT

package libretry

import (
	"math"
	"math/rand/v2"
	"testing"
	"time"
)

func TestBaseIntervals(t *testing.T) {
	for _, tc := range []struct {
		name string
		cap  time.Duration
		want []time.Duration
	}{
		{"unbounded", 0, []time.Duration{10, 20, 40, 80}},
		{"capped", 30, []time.Duration{10, 20, 30, 30}},
		{"first bypasses cap", 5, []time.Duration{10, 5, 5}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			params := NewParams(10, WithMaxInterval(tc.cap))
			var state State
			for i, rt := range tc.want {
				step := Compute(params, state, NewFixedJitter(nil))
				state = State{Retries: i + 1, LastRT: rt, Elapsed: state.Elapsed + rt}
				if want := (Step{RT: rt, State: state}); step != want {
					t.Fatalf("step %d: got %+v, want %+v", i, step, want)
				}
			}
		})
	}
}

func TestZeroRTIsAbsorbing(t *testing.T) {
	params := NewParams(time.Second, WithMaxDuration(time.Second))
	jitter := NewFixedJitter([]float64{-1.5, 0.5, math.Inf(1)})
	var state State
	for i := 1; i <= 3; i++ {
		step := Compute(params, state, jitter)
		if want := (Step{State: State{Retries: i}}); step != want {
			t.Fatalf("step %d: got %+v, want %+v", i, step, want)
		}
		state = step.State
	}
}

func TestSignedInputs(t *testing.T) {
	for _, tc := range []struct {
		name   string
		params Params
		prev   State
		jitter float64
		want   State
	}{
		{"negative initial before jitter", NewParams(-10), State{}, -2, State{Retries: 1}},
		{"negative last before jitter", NewParams(10), State{Retries: 1, LastRT: -10}, -2, State{Retries: 2}},
		{"negative last before doubling", NewParams(10), State{Retries: 1, LastRT: math.MinInt64 + 1}, 0, State{Retries: 2}},
		{"negative limits unbounded", Params{MaxInterval: -1, MaxRetries: -2, MaxDuration: -3},
			State{Retries: 1, LastRT: 10, Elapsed: 10}, 0, State{Retries: 2, LastRT: 20, Elapsed: 30}},
		{"signed checkpoint", Params{InitialRT: 100, MaxRetries: 0, MaxDuration: 1},
			State{Retries: -2, LastRT: 3, Elapsed: -10}, 0, State{Retries: -1, LastRT: 6, Elapsed: -4}},
		{"minimum elapsed", NewParams(math.MaxInt64, WithMaxDuration(1)),
			State{Elapsed: math.MinInt64}, 0, State{Retries: 1, LastRT: math.MaxInt64, Elapsed: -1}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			got := Compute(tc.params, tc.prev, NewFixedJitter([]float64{tc.jitter}))
			want := Step{RT: tc.want.LastRT, State: tc.want}
			if got != want {
				t.Fatalf("got %+v, want %+v", got, want)
			}
		})
	}
}

func TestJitterNanoseconds(t *testing.T) {
	const large = 1<<53 + 1 // not representable as float64
	for _, tc := range []struct {
		base   time.Duration
		jitter float64
		want   time.Duration
	}{
		{1<<52 + 1, 0, 1<<52 + 1},
		{large, 0, large},
		{1, -1, 0},
		{large, math.NaN(), large},
		{1, 0.49, 1},
		{1, 0.5, 2},
		{3, -0.5, 2},
		// Separately rounded, 5 * -0.9 is -4.5. Fusing the addition or
		// using 5 * (1 + j) gives just under 0.5 instead of exactly 0.5.
		{5, -0.9, 1},
		{0, math.Inf(1), 0},
		{1, math.Inf(-1), 0},
		{1, math.Inf(1), math.MaxInt64},
		{1 << 62, 1, math.MaxInt64},
	} {
		got := Compute(NewParams(tc.base), State{}, NewFixedJitter([]float64{tc.jitter}))
		if got.Done || got.RT != tc.want {
			t.Errorf("base %v, jitter %v: got %+v, want RT %v", tc.base, tc.jitter, got, tc.want)
		}
	}
}

func TestBudgets(t *testing.T) {
	for _, tc := range []struct {
		name   string
		params Params
		prev   State
		want   Step
	}{
		{"no retries", Params{InitialRT: 10}, State{},
			Step{Done: true, Reason: MaxRetriesExceeded, State: State{Retries: 1, LastRT: 10, Elapsed: 10}}},
		{"first exceeds duration", NewParams(10, WithMaxDuration(5)), State{},
			Step{Done: true, Reason: MaxDurationExceeded, State: State{Retries: 1, LastRT: 10, Elapsed: 10}}},
		{"both equal", Params{MaxRetries: 2, MaxDuration: 30}, State{Retries: 1, LastRT: 10, Elapsed: 10},
			Step{RT: 20, State: State{Retries: 2, LastRT: 20, Elapsed: 30}}},
		{"cumulative duration", NewParams(10, WithMaxDuration(29)), State{Retries: 1, LastRT: 10, Elapsed: 10},
			Step{Done: true, Reason: MaxDurationExceeded, State: State{Retries: 2, LastRT: 20, Elapsed: 30}}},
		{"both equal at maximum", Params{MaxRetries: math.MaxInt, MaxDuration: math.MaxInt64},
			State{Retries: math.MaxInt - 1, LastRT: 1, Elapsed: math.MaxInt64 - 2},
			Step{RT: 2, State: State{Retries: math.MaxInt, LastRT: 2, Elapsed: math.MaxInt64}}},
		{"retry overflow", Params{MaxRetries: math.MaxInt}, State{Retries: math.MaxInt, LastRT: 1},
			Step{Done: true, Reason: MaxRetriesExceeded, State: State{Retries: math.MaxInt, LastRT: 2, Elapsed: 2}}},
		{"duration overflow", NewParams(10, WithMaxDuration(math.MaxInt64)), State{Elapsed: math.MaxInt64 - 9},
			Step{Done: true, Reason: MaxDurationExceeded, State: State{Retries: 1, LastRT: 10, Elapsed: math.MaxInt64}}},
		{"retry takes precedence", Params{MaxRetries: math.MaxInt, MaxDuration: math.MaxInt64},
			State{Retries: math.MaxInt, LastRT: 1, Elapsed: math.MaxInt64},
			Step{Done: true, Reason: MaxRetriesExceeded, State: State{Retries: math.MaxInt, LastRT: 2, Elapsed: math.MaxInt64}}},
		{"unbounded saturates", NewParams(10), State{Retries: math.MaxInt, LastRT: math.MaxInt64, Elapsed: 1},
			Step{RT: math.MaxInt64, State: State{Retries: math.MaxInt, LastRT: math.MaxInt64, Elapsed: math.MaxInt64}}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if got := Compute(tc.params, tc.prev, NewFixedJitter(nil)); got != tc.want {
				t.Fatalf("got %+v, want %+v", got, tc.want)
			}
		})
	}
}

func TestFixedJitter(t *testing.T) {
	values := []float64{0.5, -0.25}
	fj := NewFixedJitter(values)
	values[0] = 99
	for i, want := range []float64{0.5, -0.25, -0.25, -0.25} {
		if got := fj.NextJitter(); got != want {
			t.Fatalf("draw %d: got %v, want %v", i, got, want)
		}
	}
	if got := NewFixedJitter(nil).NextJitter(); got != 0 {
		t.Errorf("empty source: got %v, want 0", got)
	}
}

func TestUniformJitterWithinBounds(t *testing.T) {
	uj := NewUniformJitter(rand.New(rand.NewPCG(1, 2)), 0.1)
	for range 1000 {
		if v := uj.NextJitter(); v < -0.1 || v > 0.1 {
			t.Fatalf("NextJitter() = %v, out of bounds [-0.1, 0.1]", v)
		}
	}
}

func TestTerminationString(t *testing.T) {
	cases := map[Termination]string{
		MaxRetriesExceeded:  "max_retries",
		MaxDurationExceeded: "max_duration",
		notDone:             "not_done",
	}
	for term, want := range cases {
		if got := term.String(); got != want {
			t.Errorf("%v.String() = %q, want %q", int(term), got, want)
		}
	}
}

func TestNewParams(t *testing.T) {
	want := Params{InitialRT: time.Second, MaxRetries: -1}
	if got := NewParams(time.Second); got != want {
		t.Fatalf("defaults: got %+v, want %+v", got, want)
	}
	got := NewParams(time.Second, WithMaxInterval(30*time.Second), WithMaxRetries(10), WithMaxDuration(time.Minute))
	want = Params{InitialRT: time.Second, MaxInterval: 30 * time.Second, MaxRetries: 10, MaxDuration: time.Minute}
	if got != want {
		t.Fatalf("with options: got %+v, want %+v", got, want)
	}
}

func TestSequenceMatchesCompute(t *testing.T) {
	params := NewParams(time.Second, WithMaxRetries(3))
	values := []float64{0.5, -0.25, 0.125, -0.5}
	manual := NewFixedJitter(values)
	source := NewFixedJitter(values)
	draws := 0
	jitter := JitterFunc(func() float64 {
		draws++
		return source.NextJitter()
	})
	seq := NewSequence(params, jitter)
	var state State
	for i := range values {
		if i == 1 {
			seq = NewSequenceFromState(params, seq.State(), jitter)
			if seq.State() != state || seq.RT() != 0 || draws != i {
				t.Fatalf("resume: state=%+v RT=%v draws=%d", seq.State(), seq.RT(), draws)
			}
		}
		if i == 2 {
			params.MaxInterval = time.Second
			seq.SetParams(params)
		}
		want := Compute(params, state, manual)
		ok := seq.Next()
		reason, done := seq.Reason()
		got := Step{RT: seq.RT(), Done: done, Reason: reason, State: seq.State()}
		if got != want || ok == want.Done || draws != i+1 {
			t.Fatalf("step %d: Next=%v draws=%d got %+v, want %+v", i, ok, draws, got, want)
		}
		state = want.State
	}
	if state.LastRT != time.Second/2 {
		t.Fatalf("rejected candidate after re-key: got %v, want 500ms", state.LastRT)
	}
	seq.SetParams(NewParams(time.Second))
	for range 2 {
		if seq.Next() || seq.State() != state || draws != len(values) {
			t.Fatalf("advanced after termination: state=%+v draws=%d", seq.State(), draws)
		}
		if reason, done := seq.Reason(); !done || reason != MaxRetriesExceeded {
			t.Fatalf("terminal Reason() = (%v, %v)", reason, done)
		}
	}
}
