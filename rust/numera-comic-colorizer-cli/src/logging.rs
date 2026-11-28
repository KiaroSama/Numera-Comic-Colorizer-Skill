use colorizer_ir::{ColorizerResult, LogLevel, RunLog, WorkRoot};

pub(crate) fn record(root: Option<&WorkRoot>, level: LogLevel, event: &str) -> ColorizerResult<()> {
    let tag = match level {
        LogLevel::Debug => "DEBUG",
        LogLevel::Info => "INFO",
        LogLevel::Warning => "WARNING",
        LogLevel::Error => "ERROR",
    };
    eprintln!("[{tag}] [cli] {event}");
    if let Some(root) = root {
        RunLog::new(root, 1024 * 1024, 3)?.write(level, "cli", event, &[])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn log_formats_and_redacts_all_levels() {
        let temp = tempfile::tempdir().unwrap();
        let root = WorkRoot::create(temp.path()).unwrap();
        let log = RunLog::new(&root, 4096, 2).unwrap();
        for level in [
            LogLevel::Debug,
            LogLevel::Info,
            LogLevel::Warning,
            LogLevel::Error,
        ] {
            log.write(
                level,
                "cli",
                "Authorization: Bearer toy-secret https://user:pw@example.com/x",
                &[],
            )
            .unwrap();
        }
        let human = std::fs::read_to_string(root.path().join("logs/run.log")).unwrap();
        let json = std::fs::read_to_string(root.path().join("logs/run.jsonl")).unwrap();
        for level in ["DEBUG", "INFO", "WARNING", "ERROR"] {
            assert!(human.contains(&format!("UTC] [{level}] [cli]")));
            assert!(json.contains(&format!("\"level\":\"{level}\"")));
        }
        for s in [human, json] {
            assert!(!s.contains("toy-secret"));
            assert!(!s.contains("user:pw"));
        }
    }
}
