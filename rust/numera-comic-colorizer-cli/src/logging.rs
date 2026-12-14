use colorizer_ir::{ColorizerError, ColorizerResult, LogLevel, RunLog, WorkRoot};
use std::io::{self, Write};
use time::{OffsetDateTime, format_description::FormatItem, macros::format_description};

const UTC_FORMAT: &[FormatItem<'_>] =
    format_description!("[year]-[month]-[day] [hour]:[minute]:[second] UTC");

fn console_line(level: LogLevel, event: &str) -> ColorizerResult<String> {
    let utc = OffsetDateTime::now_utc()
        .format(UTC_FORMAT)
        .map_err(|error| ColorizerError::Validation(error.to_string()))?;
    let tag = match level {
        LogLevel::Debug => "DEBUG",
        LogLevel::Info => "INFO",
        LogLevel::Warning => "WARNING",
        LogLevel::Error => "ERROR",
    };
    Ok(format!("[{utc}] [{tag}] [cli] {event}"))
}

fn console(level: LogLevel, event: &str) {
    let line = console_line(level, event).unwrap_or_else(|_| format!("[cli] {event}"));
    let _ = writeln!(io::stderr().lock(), "{line}");
}

// A command may already have committed a reservation when the final log write fails.
pub(crate) fn record(root: Option<&WorkRoot>, level: LogLevel, event: &str) {
    console(level, event);
    if let Some(root) = root
        && let Err(error) =
            RunLog::new(root, 1024 * 1024, 3).and_then(|log| log.write(level, "cli", event, &[]))
    {
        console(
            LogLevel::Warning,
            &format!("Could not write the command log ({})", error.code()),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_logs_include_a_utc_timestamp() {
        let line = console_line(LogLevel::Info, "Command finished").unwrap();
        let timestamp = line.strip_prefix('[').unwrap().split_once(']').unwrap().0;
        time::PrimitiveDateTime::parse(timestamp, UTC_FORMAT).unwrap();
        assert!(line.ends_with("] [INFO] [cli] Command finished"));
    }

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
