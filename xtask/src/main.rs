//! Single verification gate (`cargo run -p xtask -- verify [--regenerate-traces]`).

use std::collections::HashSet;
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
    let oracle_mtime = mtime(&root.join("tools").join("gbc_oracle.py"));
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
            if let Some(tm) = mtime(&trace_path) {
                if spec_mtime.is_some_and(|sm| tm < sm) {
                    return true;
                }
                if oracle_mtime.is_some_and(|om| tm < om) {
                    return true;
                }
            }
        }
    }
    false
}

fn run_git_lines(root: &Path, args: &[&str]) -> Result<Vec<String>, String> {
    let out = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|e| format!("failed to run git {}: {e}", args.join(" ")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "git {} failed ({}): {}",
            args.join(" "),
            out.status,
            stderr.trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect())
}

fn current_git_branch(root: &Path) -> Result<Option<String>, String> {
    let lines = run_git_lines(root, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    match lines.first().map(String::as_str) {
        Some("HEAD") | None => Ok(None),
        Some(branch) => Ok(Some(branch.to_string())),
    }
}

fn is_protected_path(path: &str, base_scenarios: &HashSet<String>) -> bool {
    let norm = path.replace('\\', "/");
    norm == "xtask"
        || norm.starts_with("xtask/")
        || norm == "crates/oracle-sim/tests/diff_oracle.rs"
        || norm == "crates/oracle-rom/src/coverage.rs"
        || norm == "tools/gbc_oracle.py"
        || (norm.starts_with("tests/scenarios/") && base_scenarios.contains(&norm))
}

fn check_protected_paths(
    branch: &str,
    changed_paths: &[String],
    base_scenarios: &HashSet<String>,
) -> Result<(), String> {
    if !branch.starts_with("auto/") {
        return Ok(());
    }
    let mut violations: Vec<String> = changed_paths
        .iter()
        .map(|p| p.replace('\\', "/"))
        .filter(|p| is_protected_path(p, base_scenarios))
        .collect();
    violations.sort();
    violations.dedup();
    if violations.is_empty() {
        return Ok(());
    }
    Err(format!(
        "auto/* branch guard ({branch}): gate/harness/existing-scenario edits are blocked on unattended branches. Protected files touched: {}",
        violations.join(", ")
    ))
}

fn enforce_auto_branch_guard(root: &Path) -> Result<(), String> {
    let Some(branch) = current_git_branch(root)? else {
        return Ok(());
    };
    if !branch.starts_with("auto/") {
        return Ok(());
    }

    let base_lines = run_git_lines(root, &["merge-base", "main", "HEAD"])?;
    let base = base_lines
        .first()
        .ok_or_else(|| "git merge-base main HEAD returned empty output".to_string())?;
    let range = format!("{base}..HEAD");

    let mut changed = Vec::new();
    changed.extend(run_git_lines(root, &["diff", "--name-only", &range])?);
    changed.extend(run_git_lines(root, &["diff", "--name-only"])?);
    changed.extend(run_git_lines(root, &["diff", "--cached", "--name-only"])?);
    changed.extend(run_git_lines(
        root,
        &["ls-files", "--others", "--exclude-standard"],
    )?);

    let base_scenarios: HashSet<String> =
        run_git_lines(root, &["ls-tree", "-r", "--name-only", base, "--", "tests/scenarios"])?
            .into_iter()
            .map(|p| p.replace('\\', "/"))
            .collect();

    check_protected_paths(&branch, &changed, &base_scenarios)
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
    enforce_auto_branch_guard(&root)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn base_set() -> HashSet<String> {
        ["tests/scenarios/octorok_ai.json", "tests/scenarios/walk_nudge.json"]
            .into_iter()
            .map(str::to_string)
            .collect()
    }

    #[test]
    fn non_auto_branches_allow_protected_paths() {
        let changed = vec![
            "xtask/src/main.rs".to_string(),
            "crates/oracle-sim/tests/diff_oracle.rs".to_string(),
            "tests/scenarios/octorok_ai.json".to_string(),
        ];
        assert!(check_protected_paths("main", &changed, &base_set()).is_ok());
        assert!(check_protected_paths("feat/hardening", &changed, &base_set()).is_ok());
    }

    #[test]
    fn auto_branch_rejects_protected_and_existing_scenarios() {
        let base = base_set();
        for protected in [
            "xtask/src/main.rs",
            "crates/oracle-sim/tests/diff_oracle.rs",
            "crates/oracle-rom/src/coverage.rs",
            "tools/gbc_oracle.py",
            "tests/scenarios/octorok_ai.json",
        ] {
            let err = check_protected_paths("auto/overworld-enemies", &[protected.to_string()], &base)
                .unwrap_err();
            assert!(err.contains(protected), "expected {protected} in {err}");
        }
    }

    #[test]
    fn auto_branch_allows_new_scenarios_and_engine_files() {
        let changed = vec![
            "tests/scenarios/moblin_ai.json".to_string(),
            "crates/oracle-sim/src/behaviors/moblin.rs".to_string(),
            "docs/ROM_SPEC.md".to_string(),
            "docs/coverage.toml".to_string(),
        ];
        assert!(check_protected_paths("auto/overworld-enemies", &changed, &base_set()).is_ok());
    }
}
