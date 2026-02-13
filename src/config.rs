use std::env;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Config {
    pub project_path: PathBuf,
    pub count: usize,
    pub filename: String,
    pub target_file: String,
    pub ensure_target_file: bool,
    pub report_file_template: String,
    pub prompt_template: String,
    pub max_runtime_seconds: u64,
    pub codex_binary: String,
    pub agent: String,
    pub merge_agent: String,
    pub agent_flag: String,
    pub prompt_flag: String,
    pub output_dir: PathBuf,
    pub codex_args: Vec<String>,
    pub dedupe_prompt_template: String,
    pub max_attempts: usize,
    pub attempt_timeout_seconds: u64,
    pub issue_abort_limit: usize,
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

pub fn parse_args() -> Result<Config, String> {
    let cwd = env::current_dir().map_err(|e| format!("failed to resolve cwd: {}", e))?;
    let mut cfg = Config {
        project_path: cwd,
        count: 3,
        filename: "REM_6.md".to_string(),
        target_file: "spec/{filename}".to_string(),
        ensure_target_file: true,
        report_file_template: "agent-{index}.md".to_string(),
        prompt_template: "Perform QA Pass and return the report on stdout as plain text only.\n\nCurrent aggregate plan to avoid duplicates:\n{global_plan_file}\n\nWrite a full QA report with context. Use exactly this structure:\n\nQA_STATUS: PASS|FAIL\n\n### Findings\n- [ISSUE-<n>] [SEVERITY] Issue summary\n  description_blob: |\n    Multi-line context, file/symbol references, why this is an issue, and suggested remediation\n\n### Notes\n- Why this issue was or was not found\n- Remediation impact and any assumptions\n\nAllowed severities: LOW, MEDIUM, HIGH, CRITICAL.\nUse these context variables only: {agent_report_file}, {agent_report_path}, {filename}, {global_plan}, {global_plan_file}.\nDo not include shell output, tool logs, or wrapper phrases.\nDo not return one-line or bare status-only responses.\nIf no issues, include:\n\nQA_STATUS: PASS\n\n### Findings\nNo new issues found.\n".to_string(),
        max_runtime_seconds: 120,
        codex_binary: "/opt/homebrew/bin/codex".to_string(),
        agent: "gpt-5.3-codex-spark".to_string(),
        merge_agent: "gpt-5.3-codex-spark high".to_string(),
        agent_flag: "--model".to_string(),
        prompt_flag: String::new(),
        output_dir: PathBuf::from("agent-swarm-outputs"),
        codex_args: vec![
            "-c".to_string(),
            "model_reasoning_effort='medium'".to_string(),
            "--dangerously-bypass-approvals-and-sandbox".to_string(),
        ],
        dedupe_prompt_template: "You are a QA consolidation agent.\n\nCurrent remediation plan:\n{current_plan}\n\nRound {round}\n\nAgent reports:\n{agent_reports}\n\nYour job:\n1) Merge only concrete findings from the agent reports into the global remediation plan.\n2) Remove duplicates against the current plan and among reports in this round.\n3) Rank severity only as CRITICAL, HIGH, MEDIUM, LOW.\n4) Return the NEW report content only, in the exact format below.\n5) Ignore shell transcripts, tool logs, and non-QA output.\n\nIf no new issues, output exactly:\nNo new issues this round.\n\nOutput format:\n## Round {round}\n### Agent Report: <path>\n<entire QA report blob with no shell/tool noise>\n\n### Agent Report: <path>\n<entire QA report blob with no shell/tool noise>\n\nOnly include reports that contribute new or updated issues.\n".to_string(),
        max_attempts: 10,
        attempt_timeout_seconds: 0,
        issue_abort_limit: 50,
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
            "--attempt-timeout-seconds" => {
                i += 1;
                if i >= args.len() {
                    return Err("--attempt-timeout-seconds requires a number".to_string());
                }
                cfg.attempt_timeout_seconds = parse_u64("--attempt-timeout-seconds", &args[i])?;
            }
            "--max-retry-attempts" => {
                i += 1;
                if i >= args.len() {
                    return Err("--max-retry-attempts requires a number".to_string());
                }
                cfg.max_attempts = parse_usize("--max-retry-attempts", &args[i])?;
            }
            "--issue-abort-limit" => {
                i += 1;
                if i >= args.len() {
                    return Err("--issue-abort-limit requires a number".to_string());
                }
                cfg.issue_abort_limit = parse_usize("--issue-abort-limit", &args[i])?;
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
            "--prompt-file" => {
                i += 1;
                if i >= args.len() {
                    return Err("--prompt-file requires a path".to_string());
                }
                cfg.prompt_template = fs::read_to_string(&args[i])
                    .map_err(|e| format!("failed to read prompt file {}: {}", args[i], e))?;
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
            "--dedupe-prompt" => {
                i += 1;
                if i >= args.len() {
                    return Err("--dedupe-prompt requires a value".to_string());
                }
                cfg.dedupe_prompt_template = args[i].clone();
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

pub fn usage() {
    let msg = r#"Usage: codex-swarm-runner [options]

Options:
  --project <path>                  Project directory for each agent run (default: current dir)
  --count <n>                       Number of agents to launch (default: 3)
  --filename <name>                 Filename token in prompt (default: REM_6.md)
  --target-file <path>              Target file to ensure exists (default: spec/{filename})
  --no-ensure-target-file           Skip creating the target file
  --timeout-seconds <seconds>       Max total runtime before forced finalization (default: 120)
  --attempt-timeout-seconds <seconds> Per-attempt runtime limit (default: same as --timeout-seconds)
  --max-retry-attempts <n>          Maximum attempts per agent (default: 10)
  --issue-abort-limit <n>           Stop once deduped issue count reaches this threshold (0=disabled, default: 50)
  --report-template <template>       Worker report file template (default: agent-{index}.md)
  --prompt <template>               Prompt template (default: QA_STATUS + severity ranked findings)
  --prompt-file <path>              Read prompt template from file
  --dedupe-prompt <template>        Prompt for dedupe step before appending
  --merge-agent <name>              Model for merge/de-dupe pass (default: gpt-5.3-codex-spark high)
  --codex-binary <path>             Path/name of codex CLI binary (default: /opt/homebrew/bin/codex)
  --agent <name>                    Worker agent/model (default: gpt-5.3-codex-spark)
  --agent-flag <flag>               Flag used for agent argument (default: --model)
  --prompt-flag <flag>              Flag used for prompt argument (default: positional)
  --output-dir <path>               Directory for per-agent logs (default: agent-swarm-outputs)
  --codex-arg <arg>                Extra arg passed to codex command (repeatable)
  --help                            Show this message

Default prompt template:
  QA_STATUS: PASS/FAIL
  - [SEVERITY] finding
  Allowed severities: LOW/MEDIUM/HIGH/CRITICAL
"#;
    println!("{}", msg);
}
