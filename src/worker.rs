use std::fs::{self, OpenOptions};
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use chrono::{SecondsFormat, Utc};

use crate::codex::{codex_to_file, sanitize_report};
use crate::config::Config;
use crate::events::AgentEvent;
use crate::path_utils::{attempt_output_path, cleanup_agent_output_path};

fn parse_status(text: &str) -> Option<bool> {
    let mut inferred_no_findings = false;
    let mut inferred_fail_from_findings = false;
    let mut saw_wrapped_report_ack = false;

    for line in text.lines() {
        let normalized = line.trim().to_lowercase();
        if normalized.is_empty() {
            continue;
        }

        if normalized.starts_with("report written to")
            || normalized.contains("has been replaced with")
            || normalized.contains("report has been written")
        {
            saw_wrapped_report_ack = true;
        }

        let is_status_line = normalized.contains("qa status")
            || normalized.contains("qa_status")
            || normalized.starts_with("qa_status")
            || normalized.starts_with("qa_result")
            || normalized.starts_with("status:")
            || normalized.starts_with("result:");

        if !is_status_line {
            continue;
        }

        if normalized.contains("pass") && !normalized.contains("fail") {
            return Some(true);
        }
        if normalized.contains("fail") || normalized.contains("not pass") {
            return Some(false);
        }

        if normalized.contains("failed") && normalized.contains("qa") {
            return Some(false);
        }
    }

    for line in text.lines() {
        let normalized = line.trim().to_lowercase();
        if normalized.is_empty() {
            continue;
        }

        if normalized.contains("no issues") || normalized.contains("no findings")
            || normalized.contains("no qa issues") || normalized.contains("pass with no")
            || normalized.contains("all checks passed")
            || normalized.contains("no blockers")
        {
            inferred_no_findings = true;
            continue;
        }

        if normalized.starts_with("[p1]")
            || normalized.starts_with("[p2]")
            || normalized.starts_with("[p3]")
            || normalized.starts_with("[p4]")
            || normalized.starts_with("- [issue-")
            || normalized.contains("[issue-")
            || normalized.contains("[critical]")
            || normalized.contains("[high]")
            || normalized.contains("[medium]")
            || normalized.contains("[low]")
        {
            inferred_fail_from_findings = true;
        }
    }

    if inferred_fail_from_findings && !inferred_no_findings {
        return Some(false);
    }

    if inferred_no_findings {
        return Some(true);
    }

    if saw_wrapped_report_ack {
        return Some(false);
    }

    None
}

fn looks_like_qa_report_body(text: &str) -> bool {
    let normalized = text.to_ascii_lowercase();
    if normalized.contains("### findings") || normalized.contains("### notes") {
        return true;
    }
    if normalized.contains("[issue-") || normalized.contains("[critical]") || normalized.contains("[high]") || normalized.contains("[medium]") || normalized.contains("[low]") {
        return true;
    }
    let no_new =
        normalized.contains("no issues") || normalized.contains("no findings") || normalized.contains("no blockers") || normalized.contains("pass with no");
    if no_new {
        return true;
    }
    normalized.lines().any(|line| {
        let trimmed = line.trim();
        trimmed.starts_with("-") && trimmed.contains("report")
            || trimmed.starts_with("*") && trimmed.contains("report")
    })
}

fn emit_status(line: &str) {
    println!(
        "[{}] {}",
        Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
        line
    );
}

