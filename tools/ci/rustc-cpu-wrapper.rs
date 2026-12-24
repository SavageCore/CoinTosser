//! CI-only rustc wrapper: applies `-C target-cpu=$HUSTLER_CPU` to every
//! crate except proc-macros and build scripts, which run on the CI host
//! during the build. Without this, `target-cpu=znver5` makes proc-macro2's
//! build script die with STATUS_ILLEGAL_INSTRUCTION on Intel runners.

use std::{env, process::Command};

fn main() {
    let mut args = env::args();
    let _ = args.next();
    let rustc = args.next().expect("rustc path");
    let rest: Vec<String> = args.collect();
    let proc_macro = rest
        .windows(2)
        .any(|pair| pair[0] == "--crate-type" && pair[1].starts_with("proc-macro"));
    let build_script = rest.iter().any(|arg| arg.ends_with("build.rs"));
    let mut command = Command::new(&rustc);
    if let Ok(cpu) = env::var("HUSTLER_CPU") {
        if !cpu.is_empty() && !proc_macro && !build_script {
            command.arg("-C").arg(format!("target-cpu={cpu}"));
        }
    }
    command.args(&rest);
    match command.status() {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(error) => {
            eprintln!("rustc-cpu-wrapper: {error}");
            std::process::exit(1);
        }
    }
}
