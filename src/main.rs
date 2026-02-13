use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
struct Config {
    project_path: PathBuf,
    count: usize,
    filename: String,
    target_file: String,
    ensure_target_file: bool,
    report_file_template: String,
    prompt_template: String,
    max_runtime_seconds: u64,
    codex_binary: String,
    agent: String,
    merge_agent: String,
    agent_flag: String,
    prompt_flag: String,
    output_dir: PathBuf,
    codex_args: Vec<String>,
    merge_prompt_template: String,
}

fn parse_usize(name: &str, value: &str) -> Result<usize, String> {
    value
        .parse::<usize>()
        .map_err(|e| format!("invalid {} `{}`: {}", name, value, e))
}

fn parse_u64(name: &str, value: &str) -> Result<u64, String> {
    value
        .parse::<u64>()
        .map_err(|e| format!("invalid {} `{}`: {}", name, value, e))
}

fn run_with_timeout(cmd: &mut Command, timeout: Duration) -> io::Result<std::process::ExitStatus> {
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

fn parse_args() -> Result<Config, String> {
    let cwd = env::current_dir().map_err(|e| format!("failed to resolve cwd: {}", e))?;
    let mut cfg = Config {
        project_path: cwd,
        count: 3,
        filename: "REM_6.md".to_string(),
        target_file: "spec/{filename}".to_string(),
        ensure_target_file: true,
        report_file_template: "agent-{index}.md".to_string(),
        prompt_template:
            "Perform QA Pass. Store this data in /{unique_actor_filename}.md".to_string(),
        codex_binary: "/opt/homebrew/bin/codex".to_string(),
        max_runtime_seconds: 120,
        agent: "gpt-5-codex".to_string(),
        merge_agent: "gpt-5-codex".to_string(),
        agent_flag: "--model".to_string(),
        prompt_flag: String::new(),
        output_dir: PathBuf::from("agent-swarm-outputs"),
        codex_args: vec![
            "-c".to_string(),
            "model_reasoning_effort='medium'".to_string(),
            "--dangerously-bypass-approvals-and-sandbox".to_string(),
        ],
        merge_prompt_template: "You are a senior technical writer. Merge the markdown reports into a final remediation plan.\n\nUse this order and preserve each section heading if present:\n{reports}\n\nCreate a single consolidated report and write the result directly to {target_file} as valid markdown.\nKeep actionable items at the top and deduplicate repeated findings."
            .to_string(),
    };

    let args: Vec<String> = env::args().collect();
    let mut i = 1;

    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                usage();
                std::process::exit(0);
            }
            "--project" => {
                i += 1;
                if i >= args.len() {
                    return Err("--project requires a path".to_string());
                }
                cfg.project_path = PathBuf::from(&args[i]);
            }
            "--count" => {
                i += 1;
                if i >= args.len() {
                    return Err("--count requires a number".to_string());
                }
                cfg.count = parse_usize("--count", &args[i])?;
            }
            "--filename" => {
                i += 1;
                if i >= args.len() {
                    return Err("--filename requires a value".to_string());
                }
                cfg.filename = args[i].clone();
            }
            "--target-file" => {
                i += 1;
                if i >= args.len() {
                    return Err("--target-file requires a value".to_string());
                }
                cfg.target_file = args[i].clone();
            }
            "--no-ensure-target-file" => {
                cfg.ensure_target_file = false;
            }
            "--timeout-seconds" => {
                i += 1;
                if i >= args.len() {
                    return Err("--timeout-seconds requires a number".to_string());
                }
                cfg.max_runtime_seconds = parse_u64("--timeout-seconds", &args[i])?;
            }
            "--report-template" => {
                i += 1;
                if i >= args.len() {
                    return Err("--report-template requires a value".to_string());
                }
                cfg.report_file_template = args[i].clone();
            }
            "--prompt" => {
                i += 1;
                if i >= args.len() {
                    return Err("--prompt requires a value".to_string());
                }
                cfg.prompt_template = args[i].clone();
            }
            "--codex-binary" => {
                i += 1;
                if i >= args.len() {
                    return Err("--codex-binary requires a value".to_string());
                }
                cfg.codex_binary = args[i].clone();
            }
            "--agent" => {
                i += 1;
                if i >= args.len() {
                    return Err("--agent requires a value".to_string());
                }
                cfg.agent = args[i].clone();
            }
            "--merge-agent" => {
                i += 1;
                if i >= args.len() {
                    return Err("--merge-agent requires a value".to_string());
                }
                cfg.merge_agent = args[i].clone();
            }
            "--agent-flag" => {
                i += 1;
                if i >= args.len() {
                    return Err("--agent-flag requires a value".to_string());
                }
                cfg.agent_flag = args[i].clone();
            }
            "--prompt-flag" => {
                i += 1;
                if i >= args.len() {
                    return Err("--prompt-flag requires a value".to_string());
                }
                cfg.prompt_flag = args[i].clone();
            }
            "--output-dir" => {
                i += 1;
                if i >= args.len() {
                    return Err("--output-dir requires a value".to_string());
                }
                cfg.output_dir = PathBuf::from(&args[i]);
            }
            "--codex-arg" => {
                i += 1;
                if i >= args.len() {
                    return Err("--codex-arg requires a value".to_string());
                }
                cfg.codex_args.push(args[i].clone());
            }
            "--merge-prompt" => {
                i += 1;
                if i >= args.len() {
                    return Err("--merge-prompt requires a value".to_string());
                }
                cfg.merge_prompt_template = args[i].clone();
            }
            "--" => {
                cfg.codex_args.extend(args.iter().skip(i + 1).cloned());
                break;
            }
            other => {
                return Err(format!("unknown argument: {}\nUse --help for options", other));
            }
        }
        i += 1;
    }

    Ok(cfg)
}