pub fn spawn_agent_worker(
    cfg: Config,
    index: usize,
    attempt: usize,
    event_tx: mpsc::Sender<AgentEvent>,
    stop_all: Arc<AtomicBool>,
    attempt_timeout: Duration,
) -> JoinHandle<()> {
    let report_template = cfg.report_file_template.clone();
    let attempt_report = attempt_output_path(&cfg.output_dir, &report_template, index, attempt);

    emit_status(&format!(
        "agent-{:02} scheduled -> {:?}",
        index, attempt_report
    ));

    thread::spawn(move || {
        if stop_all.load(Ordering::SeqCst) {
            let _ = event_tx.send(AgentEvent::Exhausted);
            return;
        }

        let _ = cleanup_agent_output_path(&attempt_report);
        let _ = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&attempt_report);

        let target_file = cfg.project_path.join(cfg.target_file.replace("{filename}", &cfg.filename));
        let existing_plan = fs::read_to_string(&target_file).unwrap_or_default();
        let unique_name = attempt_report
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or("agent-report")
            .to_string();
        let report_path = attempt_report.to_string_lossy();
        let prompt = cfg
            .prompt_template
            .replace("{filename}", &cfg.filename)
            .replace("{unique_actor_filename}", &unique_name)
            .replace("{agent_report_file}", report_path.as_ref())
            .replace("{agent_report_path}", report_path.as_ref())
            .replace("{global_plan_file}", existing_plan.as_str())
            .replace("{global_plan}", existing_plan.as_str());

        let _ = event_tx.send(AgentEvent::Started {
            index,
            attempt,
            report_file: attempt_report.clone(),
        });

        let status = match codex_to_file(
            &cfg,
            None,
            &prompt,
            &cfg.project_path,
            &attempt_report,
            attempt_timeout,
        ) {
            Ok(status) => status,
            Err(err) => {
                let _ = event_tx.send(AgentEvent::AttemptResult {
                    index,
                    attempt,
                    report_file: attempt_report,
                    status: -1,
                    reason: format!("failed to execute codex: {}", err),
                    passed: false,
                });
                return;
            }
        };

        let status_code = status.code().unwrap_or(-1);
        let text = match fs::read_to_string(&attempt_report) {
            Ok(value) => {
                let cleaned = sanitize_report(&value);
                let parsed_status = parse_status(&value);
                if cleaned.is_empty() {
                    emit_status(&format!(
                        "agent-{:02} attempt {:02} produced empty output after sanitize",
                        index, attempt
                    ));
                    let _ = event_tx.send(AgentEvent::AttemptResult {
                        index,
                        attempt,
                        report_file: attempt_report,
                        status: status_code,
                        reason: "[MALFORMED] Could not find QA report content after sanitization".to_string(),
                        passed: false,
                    });
                    return;
                }

                if parsed_status.is_some() && !looks_like_qa_report_body(&cleaned) {
                    emit_status(&format!(
                        "agent-{:02} attempt {:02} has status but missing report body",
                        index, attempt
                    ));
                    let _ = event_tx.send(AgentEvent::AttemptResult {
                        index,
                        attempt,
                        report_file: attempt_report.clone(),
                        status: status_code,
                        reason: "[MALFORMED] QA report missing expected body (Findings/Notes)".to_string(),
                        passed: false,
                    });
                    return;
                }

                if let Err(err) = OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(true)
                    .open(&attempt_report)
                    .and_then(|mut handle| handle.write_all(cleaned.as_bytes()))
                {
                    let _ = event_tx.send(AgentEvent::AttemptResult {
                        index,
                        attempt,
                        report_file: attempt_report,
                        status: status_code,
                        reason: format!("failed to rewrite sanitized report: {}", err),
                        passed: false,
                    });
                    return;
                }

                cleaned
            }
            Err(err) => {
                let _ = event_tx.send(AgentEvent::AttemptResult {
                    index,
                    attempt,
                    report_file: attempt_report,
                    status: status_code,
                    reason: format!("read report: {}", err),
                    passed: false,
                });
                return;
            }
        };

        let parse_status_result = parse_status(&text);
        let passed = parse_status_result.unwrap_or(false);
        let reason = match parse_status_result {
            Some(true) => "QA parsed: PASS".to_string(),
            Some(false) => "QA parsed: FAIL".to_string(),
            None => "[MALFORMED] No explicit status marker".to_string(),
        };

        let _ = event_tx.send(AgentEvent::AttemptResult {
            index,
            attempt,
            report_file: attempt_report,
            status: status_code,
            reason,
            passed,
        });
    })
}
