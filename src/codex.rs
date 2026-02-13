use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::config::Config;

fn normalized_agent_and_effort(input: &str) -> (String, Option<String>) {
    let trimmed = input.trim();
    let mut parts = trimmed.split_whitespace().filter(|part| !part.is_empty());
    let model = match parts.next() {
        Some(v) => v.to_lowercase(),
        None => String::new(),
    };
    let effort = parts
        .next()
        .and_then(|value| {
            let lower = value.to_lowercase();
            match lower.as_str() {
                "low" | "medium" | "high" => Some(lower),
                _ => None,
            }
        })
        .filter(|_| parts.next().is_none());
    (model, effort)
}

fn has_model_reasoning_effort_arg(existing: &[String]) -> bool {
    existing
        .iter()
        .any(|arg| arg.contains("model_reasoning_effort"))
}

fn sanitize_codex_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut bypass_seen = false;
    let mut skip_next = false;

    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }

        if arg == "-o" || arg == "--output" || arg == "--output-file" {
            skip_next = true;
            continue;
        }
        if arg.starts_with("-o=") || arg.starts_with("--output=") || arg.starts_with("--output-file=") {
            continue;
        }
        if arg == "--dangerously-bypass-approvals-and-sandbox" {
            if bypass_seen {
                continue;
            }
            bypass_seen = true;
        }
        out.push(arg.clone());
    }

    out
}

fn is_noise_line(line: &str) -> bool {
    let v = line.trim();
    if v.is_empty() {
        return false;
    }
    let lower = v.to_lowercase();
    let looks_like_timestamp = matches!(
        lower.chars().next(),
        Some('2' | '1') if lower.len() > 5 && lower.contains('z')
    );
    if looks_like_timestamp {
        return true;
    }

    v.starts_with("--------")
        || lower.starts_with("openai codex")
        || lower.starts_with("codex")
        || lower.starts_with("workdir:")
        || lower.starts_with("model:")
        || lower.starts_with("provider:")
        || lower.starts_with("approval:")
        || lower.starts_with("sandbox:")
        || lower.starts_with("reasoning effort:")
        || lower.starts_with("reasoning summaries:")
        || lower.starts_with("session id:")
        || lower.starts_with("mcp startup")
        || lower == "user"
        || lower == "assistant"
        || lower == "exec"
        || lower.starts_with("error ")
        || lower.starts_with("warn ")
        || lower.contains("state db missing rollout path")
        || lower.contains("record_discrepancy")
        || lower.starts_with("report written to")
        || lower.contains("has been replaced")
        || lower.contains("this path")
        || lower.contains("has been replaced with")
}

pub fn sanitize_report(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        if is_noise_line(line) {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out.trim().to_string()
}

pub fn run_with_timeout(cmd: &mut Command, timeout: Duration) -> io::Result<std::process::ExitStatus> {
    let mut child = cmd.spawn()?;
    let started = Instant::now();

    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }

        if started.elapsed() >= timeout {
            let _ = child.kill();
            return child.wait();
        }

        thread::sleep(Duration::from_millis(250));
    }
}

pub fn codex_to_file(
    cfg: &Config,
    agent_override: Option<&str>,
    prompt: &str,
    project_path: &PathBuf,
    output_file: &PathBuf,
    timeout: Duration,
) -> io::Result<std::process::ExitStatus> {
    let mut cmd = Command::new(&cfg.codex_binary);
    cmd.current_dir(project_path);
    cmd.arg("exec");
    let codex_args = sanitize_codex_args(&cfg.codex_args);
    cmd.args(&codex_args);

    let agent_spec = agent_override.unwrap_or(&cfg.agent);
    let (agent, effort) = normalized_agent_and_effort(agent_spec);
    cmd.args([cfg.agent_flag.as_str(), agent.as_str()]);
    if let Some(level) = effort {
        if !has_model_reasoning_effort_arg(&cfg.codex_args) {
            let reasoning_arg = format!("model_reasoning_effort='{}'", level);
            cmd.arg("-c");
            cmd.arg(reasoning_arg);
        }
    }

    if let Some(parent) = output_file.parent() {
        fs::create_dir_all(parent)?;
    }
    let output_target = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(output_file)?;
    let stderr_target = output_target.try_clone().map_err(|err| io::Error::new(err.kind(), err.to_string()))?;
    cmd.stdout(Stdio::from(output_target));
    cmd.stderr(Stdio::from(stderr_target));

    if cfg.prompt_flag.is_empty() {
        cmd.arg(prompt);
    } else {
        cmd.args([cfg.prompt_flag.as_str(), prompt]);
    }

    run_with_timeout(&mut cmd, timeout)
}

