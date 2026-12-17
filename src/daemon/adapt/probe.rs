use super::ProbeCase;
use std::process::{Command, Stdio};

fn measure(kind: &str, base: &str, weights: &str, case: &ProbeCase) -> Option<serde_json::Value> {
    let mut child = Command::new("python3")
        .args(["-I", "-c", include_str!("../probe.py")])
        .arg(std::env::current_exe().ok()?)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let request = (kind, base, weights, &case.root, &case.prefix, &case.lines, case.pick, &case.scores);
    let sent = serde_json::to_writer(child.stdin.take()?, &request);
    let output = child.wait_with_output().ok()?;
    if sent.is_err() || !output.status.success() { return None; }
    serde_json::from_slice(&output.stdout).ok()
}

pub(super) fn gate(kind: &str, base: &str, weights: &str, case: &ProbeCase, report: &mut String) -> bool {
    let Some(metrics) = measure(kind, base, weights, case) else {
        report.push_str(" probe=unmeasured");
        return false;
    };
    let Some(hardware) = metrics["hardware"].as_str().filter(|s| !s.is_empty()) else { return false };
    report.push_str(&format!(" hardware={hardware:?}"));
    for name in ["pty_n", "added_echo_p95_us", "ghost_p95_us", "added_display_p95_us",
                 "baseline_echo_p95_us", "baseline_ghost_p95_us", "cold_us", "warm_p95_us"] {
        let Some(value) = metrics[name].as_u64() else { return false };
        report.push_str(&format!(" {name}={value}"));
    }
    // The probe returns measurements only after verifying both rankings,
    // stability across a switch and unsafe-input suppression in the live ZLE.
    metrics["pty_n"] == 10 && metrics["added_echo_p95_us"].as_u64().unwrap() < 5000
        && metrics["ghost_p95_us"].as_u64().unwrap() <= 30000
}
