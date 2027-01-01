// SPDX-License-Identifier: GPL-3.0-or-later
//! Hilfsbefehle: `cargo xtask <befehl>`.
#![forbid(unsafe_code)]

mod board_rules;
mod build;
mod check_gpio;
mod config_h;
mod gen_board;
mod gen_cli;
mod gen_defaults;
mod gen_pg;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("gen-pg") => gen_pg::run(&args),
        Some("gen-cli") => gen_cli::run(&args),
        Some("gen-defaults") => gen_defaults::run(&args),
        Some("gen-board") => gen_board::run(&args),
        Some("build" | "check-layout") => build::run(&args),
        Some("check-gpio") => check_gpio::run(&args),
        _ => {
            eprintln!("Befehle: gen-pg, gen-cli, gen-defaults, gen-board, build, check-layout, check-gpio");
            ExitCode::FAILURE
        }
    }
}
