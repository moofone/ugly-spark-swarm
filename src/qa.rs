use std::fs;

use serde_json::{self, Value};

#[derive(Debug)]
pub struct QaReport {
    pub pass: bool,
    pub issues: Vec<String>,
    pub notes: Option<String>,
}

pub fn extract_first_json(text: &str) -> Option<String> {
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    let mut start = None;

    for (i, c) in text.char_indices() {
        if c == '{' && !in_string {
            if depth == 0 {
                start = Some(i);
            }
            depth += 1;
            continue;
        }

        if c == '}' && !in_string {
            if depth > 0 {
                depth -= 1;
            }
            if depth == 0 {
                if let Some(s) = start {
                    return Some(text[s..=i].to_string());
                }
            }
            continue;
        }

        if c == '"' && !escaped {
            in_string = !in_string;
            continue;
        }

        if c == '\\' && in_string {
            escaped = !escaped;
        } else {
            escaped = false;
        }
    }

    None
}

pub fn parse_qa_report(path: &std::path::PathBuf) -> Result<QaReport, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("read report: {}", e))?;
    let json_text = extract_first_json(&text).ok_or_else(|| "no json object found".to_string())?;
    let value: Value = serde_json::from_str(&json_text)
        .map_err(|e| format!("invalid JSON report: {}", e))?;
    let pass = value
        .get("pass")
        .and_then(Value::as_bool)
        .ok_or_else(|| "missing or invalid required field: pass".to_string())?;
    let issues = value
        .get("issues")
        .ok_or_else(|| "missing required field: issues".to_string())?
        .as_array()
        .ok_or_else(|| "invalid issues field: expected array".to_string())?
        .iter()
        .filter_map(|entry| {
            if let Some(s) = entry.as_str() {
                Some(s.to_string())
            } else {
                Some(entry.to_string())
            }
        })
        .collect::<Vec<String>>();
    let notes = value.get("notes").and_then(Value::as_str).map(str::to_string);

    Ok(QaReport {
        pass,
        issues,
        notes,
    })
}
