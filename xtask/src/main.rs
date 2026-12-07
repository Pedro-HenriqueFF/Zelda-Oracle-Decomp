//! Single verification gate (`cargo run -p xtask -- verify [--regenerate-traces]`).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::SystemTime;

use oracle_rom::coverage;

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask lives under workspace root")
        .to_path_buf()
}

fn find_python(root: &Path) -> PathBuf {
    let win_venv = root.join(".venv").join("Scripts").join("python.exe");
    if win_venv.exists() {
        return win_venv;
    }
    let unix_venv = root.join(".venv").join("bin").join("python");
    if unix_venv.exists() {
        return unix_venv;
    }
    PathBuf::from("python")
}

fn mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok().and_then(|m| m.modified().ok())
}

fn traces_need_regen(root: &Path, scenarios: &[coverage::ScenarioCoverSpec]) -> bool {
    let traces_dir = root.join("dumps").join("traces");
    let scenarios_dir = root.join("tests").join("scenarios");
    for s in scenarios {
        let spec_path = scenarios_dir.join(format!("{}.json", s.name));
        let spec_mtime = mtime(&spec_path);
        for (enabled, prefix) in [(s.has_seasons, "seasons"), (s.has_ages, "ages")] {
            if !enabled {
                continue;
            }
            let trace_path = traces_dir.join(format!("{prefix}_{}.json", s.name));
            if !trace_path.exists() {
                return true;
            }
            if let (Some(sm), Some(tm)) = (spec_mtime, mtime(&trace_path)) {
                if tm < sm {
                    return true;
                }
            }
        }
    }
    false
}

fn run_checked(cmd: &mut Command, label: &str) -> Result<(), String> {
    println!("[xtask] {label}");
    let status = cmd
        .status()
        .map_err(|e| format!("failed to launch {label}: {e}"))?;
    if !status.success() {
        return Err(format!("{label} failed with status {status}"));
    }
    Ok(())
}

fn verify(regenerate_traces: bool) -> Result<(), String> {
    let root = workspace_root();
    let scenarios_dir = root.join("tests").join("scenarios");
    let scenarios = coverage::load_scenario_covers(&scenarios_dir)?;
    if scenarios.is_empty() {
        return Err("no scenarios found in tests/scenarios/".into());
    }

    if regenerate_traces || traces_need_regen(&root, &scenarios) {
        let py = find_python(&root);
        let mut cmd = Command::new(&py);
        cmd.current_dir(&root)
            .arg("tools/gbc_oracle.py")
            .arg("--run-scenarios")
            .arg("tests/scenarios");
        run_checked(&mut cmd, "Regenerating PyBoy traces via gbc_oracle.py")?;
    } else {
        println!(
            "[xtask] All {} scenario trace pairs present and up to date.",
            scenarios.len()
        );
    }

    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());

    let mut clippy = Command::new(&cargo);
    clippy
        .current_dir(&root)
        .args(["clippy", "--workspace", "--all-targets", "--", "-D", "warnings"]);
    run_checked(&mut clippy, "cargo clippy --workspace --all-targets -- -D warnings")?;

    let mut test = Command::new(&cargo);
    test.current_dir(&root)
        .env("ORACLE_REQUIRE_TRACES", "1")
        .args(["test", "--workspace", "-q"]);
    run_checked(&mut test, "cargo test --workspace -q (ORACLE_REQUIRE_TRACES=1)")?;

    let coverage_path = root.join("docs").join("coverage.toml");
    let raw = fs::read_to_string(&coverage_path)
        .map_err(|e| format!("read {}: {e}", coverage_path.display()))?;
    let ledger = coverage::parse_coverage_toml(&raw)?;
    let report = ledger.check_against_scenarios(&scenarios);
    if !report.is_consistent() {
        return Err(format!(
            "coverage ledger {} is out of sync with tests/scenarios/: stale={:?}, unpromoted={:?}, invalid_covers={:?}, placeholders={:?}. Run `cargo run -p oracle-rom --bin oracle-inspect -- coverage --sync`.",
            coverage_path.display(),
            report.stale_trace_verified,
            report.unpromoted_covered,
            report.invalid_covers,
            report.placeholder_addrs
        ));
    }

    println!("[xtask] PASS: PyBoy traces, clippy, workspace tests, and computed coverage ledger all verified.");
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("verify") => {
            let regen = args.iter().any(|a| a == "--regenerate-traces");
            if let Err(err) = verify(regen) {
                eprintln!("[xtask] ERROR: {err}");
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("Usage: cargo run -p xtask -- verify [--regenerate-traces]");
            ExitCode::FAILURE
        }
    }
}
