// Copyright (c) Sean Lawlor
//
// This source code is licensed under both the MIT license found in the
// LICENSE-MIT file in the root directory of this source tree.

use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::bail;

fn run_coverage(devmode: bool) -> Result<(), anyhow::Error> {
    let coverage_dir = Path::new("coverage");
    if coverage_dir.exists() {
        fs::remove_dir_all(coverage_dir)?;
    }
    fs::create_dir_all(coverage_dir)?;

    println!("=== running coverage ===");
    let test_status = Command::new("cargo")
        .arg("test")
        .env("CARGO_INCREMENTAL", "0")
        .env("RUSTFLAGS", "-Cinstrument-coverage")
        .env("LLVM_PROFILE_FILE", "cargo-test-%p-%m.profraw")
        .status()?;
    if !test_status.success() {
        bail!("cargo test failed with status {test_status}");
    }
    println!("ok.");

    println!("=== generating report ===");
    let (fmt, output) = if devmode {
        ("html", "coverage/html")
    } else {
        ("lcov", "coverage/tests.lcov")
    };
    // Pass `./target/debug` instead of `./target/debug/deps` so grcov works across
    // both legacy Cargo layouts and Cargo 1.100+'s `target/debug/build/.../out` layout.
    let grcov_status = Command::new("grcov")
        .args([
            ".",
            "--binary-path",
            "./target/debug",
            "-s",
            ".",
            "-t",
            fmt,
            "--branch",
            "--ignore-not-existing",
            "--ignore",
            "../*",
            "--ignore",
            "/*",
            "--ignore",
            "xtask/*",
            "--ignore",
            "*/src/tests/*",
            "-o",
            output,
        ])
        .status()?;
    if !grcov_status.success() {
        bail!("grcov failed with status {grcov_status}");
    }
    println!("ok.");

    println!("=== cleaning up ===");
    xtaskops::ops::clean_files("**/*.profraw")?;
    println!("ok.");

    if devmode {
        println!("report location: {output}");
    }

    Ok(())
}

fn main() -> Result<(), anyhow::Error> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if matches!(args.first().map(String::as_str), Some("coverage")) {
        let devmode = args.iter().any(|arg| arg == "--dev" || arg == "-d");
        return run_coverage(devmode);
    }
    xtaskops::tasks::main()
}