fn usage() {
    let msg = "Usage: codex-swarm-runner [options]\n\
\nOptions:\n\
  --project <path>             Project directory for each agent run (default: current dir)\n\
  --count <n>                  Number of agents to launch (default: 3)\n\
  --filename <name>             Filename token in prompt (default: REM_6.md)\n\
  --target-file <path>          Target file to ensure exists (default: spec/{filename})\n\
  --no-ensure-target-file       Skip creating the target file\n\
  --timeout-seconds <seconds>   Max runtime before merging (default: 120)\n\
  --report-template <template>  Worker report file template (default: agent-{index}.md)\n\
  --merge-agent <name>          Agent used for merge pass (default: gpt-5-codex)\n\
  --prompt <template>           Prompt template (default: 'Perform QA Pass. Store this data in /{unique_actor_filename}.md')\n\
  --merge-prompt <template>     Prompt for merge agent (default: merge into {target_file})\n\
  --codex-binary <path>        Path/name of codex CLI binary (default: /opt/homebrew/bin/codex)\n\
  --agent <name>                Agent/model to pass (default: gpt-5-codex)\n\
  --agent-flag <flag>           Flag name used for agent argument (default: --model)\n\
  --prompt-flag <flag>          Flag name used for prompt argument (default: positional)\n\
  --output-dir <path>           Directory for per-agent logs (default: agent-swarm-outputs)\n\
  --codex-arg <arg>            Extra arg passed to codex command (repeatable)\n\
  --help                        Show this message\n\
\
Default prompt template:\n  Perform QA Pass. Store this data in /{unique_actor_filename}.md\n\
  A common pattern:\n  codex-swarm-runner \\\n    --count 10 \\\n    --filename REM_6.md \\\n    --agent 'gpt-5-codex'";
    println!("{}", msg);
}

#[derive(Debug)]
struct AgentResult {
    index: usize,
    report_file: PathBuf,
    status: i32,
}

#[derive(Debug)]
enum AgentEvent {
    Started(usize),
    Finished {
        index: usize,
        report_file: PathBuf,
        status: i32,
        success: bool,
    },
    Failed {
        index: usize,
        report_file: PathBuf,
        error: String,
    },
}

fn ensure_output_dir(path: &PathBuf) -> io::Result<()> {
    fs::create_dir_all(path)
}

