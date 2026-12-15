// Copyright (c) 2026 Erik Kline
// SPDX-License-Identifier: MIT

package libretry

import (
	"math"
	"testing"
	"time"
)

// FuzzCompute checks candidate accounting, budget precedence, and NaN
// equivalence. Run go test -fuzz=FuzzCompute -fuzztime=30s beyond the seeds.
func FuzzCompute(f *testing.F) {
	seed := func(p Params, s State, j float64) {
		f.Add(int64(p.InitialRT), int64(p.MaxInterval), p.MaxRetries, int64(p.MaxDuration),
			s.Retries, int64(s.LastRT), int64(s.Elapsed), j)
	}
	seed(NewParams(time.Second, WithMaxInterval(30*time.Second), WithMaxRetries(10), WithMaxDuration(time.Minute)), State{}, 0.1)
	seed(NewParams(math.MaxInt64), State{}, 0)
	seed(NewParams(0), State{}, math.Inf(1))
	seed(NewParams(1<<53+1), State{}, math.NaN())
	seed(NewParams(-1), State{}, -2)
	seed(Params{MaxInterval: -1, MaxRetries: -5, MaxDuration: -1}, State{Retries: -5, LastRT: -1, Elapsed: -1}, -1e300)
	seed(NewParams(1), State{Retries: math.MaxInt, LastRT: 1, Elapsed: math.MaxInt64}, 0)
	seed(Params{MaxRetries: math.MaxInt, MaxDuration: math.MaxInt64}, State{Retries: math.MaxInt, LastRT: 1, Elapsed: math.MaxInt64}, 0)
	seed(NewParams(1, WithMaxDuration(math.MaxInt64)), State{Elapsed: math.MaxInt64}, 0)

	f.Fuzz(func(t *testing.T, initial, interval int64, retries int, duration int64, count int, last, elapsed int64, j float64) {
		params := Params{
			InitialRT:   time.Duration(initial),
			MaxInterval: time.Duration(interval),
			MaxRetries:  retries,
			MaxDuration: time.Duration(duration),
		}
		prev := State{Retries: count, LastRT: time.Duration(last), Elapsed: time.Duration(elapsed)}
		step := Compute(params, prev, JitterFunc(func() float64 { return j }))
		if math.IsNaN(j) {
			if zero := Compute(params, prev, NewFixedJitter(nil)); step != zero {
				t.Fatalf("NaN jitter: %+v, zero jitter: %+v", step, zero)
			}
		}

		rt := step.State.LastRT
		if rt < 0 {
			t.Fatalf("negative candidate: %v", rt)
		}
		// With a nonnegative candidate, only overflow can decrease the sum.
		sum := prev.Elapsed + rt
		overflow := sum < prev.Elapsed
		if overflow {
			sum = math.MaxInt64
		}
		want := Step{RT: rt, State: State{Retries: count, LastRT: rt, Elapsed: sum}}
		if count < math.MaxInt {
			want.State.Retries++
		}
		switch {
		case retries >= 0 && count >= retries:
			want.Reason = MaxRetriesExceeded
		case duration > 0 && (overflow || sum > params.MaxDuration):
			want.Reason = MaxDurationExceeded
		}
		if want.Reason != notDone {
			want.Done = true
			want.RT = 0
		}
		if step != want {
			t.Fatalf("got %+v, want %+v", step, want)
		}
	})
}
