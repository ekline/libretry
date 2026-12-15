// Copyright (c) 2026 Erik Kline
// SPDX-License-Identifier: MIT

//! `retry`: a small command-line utility for manually inspecting a
//! `Params` configuration, in the spirit of `seq` -- print a sequence of
//! computed retransmission timeouts, one per line, suitable for piping
//! into other tools. See `SPEC.md` §13.
//!
//! Not part of the `libretry` library's public API and not covered by its
//! SemVer guarantees; only built with `--features cli`.

use std::io::{self, ErrorKind, Write};
use std::process::ExitCode;
use std::time::Duration;

use clap::Parser;

use libretry::{FixedJitter, Params, Sequence};

/// Print a sequence of computed retransmission timeouts, one per line, in
/// the spirit of `seq`.
///
/// Stops when the schedule gives up (MaxRetries or MaxDuration exceeded)
/// or after --count lines, whichever comes first. Output goes to stdout
/// with nothing but the values (one per line), so it can be piped into
/// other tools; a final "gave up: ..." note, if any, goes to stderr.
#[derive(Parser)]
#[command(name = "retry", version)]
struct Args {
    /// Initial retransmission timeout, in milliseconds (RFC 9915 IRT).
    /// Once a timeout reaches zero, all subsequent timeouts remain zero.
    initial_rt_ms: u64,

    /// MRT: cap the base interval in milliseconds only after the initial
    /// timeout and before applying jitter.
    #[arg(long, value_name = "MS")]
    max_interval_ms: Option<u64>,

    /// MRC: give up after this many retransmissions.
    #[arg(long, value_name = "N")]
    max_retries: Option<u64>,

    /// MRD: give up once cumulative scheduled time would exceed this, in
    /// milliseconds.
    #[arg(long, value_name = "MS")]
    max_duration_ms: Option<u64>,

    /// Comma-separated jitter values to replay; repeats the last value
    /// forever once exhausted. Default: 0.0 (no jitter).
    #[arg(
        long,
        value_delimiter = ',',
        allow_hyphen_values = true,
        value_name = "F,F,..."
    )]
    jitter: Vec<f64>,

    /// Stop after this many lines, even if the schedule is unbounded.
    #[arg(short = 'n', long, default_value_t = 20, value_name = "N")]
    count: u32,

    /// Print human-readable durations (e.g. "1.5s") instead of milliseconds.
    #[arg(short = 'H', long)]
    human: bool,
}

fn main() -> ExitCode {
    let args = Args::parse();
    match run(args, io::BufWriter::new(io::stdout().lock())) {
        Ok(()) => ExitCode::SUCCESS,
        // A downstream reader (e.g. `head`) can close during a write or flush.
        Err(e) if e.kind() == ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("retry: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args, mut out: impl Write) -> io::Result<()> {
    let params = Params {
        initial_rt: Duration::from_millis(args.initial_rt_ms),
        max_interval: args.max_interval_ms.map(Duration::from_millis),
        max_retries: args.max_retries,
        max_duration: args.max_duration_ms.map(Duration::from_millis),
    };
    let mut seq = Sequence::new(params, FixedJitter::new(args.jitter));

    for rt in seq.by_ref().take(args.count as usize) {
        if args.human {
            writeln!(out, "{rt:?}")?;
        } else {
            writeln!(out, "{}", rt.as_millis())?;
        }
    }
    out.flush()?;

    if let Some(reason) = seq.reason() {
        eprintln!("retry: gave up: {reason:?}");
    }

    Ok(())
}
