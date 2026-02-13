use std::fs;
use std::path::PathBuf;

pub fn ensure_output_dir(path: &PathBuf) -> std::io::Result<()> {
    fs::create_dir_all(path)
}

pub fn cleanup_agent_output_path(path: &PathBuf) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        Ok(())
    } else {
        Ok(())
    }
}

pub fn attempt_output_path(
    output_dir: &PathBuf,
    template: &str,
    index: usize,
    attempt: usize,
) -> PathBuf {
    let base = template.replace("{index}", &format!("{:02}", index));
    let attempt_suffix = format!("attempt-{:02}", attempt);
    let mut report = output_dir.join(base);
    let stem = report
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("agent-report")
        .to_string();
    let filename = match report.extension().and_then(|e| e.to_str()) {
        Some(ext) => format!("{}.{}.{}", stem, attempt_suffix, ext),
        None => format!("{}.{}", stem, attempt_suffix),
    };
    report.set_file_name(filename);
    report
}
