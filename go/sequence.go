// Copyright (c) 2026 Erik Kline
// SPDX-License-Identifier: MIT

package libretry

import "time"

// Sequence drives a retransmission schedule, threading State between
// Compute calls so the caller doesn't have to. It performs no I/O,
// scheduling, or sleeping itself -- it only replaces the manual
// State-threading in the caller pattern described in SPEC.md §6:
//
//	seq := libretry.NewSequence(params, jitter)
//	transmit(message)
//	for seq.Next() {
//		if waitForResponse(seq.RT()) {
//			break
//		}
//		retransmit(message)
//	}
//	if reason, gaveUp := seq.Reason(); gaveUp {
//		log.Printf("gave up: %v", reason)
//	}
//
// A Sequence is not safe for concurrent use.
type Sequence struct {
	params Params
	jitter JitterSource
	step   Step
}

// NewSequence returns a Sequence starting from the zero State, ready for
// its first Next call.
func NewSequence(params Params, jitter JitterSource) *Sequence {
	return NewSequenceFromState(params, State{}, jitter)
}

// NewSequenceFromState starts a new Sequence with state as the previous
// input to Compute. State records neither termination nor jitter position.
// To continue a schedule exactly, checkpoint before termination and supply
// the jitter source positioned at the next value.
func NewSequenceFromState(params Params, state State, jitter JitterSource) *Sequence {
	return &Sequence{params: params, jitter: jitter, step: Step{State: state}}
}

// Next advances the schedule by one Compute call. If true, wait up to RT
// for a response and retransmit only on timeout. The first false records
// the rejected candidate and its Reason. Later calls return false without
// changing State or consuming jitter.
func (s *Sequence) Next() bool {
	if !s.step.Done {
		s.step = Compute(s.params, s.step.State, s.jitter)
	}
	return !s.step.Done
}

// RT returns the timeout after a successful Next, or zero before the first
// call and after termination.
func (s *Sequence) RT() time.Duration { return s.step.RT }

// Reason reports why the schedule gave up, and whether it has. It returns
// (0, false) until Next has returned false.
func (s *Sequence) Reason() (Termination, bool) { return s.step.Reason, s.step.Done }

// State returns the current State, including any rejected candidate.
func (s *Sequence) State() State { return s.step.State }

// SetParams re-keys the schedule for subsequent Next calls (SPEC.md §5.5),
// most commonly in response to a server-advertised MRT. Accumulated State
// carries forward unchanged, and a Sequence that has already given up
// stays given up.
func (s *Sequence) SetParams(params Params) { s.params = params }
