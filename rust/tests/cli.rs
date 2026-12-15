// Copyright (c) 2026 Erik Kline
// SPDX-License-Identifier: MIT

//! Integration tests for the `retry` CLI binary. Compiles to an empty
//! test binary unless built with `--features cli`, since that's what
//! gates the binary itself.
#![cfg(feature = "cli")]

use std::process::Command;

fn retry() -> Command {
    Command::new(env!("CARGO_BIN_EXE_retry"))
}

#[test]
fn basic_doubling_no_jitter() {
    let output = retry()
        .args(["1000", "--max-retries", "3"])
        .output()
        .expect("failed to run retry");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "1000\n2000\n4000\n"
    );
    assert!(String::from_utf8(output.stderr)
        .unwrap()
        .contains("MaxRetries"));
}

#[test]
fn max_interval_caps() {
    let output = retry()
        .args(["1000", "--max-interval-ms", "3000", "--max-retries", "4"])
        .output()
        .expect("failed to run retry");
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "1000\n2000\n3000\n3000\n"
    );
}

#[test]
fn max_interval_applies_after_initial_and_before_jitter() {
    let output = retry()
        .args([
            "1000",
            "--max-interval-ms",
            "500",
            "--jitter",
            "0.5",
            "-n",
            "2",
        ])
        .output()
        .expect("failed to run retry");
    assert!(output.status.success());
    assert_eq!(output.stdout, b"1500\n750\n");
}

#[test]
fn zero_timeout_stays_zero() {
    let output = retry()
        .args(["1000", "--jitter", "-1,0.5", "-n", "3"])
        .output()
        .expect("failed to run retry");
    assert!(output.status.success());
    assert_eq!(output.stdout, b"0\n0\n0\n");
}

#[test]
fn human_flag_formats_durations() {
    let output = retry()
        .args(["1000", "--max-retries", "1", "--human"])
        .output()
        .expect("failed to run retry");
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "1s\n");
}

#[test]
fn count_limits_unbounded_output() {
    let output = retry()
        .args(["1", "-n", "5"])
        .output()
        .expect("failed to run retry");
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 5);
    // Fully unbounded: no give-up note on stderr, we just stopped at -n.
    assert!(output.stderr.is_empty());
}

#[test]
fn count_zero_does_not_advance_the_schedule() {
    for limit in ["0", "1"] {
        let output = retry()
            .args(["1000", "--count", "0", "--max-retries", limit])
            .output()
            .expect("failed to run retry");
        assert!(output.status.success());
        assert!(output.stdout.is_empty());
        assert!(output.stderr.is_empty());
    }
}

#[test]
fn jitter_list_can_start_negative() {
    for jitter in [&["--jitter", "-0.1,0.2"][..], &["--jitter=-0.1,0.2"]] {
        let output = retry()
            .arg("1000")
            .args(jitter)
            .args(["-n", "2"])
            .output()
            .expect("failed to run retry");
        assert!(output.status.success());
        assert_eq!(output.stdout, b"900\n2160\n");
    }
}

#[test]
fn malformed_jitter_is_a_usage_error() {
    for value in ["", "-oops", "-0.1,bad", "0,,0.2", "0.1,", "--count"] {
        let output = retry()
            .args(["1000", "--jitter", value])
            .output()
            .expect("failed to run retry");
        assert_eq!(output.status.code(), Some(2), "jitter: {value:?}");
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8(output.stderr)
            .unwrap()
            .contains("--jitter"));
    }
}

#[test]
fn jitter_exhaustion_repeats_last_value() {
    let output = retry()
        .args(["1000", "--jitter", "0.5,-0.5", "-n", "4"])
        .output()
        .expect("failed to run retry");
    assert!(output.status.success());
    // base=1000,j=0.5->1500; base=3000,j=-0.5->1500; then j=-0.5 repeats.
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "1500\n1500\n1500\n1500\n"
    );
}

#[cfg(unix)]
#[test]
fn broken_pipe_is_quiet_on_write_and_flush() {
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;
    use std::process::Stdio;

    // Close the reader before spawning so even a single buffered line fails on flush.
    for count in ["1", "10000"] {
        let (reader, writer) = UnixStream::pair().unwrap();
        drop(reader);
        let output = retry()
            .args(["1000", "-n", count])
            .stdout(Stdio::from(OwnedFd::from(writer)))
            .output()
            .expect("failed to run retry");
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
    }
}

#[test]
fn missing_required_argument_fails() {
    let output = retry().output().expect("failed to run retry");
    assert!(!output.status.success());
}

#[test]
fn help_flag_exits_zero() {
    let output = retry().arg("--help").output().expect("failed to run retry");
    assert!(output.status.success());
    assert!(String::from_utf8(output.stdout)
        .unwrap()
        .contains("Usage: retry"));
}
