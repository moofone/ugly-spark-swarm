use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::process;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{SecondsFormat, Utc};

mod config;
mod codex;
mod events;
mod path_utils;
mod worker;

use codex::dedupe_and_append;
use config::parse_args;
use events::AgentEvent;
use path_utils::ensure_output_dir;
use worker::spawn_agent_worker;

fn emit_status_err(prefix: &str, line: &str) {
    eprintln!(
        "[{}] {}{}",
        Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
        prefix,
        line
    );
    let _ = io::stderr().flush();
}

fn emit_status(prefix: &str, line: &str) {
    println!(
        "[{}] {}{}",
        Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
        prefix,
        line
    );
}

fn main() {
    emit_status_err("[INIT] starting codex-swarm-runner", "");
    let mut cfg = match parse_args() {
        Ok(v) => v,
        Err(err) => {
            emit_status_err("", &format!("{}", err));
            process::exit(1);
        }
    };

    emit_status_err(
        "[INIT] args parsed",
        &format!(
            " project={} count={} target_file={} timeout={}s max_attempts={}",
            cfg.project_path.display(),
            cfg.count,
            cfg.target_file,
            cfg.max_runtime_seconds,
            cfg.max_attempts,
        ),
    );

    if cfg.count == 0 {
        emit_status_err("[INIT ERROR] ", "count must be >= 1");
        process::exit(1);
    }
    if cfg.max_attempts == 0 {
        emit_status_err("[INIT ERROR] ", "--max-retry-attempts must be >= 1");
        process::exit(1);
    }

    emit_status_err("[INIT] preparing output directory", "");
    cfg.output_dir = cfg.project_path.join(cfg.output_dir.clone());
    if let Err(err) = ensure_output_dir(&cfg.output_dir) {
        emit_status_err(
            "[INIT ERROR] failed to create output directory ",
            &format!("{:?}: {}", cfg.output_dir, err),
        );
        process::exit(1);
    }

    let target_file = cfg.target_file.replace("{filename}", &cfg.filename);
    let target_file_path = cfg.project_path.join(&target_file);
    if let Some(parent) = target_file_path.parent() {
        if let Err(err) = fs::create_dir_all(parent) {
            emit_status_err(
                "",
                &format!(
                    "failed to create directories for target file {}: {}",
                    target_file_path.display(),
                    err
                ),
            );
            process::exit(1);
        }
    }
    if cfg.ensure_target_file {
        if let Err(err) = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&target_file_path)
        {
            emit_status_err(
                "[INIT ERROR] failed to create target file ",
                &format!("{}: {}", target_file_path.display(), err),
            );
            process::exit(1);
        }
    }

    let (event_tx, event_rx) = mpsc::channel::<AgentEvent>();
    let total_timeout = Duration::from_secs(cfg.max_runtime_seconds.max(1));
    let attempt_timeout = Duration::from_secs(
        if cfg.attempt_timeout_seconds == 0 {
            cfg.max_runtime_seconds.max(1)
        } else {
            cfg.attempt_timeout_seconds.max(1)
        },
    );
    let shared_append_lock = Arc::new(Mutex::new(()));
    let stop_all = Arc::new(AtomicBool::new(false));

    let mut attempts = vec![0usize; cfg.count];
    let mut done = vec![false; cfg.count];
    let mut passed = vec![false; cfg.count];
    let mut total_issues = 0usize;
    let mut started = 0usize;
    let mut final_exit_code = 0i32;
    let mut timeout_hit = false;
    let mut issue_abort = false;
    let start_time = Instant::now();

    for round in 1..=cfg.max_attempts {
    let active_indices: Vec<usize> = done
            .iter()
            .enumerate()
            .filter_map(|(idx, done)| if !*done { Some(idx + 1) } else { None })
            .collect();

        if active_indices.is_empty() {
            break;
        }

        let elapsed = start_time.elapsed();
        if elapsed >= total_timeout {
            emit_status(
                "",
                &format!(
                    "timeout reached ({}s), stopping supervision and finalizing target plan",
                    cfg.max_runtime_seconds
                ),
            );
            timeout_hit = true;
            stop_all.store(true, Ordering::SeqCst);
            break;
        }

        emit_status(
            "",
            &format!(
                "[ROUND {:02}] starting {} active agents ({} max)",
                round,
                active_indices.len(),
                active_indices.len()
            ),
        );

        let mut handles = Vec::with_capacity(active_indices.len());
        let mut round_files = Vec::with_capacity(active_indices.len());

        for index in active_indices.iter() {
            let attempt = attempts[index - 1] + 1;
            attempts[index - 1] = attempt;
            let cfg = cfg.clone();
            let thread_tx = event_tx.clone();
            let stop_all = Arc::clone(&stop_all);
            handles.push((
                *index,
                attempt,
                spawn_agent_worker(
                    cfg,
                    *index,
                    attempt,
                    thread_tx,
                    stop_all,
                    attempt_timeout,
                ),
            ));
        }

        let mut completed_this_round = 0usize;
        let mut round_results: Vec<(usize, usize, bool, PathBuf)> = Vec::new();

        while completed_this_round < active_indices.len() {
            let wait_time = total_timeout.saturating_sub(start_time.elapsed());
            let event = event_rx.recv_timeout(wait_time);
            match event {
                Ok(AgentEvent::Started {
                    index,
                    attempt,
                    report_file,
                }) => {
                    started += 1;
                    emit_status(
                        "",
                        &format!(
                            "[STARTED {:02}] agent-{:02} attempt {:02} -> {:?}",
                            started, index, attempt, report_file
                        ),
                    );
                }
                Ok(AgentEvent::AttemptResult {
                    index,
                    attempt,
                    report_file,
                    status,
                    reason,
                    passed,
                }) => {
                    completed_this_round += 1;
                    round_files.push(report_file.clone());
                    round_results.push((index, attempt, passed, report_file.clone()));
                    if passed {
                        emit_status(
                            "",
                            &format!(
                                "[PASS] agent-{:02} attempt {:02}: {:?} exit={} reason={}",
                                index, attempt, report_file, status, reason
                            ),
                        );
                    } else {
                        if reason.contains("[MALFORMED]") {
                            emit_status_err(
                                "",
                                &format!(
                                    "[MALFORMED] agent-{:02} attempt {:02}: {:?} exit={} reason={}",
                                    index, attempt, report_file, status, reason
                                ),
                            );
                        } else {
                        emit_status_err(
                            "",
                            &format!(
                                "[FAIL] agent-{:02} attempt {:02}: {:?} exit={} reason={}",
                                index, attempt, report_file, status, reason
                            ),
                        );
                        }
                        final_exit_code = 1;
                    }
                }
                Ok(AgentEvent::Exhausted) => {
                    completed_this_round += 1;
                    emit_status_err(
                        "",
                        "agent terminated due to global timeout while waiting",
                    );
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    emit_status(
                        "",
                        &format!(
                            "timeout reached ({}s), stopping supervision and finalizing target plan",
                            cfg.max_runtime_seconds
                        ),
                    );
                    timeout_hit = true;
                    stop_all.store(true, Ordering::SeqCst);
                    break;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    emit_status_err("", "worker channel disconnected unexpectedly");
                    break;
                }
            }
        }

        for handle in handles {
            let _ = handle.2.join();
        }

        if !round_files.is_empty() {
            let dedupe_file = cfg.output_dir.join(format!("dedupe-round-{:02}.md", round));
            match dedupe_and_append(
                &cfg,
                &cfg.project_path,
                &target_file_path,
                &shared_append_lock,
                round,
                &round_files,
                &dedupe_file,
                attempt_timeout,
            ) {
                Ok(added) => {
                    total_issues = total_issues.saturating_add(added);
                    emit_status(
                        "",
                        &format!(
                            "[MERGE] round {} complete ({} issue(s) appended from {} report file(s))",
                            round, added, round_files.len()
                        ),
                    );
                    if cfg.issue_abort_limit > 0 && total_issues >= cfg.issue_abort_limit {
                        issue_abort = true;
                        stop_all.store(true, Ordering::SeqCst);
                        emit_status(
                            "",
                            &format!(
                                "[ABORT] issue abort limit reached: {}/{}",
                                total_issues, cfg.issue_abort_limit
                            ),
                        );
                        break;
                    }
                }
                Err(err) => {
                    emit_status_err(
                        "",
                        &format!("[MERGE] round {} failed: {}", round, err),
                    );
                }
            }
        }

        for (index, _attempt, pass, _path) in round_results {
            if pass {
                passed[index - 1] = true;
                done[index - 1] = true;
            } else if attempts[index - 1] >= cfg.max_attempts {
                done[index - 1] = true;
            }
        }

        if timeout_hit {
            break;
        }
    }

    if issue_abort {
        emit_status(
            "",
            &format!(
                "completed with issue abort limit reached: {} issues written to {:?}",
                total_issues, target_file_path
            ),
        );
        return;
    }

    for state in done.iter() {
        if !*state {
            final_exit_code = 1;
        }
    }

    if final_exit_code == 0 && !timeout_hit && passed.iter().all(|v| *v) {
        emit_status(
            "",
            &format!(
                "completed: all agents passed and wrote remediation updates to {:?}",
                target_file_path
            ),
        );
    } else {
        if timeout_hit {
            emit_status(
                "",
                &format!(
                    "completed with timeout: partial remediation written to {:?}",
                    target_file_path
                ),
            );
        } else {
            emit_status_err(
                "",
                &format!(
                    "completed with failures: remediation written to {:?}",
                    target_file_path
                ),
            );
        }
        process::exit(1);
    }
}
