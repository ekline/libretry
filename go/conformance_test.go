// Copyright (c) 2026 Erik Kline
// SPDX-License-Identifier: MIT

package libretry

import (
	"encoding/json"
	"os"
	"path/filepath"
	"testing"
	"time"
)

// Inputs use milliseconds; results are exact integer nanoseconds.
type vectorFile struct {
	Phases []struct {
		Params   vectorParams   `json:"params"`
		Jitter   []float64      `json:"jitter"`
		Expected []vectorExpect `json:"expected"`
	} `json:"phases"`
}

type vectorParams struct {
	InitialRTMs   int64 `json:"initial_rt_ms"`
	MaxIntervalMs int64 `json:"max_interval_ms"`
	MaxRetries    *int  `json:"max_retries"`
	MaxDurationMs int64 `json:"max_duration_ms"`
}

func (p vectorParams) toParams() Params {
	params := NewParams(time.Duration(p.InitialRTMs) * time.Millisecond)
	params.MaxInterval = time.Duration(p.MaxIntervalMs) * time.Millisecond
	params.MaxDuration = time.Duration(p.MaxDurationMs) * time.Millisecond
	if p.MaxRetries != nil {
		params.MaxRetries = *p.MaxRetries
	}
	return params
}

type vectorExpect struct {
	Kind    string         `json:"kind"`
	RT      *time.Duration `json:"rt_ns"`
	Reason  string         `json:"reason"`
	Retries int            `json:"retries"`
	LastRT  time.Duration  `json:"last_rt_ns"`
	Elapsed time.Duration  `json:"elapsed_ns"`
}

func TestConformance(t *testing.T) {
	paths, err := filepath.Glob(filepath.Join("..", "testvectors", "*.json"))
	if err != nil {
		t.Fatal(err)
	}
	if len(paths) == 0 {
		t.Fatal("no vectors under ../testvectors")
	}
	for _, path := range paths {
		t.Run(filepath.Base(path), func(t *testing.T) {
			raw, err := os.ReadFile(path)
			if err != nil {
				t.Fatal(err)
			}
			var vf vectorFile
			if err := json.Unmarshal(raw, &vf); err != nil {
				t.Fatal(err)
			}
			if len(vf.Phases) == 0 {
				t.Fatal("no phases")
			}
			state := State{}
			for pi, phase := range vf.Phases {
				params := phase.Params.toParams()
				jitter := NewFixedJitter(phase.Jitter)
				if len(phase.Expected) == 0 {
					t.Fatalf("phase %d: no steps", pi)
				}
				for i, expected := range phase.Expected {
					got := Compute(params, state, jitter)
					want := Step{State: State{Retries: expected.Retries, LastRT: expected.LastRT, Elapsed: expected.Elapsed}}
					switch {
					case expected.Kind == "wait" && expected.RT != nil:
						want.RT = *expected.RT
					case expected.Kind == "giveup" && expected.Reason == "max_retries":
						want.Done, want.Reason = true, MaxRetriesExceeded
					case expected.Kind == "giveup" && expected.Reason == "max_duration":
						want.Done, want.Reason = true, MaxDurationExceeded
					default:
						t.Fatalf("phase %d step %d: invalid expectation %+v", pi, i, expected)
					}
					if got != want {
						t.Fatalf("phase %d step %d: got %+v, want %+v", pi, i, got, want)
					}
					state = got.State
				}
			}
		})
	}
}
