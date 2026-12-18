//! Offline verifier and planner. No serial, network, privilege, or block-write APIs.
//! Only the paired automation backend may hand the plan to a1-upgrade.
mod capsule;
mod layout;

use serde_json::{json, Value};
use std::{
    env,
    io::{self, Read},
    path::Path,
};

type Result<T> = std::result::Result<T, &'static str>;

fn run() -> Result<Value> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let cmd = args.first().and_then(|v| v.to_str()).unwrap_or("");
    match (cmd, args.len()) {
        ("--help" | "-h", 1) => Ok(json!({
            "program": "LYNX Imager AB1", "protocol": 1,
            "usage": ["inspect <file.a1up>", "status < status.json", "plan <file.a1up> < status.json"],
            "offline": true, "writer": null
        })),
        ("inspect", 2) => Ok(json!(capsule::inspect(Path::new(&args[1]))?)),
        ("status", 1) | ("plan", 2) => {
            let mut raw = Vec::new();
            io::stdin()
                .lock()
                .take(16385)
                .read_to_end(&mut raw)
                .map_err(|_| "AB1_INPUT")?;
            if raw.len() > 16384 {
                return Err("AB1_INPUT_SIZE");
            }
            let status = layout::parse(&raw)?;
            if cmd == "status" {
                return Ok(status);
            }
            layout::require_ready(&status)?;
            let package = capsule::inspect(Path::new(&args[1]))?;
            Ok(layout::plan(status, package))
        }
        _ => Err("AB1_UNSUPPORTED_COMMAND"),
    }
}

fn main() {
    match run() {
        Ok(out) => println!("{out}"),
        Err(code) => {
            println!("{}", json!({"error":code}));
            std::process::exit(2);
        }
    }
}
