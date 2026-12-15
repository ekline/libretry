# libretry

A sans-I/O retransmission backoff calculator with Go and Rust implementations
and a shared [conformance suite](testvectors/README.md).

The library doubles the previous timeout, applies an optional cap and
caller-supplied jitter, and checks retry and duration budgets. The algorithm
is inspired by [RFC 9915 §15](https://www.rfc-editor.org/rfc/rfc9915#section-15)
but implements no protocol-specific behavior. Your code sends messages,
waits for responses, and handles cancellation.

## Quick start

Start with `Sequence` for a loop, or use `compute` (Go: `Compute`) to manage
[`State` explicitly](SPEC.md#6-caller-pattern). These examples use zero
jitter so the schedule is reproducible. The send and response functions
stand for your application's I/O.

**Rust** (`libretry`, Rust 1.70+, `no_std` + `alloc`):

```rust
use core::time::Duration;
use libretry::{Params, Sequence};

let params = Params::new(Duration::from_secs(1))
    .with_max_interval(Duration::from_secs(30))
    .with_max_retries(10);
let mut seq = Sequence::new(params, || 0.0);

transmit(&msg);
for timeout in &mut seq {
    if wait_for_response(timeout) {
        break;
    }
    retransmit(&msg);
}
if let Some(reason) = seq.reason() {
    eprintln!("gave up: {reason:?}");
}
```

**Go** (`import "github.com/ekline/libretry/go"`, Go 1.22+):

```go
params := libretry.NewParams(time.Second,
    libretry.WithMaxInterval(30*time.Second),
    libretry.WithMaxRetries(10),
)
seq := libretry.NewSequence(params, libretry.NewFixedJitter(nil))

transmit(msg)
for seq.Next() {
    timer := time.NewTimer(seq.RT())
    select {
    case <-ctx.Done():
        timer.Stop()
        return ctx.Err()
    case <-response:
        timer.Stop()
        return nil
    case <-timer.C:
        retransmit(msg)
    }
}
if reason, gaveUp := seq.Reason(); gaveUp {
    log.Printf("gave up: %v", reason)
}
```

A give-up means **no more retransmissions**. Your protocol decides whether
and how long to listen for a response to the last send.

### Choosing a schedule

- Constructors default to **unbounded** retries. In Go, a `Params{}` literal
  instead has `MaxRetries: 0`, which permits no retries.
- The first base is always the initial interval. Later bases are capped
  **before** jitter, so the returned timeout can exceed the cap.
- A jitter value of `0.1` adds 10% to the base. Supply a closure (Go:
  `libretry.JitterFunc`), use `FixedJitter` to replay samples, or use
  `UniformJitter` with your RNG (Rust: enable the `rand` feature).
- **Once a timeout reaches zero, subsequent timeouts stay zero.** A duration
  budget alone cannot stop immediate retries. Use a finite retry limit if
  the initial interval, jitter, or rounding can produce zero.
- Time budgets count computed delays, not wall-clock time. The state after
  give-up includes the rejected candidate and its jitter draw. Do not use
  that state's retry count as a count of actual sends.

To change a limit in flight, call `set_params` / `SetParams`. To resume a
checkpoint, use `Sequence::from_state(params, state, jitter)` or
`libretry.NewSequenceFromState(params, state, jitter)`. Save the state
before termination and restore the jitter source at its next draw. The
[specification](SPEC.md) describes the arithmetic and checkpoint semantics.

## `retry` CLI

From the repository root, run the tool directly or install it:

```sh
cargo run --manifest-path rust/Cargo.toml --locked --features cli -- 1000 -n 3
cargo install --path rust --locked --features cli
```

```console
$ retry 1000 --max-interval-ms 30000 --max-retries 5
1000
2000
4000
8000
16000
retry: gave up: MaxRetries
```

Timeouts go to stdout in whole milliseconds, the optional give-up reason
to stderr. Use `-H` to see submillisecond precision, `-n` to cap output
(default 20), or `--jitter -0.1,0.2` to replay samples. Run `retry --help`
for all options. Only the `cli` feature pulls in Clap.

## Building and testing

The libraries in `go/` and `rust/` have no default third-party dependencies.
For development use current stable Go and Rust with rustfmt and Clippy,
Python 3.9+, Make, and `timeout`. The pinned Staticcheck tool requires Go
1.26+ to build; the locked Rust CLI and test dependencies require Rust 1.85+.
These are not library requirements.

```sh
make setup       # optional: cache the pinned Go tool
make check       # vectors, formatting, linting, tests and Rust feature combinations
make check-all   # also run 30s of Go fuzzing and 100k cases per Rust property
make help        # individual targets
```

CI also tests Go 1.22 and checks the Rust library on 1.70 with and without
`rand`. `make vectors-check` verifies the checked-in JSON against the Python
generator without rewriting it. Neither library's tests require Python.

## License

MIT. See [LICENSE](LICENSE).
