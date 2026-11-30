//! The `solar-certify` binary.

use std::process::ExitCode;

fn main() -> ExitCode {
    solar_certify::cli::main()
}