pub fn dedupe_and_append(
    _cfg: &Config,
    _project_path: &PathBuf,
    shared_target: &PathBuf,
    dedupe_lock: &std::sync::Arc<std::sync::Mutex<()>>,
    round: usize,
    report_files: &[PathBuf],
    _output_path: &PathBuf,
    _attempt_timeout: Duration,
) -> Result<usize, String> {
    let current_plan = fs::read_to_string(shared_target).unwrap_or_else(|_| "".to_string());
    let mut round_reports = String::new();
    let mut merged_issue_count = 0usize;
    for path in report_files {
        let text = fs::read_to_string(path)
            .map_err(|e| format!("read agent report {}: {}", path.display(), e))?;
        let report_content = sanitize_report(&text);

        if !report_content.is_empty() && is_valid_qa_report(&report_content) {
            round_reports.push_str(&format!(
                "\n\n### Agent Report: {}\n{}",
                path.display(),
                report_content
            ));
            merged_issue_count = merged_issue_count.saturating_add(count_report_issues(&report_content));
        }
    }

    let _guard = dedupe_lock
        .lock()
        .map_err(|e| format!("dedupe lock poisoned: {}", e))?;

    let merged_block = round_reports.trim();
    if merged_block.is_empty() {
        return Ok(0);
    }
    if merged_block.eq_ignore_ascii_case("No new issues this round.") {
        return Ok(0);
    }

    append_to_plan(&current_plan, shared_target, round, merged_block)
        .map(|()| merged_issue_count)
}

fn is_valid_qa_report(report: &str) -> bool {
    let mut has_status = false;
    let mut has_issue_block = false;
    let mut has_no_new_issues_line = false;
    let mut has_notes_block = false;

    for line in report.lines() {
        let normalized = line.to_ascii_lowercase();
        let trimmed = normalized.trim();
        if trimmed.is_empty() {
            continue;
        }

        if trimmed.starts_with("qa_status:") || trimmed.starts_with("qa status:") {
            has_status = true;
        }

        if trimmed.starts_with("### findings") {
            has_issue_block = true;
        }

        if trimmed.contains("[issue-") {
            has_issue_block = true;
        }

        if trimmed.starts_with("### notes") {
            has_notes_block = true;
        }

        if trimmed.contains("no issues found") || trimmed.contains("no new issues found") {
            has_no_new_issues_line = true;
        }
    }

    let has_body = has_issue_block || has_no_new_issues_line || has_notes_block;
    has_status && has_body
}

fn count_report_issues(report: &str) -> usize {
    let mut count = 0usize;
    for line in report.lines() {
        let normalized = line.trim().to_ascii_lowercase();
        if normalized.is_empty() {
            continue;
        }

        if normalized.starts_with("### findings") && !normalized.contains("no new issues") {
            continue;
        }
        if normalized.starts_with('-')
            && (normalized.contains("[critical]")
                || normalized.contains("[high]")
                || normalized.contains("[medium]")
                || normalized.contains("[low]")
                || normalized.contains("[issue-"))
        {
            count = count.saturating_add(1);
        }
    }
    count
}

fn append_to_plan(
    current_plan: &str,
    shared_target: &PathBuf,
    round: usize,
    merged_block: &str,
) -> Result<(), String> {
    let mut target = OpenOptions::new()
        .create(true)
        .append(true)
        .write(true)
        .open(shared_target)
        .map_err(|e| format!("open target file: {}", e))?;

    if current_plan.trim().is_empty() {
        target
            .write_all(b"# Remediation Plan\n\n")
            .map_err(|e| format!("append target file: {}", e))?;
    } else {
        target
            .write_all(b"\n")
            .map_err(|e| format!("append target file: {}", e))?;
    }

    target
        .write_all(format!("## Round {}\n", round).as_bytes())
        .and_then(|_| target.write_all(merged_block.as_bytes()))
        .and_then(|_| target.write_all(b"\n\n"))
        .map_err(|e| format!("append target file: {}", e))?;
    Ok(())
}
