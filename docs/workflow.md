# codex-swarm-runner workflow

This tool runs a multi-agent QA loop that repeatedly asks workers to analyze a project and then merges their findings into a shared remediation plan.

## What it runs

- `count` worker agents run in parallel.
- Each worker receives a per-attempt prompt and writes to its own file:
  - `agent-swarm-outputs/agent-01.attempt-01.md`
  - `agent-swarm-outputs/agent-01.attempt-02.md`
  - …
- A merge pass runs after each round using one dedicated merge agent (High Spark model by default).
- Workers avoid re-reporting existing issues by reading the current aggregate plan at the start of each attempt.
- Worker prompt uses local skill at `docs/skills/swarm-qa.md` (loaded via `--prompt-file`).

## Core control loop

```mermaid
flowchart TD
  A[Start runner] --> B[Load config and resolve paths]
  B --> C[Resolve aggregate target file path]
  C --> D[Build list of active agents]
  D --> E[Round start: spawn all non-done agents]
  E --> F[Each agent:
    read aggregate plan
    create attempt prompt with {global_plan_file}
    run codex
    write own attempt report]
  F --> G[Collect agent events (STARTED/FAIL/PASS)]
  G --> H[Merge step after round]
  H --> I[Single merge agent consolidates all attempt files]
  I --> J[Deduplicate + append to aggregate plan]
  J --> K[Update total issue count]
  K --> L{Stop condition met?}
  L -->|Yes| M[Finalize and exit]
  L -->|No| N{Any agents still alive?}
  N -->|No| M
  N -->|Yes| D
```

## Attempt lifecycle (per worker)

```mermaid
flowchart LR
  A1[Spawn worker i, attempt N] --> B1[Read current aggregate markdown]
  B1 --> C1[Build prompt with {global_plan_file}]
  C1 --> D1[Run codex into attempt file]
  D1 --> E1[Read attempt file]
  E1 --> F1{QA_STATUS line?}
  F1 -->|PASS| G1[Mark agent passed]
  F1 -->|FAIL| H1[Emit failure reason]
  F1 -->|Missing status| H2[Mark fail]
  H1 --> I1[Retry unless max attempts reached]
  H2 --> I1
  G1 --> J1[Agent done]
  I1 -->|attempt < 10| A1
  I1 -->|attempt == 10| J1[Agent exhausted]
```

## Merge lifecycle

```mermaid
flowchart LR
  A2[Round has completed or timed out] --> B2[Collect attempt files for active agents]
  B2 --> C2[Run merge agent on aggregate + all round reports]
  C2 --> D2[Merge agent outputs deduped markdown block]
  D2 --> E2[Append to aggregate file]
  E2 --> F2[Count new issues appended]
  F2 --> G2{>= issue abort limit?}
  G2 -->|Yes| H2[Stop orchestration: issue abort]
  G2 -->|No| I2[Start next round]
```

## Stop conditions

- **All agents pass**: any agent that reports `PASS` is considered done.
- **Per-agent hard stop**: each agent is allowed up to `max_retry_attempts` (default 10); it stops retrying after that.
- **Global issue abort**: stop if deduped aggregate issue count reaches `issue_abort_limit` (default `50`, configurable `0` = disabled).
- **Timeout**: stop all rounds if total runtime exceeds `--timeout-seconds`.
- **Pass/fail status handling**:
  - A worker attempt is counted as success only when its report is parsed as `QA_STATUS: PASS`.
  - Failures are retried (unless attempt limit reached) and still fed into the merge on that round.

## Current dedupe contract (non-JSON mode)

- Workers are **not required** to emit JSON.
- They should include:
  - `QA_STATUS: PASS` or `QA_STATUS: FAIL`
  - Severity-tagged findings (e.g. `- [HIGH] ...`)
- Merge agent should output only Markdown issue lines and avoids duplicating existing entries against the aggregate plan.

## CLI options used by this workflow

- `--project`
- `--count`
- `--filename`
- `--target-file`
- `--timeout-seconds`
- `--attempt-timeout-seconds`
- `--max-retry-attempts`
- `--issue-abort-limit` (default `50`)
- `--agent`
- `--merge-agent` (default high-capability model)
- `--codex-binary`
- `--prompt`
- `--report-template`
- `--codex-arg`

## Default intent for prompts

- **Worker prompt placeholders**
  - `{unique_actor_filename}`: current attempt file name (without path)
  - `{global_plan_file}` or `{global_plan}`: current aggregate content loaded at attempt start
  - `{filename}`: configured filename token (e.g. `REM_6.md`)
  - `{agent_report_file}`: absolute/relative report file path for the attempt

- **Merge prompt placeholders**
  - `{current_plan}`
  - `{agent_reports}`
  - `{round}`

## Why this design

- Workers remain independent and low-collision (per-agent files + per-attempt cleanup).
- Merge happens centrally in one pass, so duplicate control is serialized.
- Workers can adapt quickly by scanning existing aggregate state each attempt, reducing repeated findings.
