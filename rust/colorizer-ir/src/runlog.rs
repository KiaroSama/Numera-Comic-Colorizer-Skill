use crate::{ColorizerError, ColorizerResult, WorkRoot};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{self, Write},
};
use time::{OffsetDateTime, macros::format_description};

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Debug,
    Info,
    Warning,
    Error,
}

impl LogLevel {
    fn label(self) -> &'static str {
        match self {
            Self::Debug => "DEBUG",
            Self::Info => "INFO",
            Self::Warning => "WARNING",
            Self::Error => "ERROR",
        }
    }
}

pub struct RunLog {
    root: WorkRoot,
    max_bytes: u64,
    retained: u8,
}

fn risky(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let secrets = [
        "password",
        "passwd",
        "secret",
        "token",
        "authorization",
        "bearer ",
        "cookie",
        "api_key",
        "apikey",
        "api-key",
        "credential",
        "base64",
        "data:image",
        "session",
        "private_key",
        "private key",
        "access_key",
    ];
    secrets.iter().any(|word| lower.contains(word))
        || lower.contains("://")
        || text.chars().any(char::is_control)
        || text
            .split(|c: char| c.is_whitespace() || matches!(c, '\"' | '\'' | ':' | ',' | ';'))
            .any(|word| {
                word.len() >= 24
                    && word
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"+/=_-".contains(&b))
            })
}

fn redact(text: &str) -> &str {
    if risky(text) { "[REDACTED]" } else { text }
}

impl RunLog {
    pub fn new(root: &WorkRoot, max_bytes: u64, retained: u8) -> ColorizerResult<Self> {
        if max_bytes < 128 || !(1..=32).contains(&retained) {
            return Err(ColorizerError::Validation(
                "invalid log rotation limits".into(),
            ));
        }
        Ok(Self {
            root: root.clone(),
            max_bytes,
            retained,
        })
    }

    pub fn write(
        &self,
        level: LogLevel,
        component: &str,
        message: &str,
        fields: &[(&str, &str)],
    ) -> ColorizerResult<()> {
        // Git checkouts and archive copies can omit an empty log directory.
        fs::create_dir_all(self.root.named("logs")?)?;
        let _lock = self.root.lock_named("logs/.run.lock")?;
        let utc = OffsetDateTime::now_utc()
            .format(format_description!(
                "[year]-[month]-[day] [hour]:[minute]:[second] UTC"
            ))
            .map_err(|e| ColorizerError::Validation(e.to_string()))?;
        let level = level.label();
        let component = redact(component);
        let message = redact(message);
        let fields: BTreeMap<_, _> = fields
            .iter()
            .map(|(key, value)| {
                (
                    redact(key),
                    if risky(key) {
                        "[REDACTED]"
                    } else {
                        redact(value)
                    },
                )
            })
            .collect();
        let mut human = format!("[{utc}] [{level}] [{component}] {message}");
        for (key, value) in &fields {
            human.push_str(&format!(" {key}={value}"));
        }
        self.append("logs/run.jsonl", &serde_json::to_string(&serde_json::json!({"utc":utc,"level":level,"component":component,"message":message,"fields":fields}))?)?;
        self.append("logs/run.log", &human)
    }

    fn append(&self, name: &str, text: &str) -> ColorizerResult<()> {
        let path = self.root.named(name)?;
        let line_bytes = u64::try_from(text.len().saturating_add(1))
            .map_err(|_| ColorizerError::Validation("log line length overflow".into()))?;
        if line_bytes > self.max_bytes {
            return Err(ColorizerError::Validation(
                "log record exceeds the rotation limit".into(),
            ));
        }
        match fs::metadata(&path) {
            Ok(meta) if meta.len().saturating_add(line_bytes) > self.max_bytes => {
                let last = self.root.named(&format!("{name}.{}", self.retained))?;
                match fs::remove_file(last) {
                    Ok(()) => (),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    Err(e) => return Err(e.into()),
                }
                for index in (1..self.retained).rev() {
                    let from = self.root.named(&format!("{name}.{index}"))?;
                    let to = self.root.named(&format!("{name}.{}", index + 1))?;
                    match fs::rename(from, to) {
                        Ok(()) => (),
                        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                        Err(e) => return Err(e.into()),
                    }
                }
                fs::rename(&path, self.root.named(&format!("{name}.1"))?)?;
            }
            Ok(_) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
        let mut file = OpenOptions::new().create(true).append(true).open(path)?;
        writeln!(file, "{text}")?;
        file.flush()?;
        Ok(())
    }
}
