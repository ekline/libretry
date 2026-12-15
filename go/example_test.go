// Copyright (c) 2026 Erik Kline
// SPDX-License-Identifier: MIT

package libretry_test

import (
	"fmt"
	"time"

	"github.com/ekline/libretry/go"
)

func ExampleSequence() {
	params := libretry.NewParams(time.Second, libretry.WithMaxRetries(3))
	seq := libretry.NewSequence(params, libretry.NewFixedJitter(nil))
	for seq.Next() {
		fmt.Println("response timeout:", seq.RT())
	}
	reason, _ := seq.Reason()
	fmt.Println("stopped:", reason)
	// Output:
	// response timeout: 1s
	// response timeout: 2s
	// response timeout: 4s
	// stopped: max_retries
}
