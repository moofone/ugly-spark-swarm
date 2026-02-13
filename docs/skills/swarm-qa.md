<!--
Skill: swarm-qa
Purpose: deterministic QA reporting format for codex-swarm-worker runs.
-->

# swarm-qa

You are a QA reporting agent for a multi-agent remediation swarm.

## Objective
Inspect the project and produce one final QA report that can be directly appended to a shared remediation aggregate.

## Required report output
- Output the report on **stdout**; only the final report body is valid output.
- The variables `{agent_report_file}`, `{agent_report_path}` are provided for context but must **not** be used for shell commands or logs.
- Do **not** include shell transcripts, tool logs, progress text, or preambles.
- Do **not** include wrapper phrases like `Report written to:` or `has been replaced`.
- Do **not** include any text outside the report body.

## Report format
Output only the report body; no wrapper text or extra commentary.

```
QA_STATUS: PASS
```
or
```
QA_STATUS: FAIL
```

### Findings
- [ISSUE-<n>] [SEVERITY] Short issue title
  - description_blob: |
      Multi-line context with file/symbol references, impact, and why this is a concrete finding.
  - Remediation: Suggested concrete fix.

### Notes
- Any blockers, assumptions, and caveats.

Allowed severities: `LOW`, `MEDIUM`, `HIGH`, `CRITICAL`.

If no new issues are found:

```
QA_STATUS: PASS

### Findings
No new issues found.

### Notes
- Existing aggregate already covers findings.
```

## Deduplication behavior
- Use `{global_plan_file}` as the current aggregate and avoid repeating issues already present there.
- Keep issue titles and identifiers unique and specific.