fn main() {
    let cfg = match parse_args() {
        Ok(v) => v,
        Err(err) => {
            eprintln!("{}", err);
            std::process::exit(1);
        }
    };

    if cfg.count == 0 {
        eprintln!("count must be >= 1");
        std::process::exit(1);
    }

    if let Err(err) = ensure_output_dir(&cfg.output_dir) {
        eprintln!("failed to create output directory {:?}: {}", cfg.output_dir, err);
        std::process::exit(1);
    }

    let target_file = cfg.target_file.replace("{filename}", &cfg.filename);
    let target_file_path = cfg.project_path.join(&target_file);
    if cfg.ensure_target_file {
        if let Some(parent) = target_file_path.parent() {
            if let Err(err) = fs::create_dir_all(parent) {
                eprintln!(
                    "failed to create directories for target file {}: {}",
                    target_file_path.display(),
                    err
                );
                std::process::exit(1);
            }
        }
        if let Err(err) = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&target_file_path)
        {
            eprintln!(
                "failed to ensure target file {}: {}",
                target_file_path.display(),
                err
            );
            std::process::exit(1);
        }
    }

    let mut handles = Vec::with_capacity(cfg.count);
    let (event_tx, event_rx) = mpsc::channel::<AgentEvent>();
    let prompt_template = cfg.prompt_template.clone();
    let total_timeout = Duration::from_secs(cfg.max_runtime_seconds);

    for i in 0..cfg.count {
        let cfg = cfg.clone();
        let report_file = cfg
            .output_dir
            .join(cfg.report_file_template.replace("{index}", &format!("{:02}", i + 1)));
        let unique_actor_filename = {
            let stem = report_file
                .file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or("agent-report");
            if let Some(parent) = report_file.parent() {
                let parent = parent.to_string_lossy().replace('\\', "/");
                if parent.is_empty() {
                    stem.to_string()
                } else {
                    format!("{}/{}", parent, stem)
                }
            } else {
                stem.to_string()
            }
        };
        let prompt = prompt_template
            .replace("{filename}", &cfg.filename)
            .replace("{file}", &cfg.filename)
            .replace("{target_file}", &target_file)
            .replace("{unique_actor_filename}", &unique_actor_filename);

        if let Err(err) = fs::remove_file(&report_file) {
            if err.kind() != std::io::ErrorKind::NotFound {
                eprintln!(
                    "agent-{:02} failed to clear previous report {:?}: {}",
                    i + 1,
                    report_file,
                    err
                );
                std::process::exit(1);
            }
        }

        println!(
            "agent-{:02} scheduled -> {:?}",
            i + 1,
            report_file
        );

        let thread_tx = event_tx.clone();
        let handle = thread::spawn(move || {
            let _ = thread_tx.send(AgentEvent::Started(i + 1));
            if let Some(parent) = report_file.parent() {
                if let Err(err) = fs::create_dir_all(parent) {
                    let _ = thread_tx.send(AgentEvent::Failed {
                        index: i + 1,
                        report_file: report_file.clone(),
                        error: format!(
                            "failed to create report directory {:?}: {}",
                            parent,
                            err
                        ),
                    });
                    return Err(format!(
                        "failed to create report directory {:?}: {}",
                        parent,
                        err
                    ));
                }
            }

            let mut stdout = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&report_file)
                .map_err(|err| {
                    let err = format!("failed to create report file {:?}: {}", report_file, err);
                    let _ = thread_tx.send(AgentEvent::Failed {
                        index: i + 1,
                        report_file: report_file.clone(),
                        error: err.clone(),
                    });
                    err
                })?;

            writeln!(
                stdout,
                "=== Starting agent-{:02} for project {:?} ===",
                i + 1,
                cfg.project_path
            )
            .map_err(|err| err.to_string())?;

            let stdout_for_child = stdout
                .try_clone()
                .map_err(|err| format!("failed to clone output file: {}", err))?;
            let stderr = stdout_for_child
                .try_clone()
                .map_err(|err| format!("failed to clone output file: {}", err))?;

            let mut cmd = Command::new(&cfg.codex_binary);
            cmd.current_dir(&cfg.project_path);
            cmd.arg("exec");
            cmd.args(&cfg.codex_args);
            cmd.args([cfg.agent_flag.as_str(), cfg.agent.as_str()]);
            if cfg.prompt_flag.is_empty() {
                cmd.arg(prompt.as_str());
            } else {
                cmd.args([cfg.prompt_flag.as_str(), prompt.as_str()]);
            }
            cmd.stdout(Stdio::from(stdout_for_child));
            cmd.stderr(Stdio::from(stderr));

            let status = run_with_timeout(&mut cmd, total_timeout).map_err(|e| {
                let err = format!(
                    "failed to execute {} (check --codex-binary): {}",
                    cfg.codex_binary,
                    e
                );
                let _ = thread_tx.send(AgentEvent::Failed {
                    index: i + 1,
                    report_file: report_file.clone(),
                    error: err.clone(),
                });
                err
            })?;
            let status_code = status.code().unwrap_or(-1);
            let success = status.success();
            let _ = thread_tx.send(AgentEvent::Finished {
                index: i + 1,
                report_file: report_file.clone(),
                status: status_code,
                success,
            });
            if !success {
                writeln!(
                    stdout,
                    "=== Agent finished with status {} ===",
                    status
                )
                .map_err(|err| err.to_string())?;
            }
            Ok::<AgentResult, String>(AgentResult {
                index: i + 1,
                report_file,
                status: status_code,
            })
        });

        handles.push(handle);
    }

    let mut had_error = false;
    let mut results = Vec::with_capacity(cfg.count);
    let mut received_completions = 0usize;
    let mut started = 0usize;
    let start_time = Instant::now();

    loop {
        if received_completions == cfg.count {
            break;
        }

        let elapsed = start_time.elapsed();
        if elapsed >= total_timeout {
            println!(
                "timeout reached ({}s), starting merge with {} completed workers",
                cfg.max_runtime_seconds, received_completions
            );
            break;
        }

        let wait_time = total_timeout.saturating_sub(elapsed);
        match event_rx.recv_timeout(wait_time) {
            Ok(AgentEvent::Started(index)) => {
                started += 1;
                println!(
                    "[STARTED {:02}/{:02}] agent-{:02}",
                    started,
                    cfg.count,
                    index
                );
            }
            Ok(AgentEvent::Finished {
                index,
                report_file,
                status,
                success,
            }) => {
                let state = if success { "OK" } else { "FAIL" };
                println!(
                    "[{state}] agent-{:02} complete (exit={status}): {:?}",
                    index,
                    report_file
                );
                if !success {
                    had_error = true;
                }
                results.push(AgentResult {
                    index,
                    report_file,
                    status,
                });
                received_completions += 1;
            }
            Ok(AgentEvent::Failed {
                index,
                report_file,
                error,
            }) => {
                eprintln!(
                    "[FAIL] agent-{:02} failed: {:?}: {}",
                    index, report_file, error
                );
                had_error = true;
                received_completions += 1;
                results.push(AgentResult {
                    index,
                    report_file,
                    status: -1,
                });
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                println!(
                    "timeout reached ({}s), starting merge with {} completed workers",
                    cfg.max_runtime_seconds, received_completions
                );
                break;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                if received_completions < cfg.count {
                    println!(
                        "merge inputs closed early; continuing with {} completed workers",
                        received_completions
                    );
                }
                break;
            }
        }
    }

    drop(handles);

    results.sort_by_key(|r| r.index);

    let mut report_sections = Vec::with_capacity(results.len());
    for result in &results {
        let content = fs::read_to_string(&result.report_file).unwrap_or_else(|err| {
            format!(
                "Unable to read report {:?}: {}",
                result.report_file,
                err
            )
        });
        report_sections.push(format!(
            "## Agent {} (status: {})\n\n{}\n",
            result.index,
            result.status,
            content
        ));
    }

    let mut merge_prompt = cfg.merge_prompt_template;
    merge_prompt = merge_prompt.replace("{target_file}", &target_file);
    merge_prompt = merge_prompt.replace("{filename}", &cfg.filename);
    merge_prompt = merge_prompt.replace("{reports}", &report_sections.join("\n"));

    if received_completions == cfg.count {
        println!("all workers finished; running merge agent");
    } else {
        println!("running merge agent with partial results");
    }
    if let Some(parent) = target_file_path.parent() {
        if let Err(err) = fs::create_dir_all(parent) {
            eprintln!(
                "failed to create target file directories {:?}: {}",
                parent,
                err
            );
            std::process::exit(1);
        }
    }

    let merge_out = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&target_file_path)
        .unwrap_or_else(|err| {
            eprintln!(
                "failed to create target file {:?}: {}",
                target_file_path,
                err
            );
            std::process::exit(1);
        });

    let mut merge_cmd = Command::new(&cfg.codex_binary);
    merge_cmd.current_dir(&cfg.project_path);
    merge_cmd.arg("exec");
    merge_cmd.args(&cfg.codex_args);
    merge_cmd.args([cfg.agent_flag.as_str(), cfg.merge_agent.as_str()]);
    if cfg.prompt_flag.is_empty() {
        merge_cmd.arg(merge_prompt.as_str());
    } else {
        merge_cmd.args([cfg.prompt_flag.as_str(), merge_prompt.as_str()]);
    }
    let merge_stderr = merge_out
        .try_clone()
        .map_err(|err| {
            eprintln!(
                "failed to clone target file handle {:?}: {}",
                target_file_path,
                err
            );
            std::process::exit(1);
        })
        .unwrap();
    merge_cmd.stdout(Stdio::from(merge_out));
    merge_cmd.stderr(Stdio::from(merge_stderr));

    let merge_timeout = Duration::from_secs(cfg.max_runtime_seconds);
    let merge_status = run_with_timeout(&mut merge_cmd, merge_timeout).map_err(|e| {
        eprintln!(
            "failed to execute merge command with binary {:?}: {}",
            cfg.codex_binary,
            e
        );
        std::process::exit(1);
    });
    match merge_status {
        Ok(status) if status.success() => {
            println!("merge completed into {:?}", target_file_path);
        }
        Ok(status) => {
            eprintln!("merge agent failed: {:?}", status);
            std::process::exit(1);
        }
        Err(_) => {}
    }

    if had_error {
        std::process::exit(1);
    }
}
