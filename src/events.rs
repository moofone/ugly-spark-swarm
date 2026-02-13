use std::path::PathBuf;

#[derive(Debug)]
pub enum AgentEvent {
    Started {
        index: usize,
        attempt: usize,
        report_file: PathBuf,
    },
    AttemptResult {
        index: usize,
        attempt: usize,
        report_file: PathBuf,
        status: i32,
        reason: String,
        passed: bool,
    },
    Exhausted,
}
