use crate::{ColorizerError, ColorizerResult};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
};

macro_rules! validated_string {
    ($name:ident) => {
        #[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);
        impl $name {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
        impl TryFrom<String> for $name {
            type Error = ColorizerError;
            fn try_from(value: String) -> ColorizerResult<Self> {
                Self::new(value)
            }
        }
        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.0
            }
        }
        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

/// Check the source type before opening and the actual handle before reading.
/// Callers must still cap the stream in case a regular file grows after this check.
pub fn open_regular_input(path: &Path, limit: u64) -> ColorizerResult<File> {
    let invalid = || ColorizerError::InvalidPath("expected a regular input file".into());
    if !path.metadata()?.is_file() {
        return Err(invalid());
    }
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(invalid());
    }
    if metadata.len() > limit {
        return Err(ColorizerError::BudgetExhausted("input byte limit".into()));
    }
    Ok(file)
}

validated_string!(Sha256Digest);
impl Sha256Digest {
    pub fn new(value: impl Into<String>) -> ColorizerResult<Self> {
        let value = value.into();
        if value.len() != 64
            || !value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || value.bytes().all(|b| b == b'0')
        {
            return Err(ColorizerError::Validation(
                "expected a non-placeholder lowercase SHA-256 digest".into(),
            ));
        }
        Ok(Self(value))
    }
    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self(encode_hex(&Sha256::digest(bytes)))
    }
    pub fn from_file(path: impl AsRef<Path>) -> ColorizerResult<Self> {
        Self::from_reader(File::open(path)?)
    }
    /// Check the open handle and cap the stream in case the file grows during hashing.
    pub fn from_bounded_file(path: impl AsRef<Path>, limit: u64) -> ColorizerResult<Self> {
        let file = open_regular_input(path.as_ref(), limit)?;
        let mut bytes = file.take(limit.saturating_add(1));
        let digest = Self::from_reader(&mut bytes)?;
        if bytes.limit() == 0 {
            return Err(ColorizerError::BudgetExhausted("file digest size".into()));
        }
        Ok(digest)
    }
    pub fn from_reader(mut input: impl io::Read) -> ColorizerResult<Self> {
        struct Sink(Sha256);
        impl Write for Sink {
            fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
                self.0.update(buf);
                Ok(buf.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut hash = Sink(Sha256::new());
        io::copy(&mut input, &mut hash)?;
        Ok(Self(encode_hex(&hash.0.finalize())))
    }
}

validated_string!(RelativeWorkPath);
impl RelativeWorkPath {
    pub fn new(value: impl Into<String>) -> ColorizerResult<Self> {
        let value = value.into();
        if value.split('/').any(|part| {
            let stem = part
                .split('.')
                .next()
                .unwrap_or_default()
                .trim_end()
                .to_ascii_uppercase();
            part.is_empty()
                || part.ends_with(['.', ' '])
                || part
                    .chars()
                    .any(|c| c.is_control() || "\\:<>\"|?*".contains(c))
                || matches!(
                    stem.as_str(),
                    "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
                )
                || ["COM", "LPT"].iter().any(|prefix| {
                    stem.strip_prefix(prefix).is_some_and(|s| {
                        matches!(
                            s,
                            "0" | "1"
                                | "2"
                                | "3"
                                | "4"
                                | "5"
                                | "6"
                                | "7"
                                | "8"
                                | "9"
                                | "¹"
                                | "²"
                                | "³"
                        )
                    })
                })
        }) {
            return Err(ColorizerError::InvalidPath(
                "expected portable UTF-8 components separated by '/'".into(),
            ));
        }
        Ok(Self(value))
    }
}

pub(crate) fn validate_id(value: &str) -> ColorizerResult<()> {
    if value.is_empty()
        || value.len() > 128
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        || matches!(value, "." | "..")
    {
        return Err(ColorizerError::Validation(
            "invalid record identifier".into(),
        ));
    }
    Ok(())
}

macro_rules! identifier {
    ($name:ident) => {
        validated_string!($name);
        impl $name {
            pub fn new(value: impl Into<String>) -> ColorizerResult<Self> {
                let value = value.into();
                validate_id(&value)?;
                Ok(Self(value))
            }
        }
    };
}
identifier!(PageId);
identifier!(RegionId);

/// Hash each nonzero label's exact source-space membership as ordered (start, length) pixel runs.
pub fn region_membership_hashes(labels: &[u16]) -> std::collections::BTreeMap<u16, Sha256Digest> {
    let mut states = std::collections::BTreeMap::<u16, Sha256>::new();
    let mut start = 0u64;
    for run in labels.chunk_by(|a, b| a == b) {
        let length = run.len() as u64;
        if run[0] != 0 {
            let hash = states.entry(run[0]).or_default();
            hash.update(start.to_le_bytes());
            hash.update(length.to_le_bytes());
        }
        start += length;
    }
    states
        .into_iter()
        .map(|(label, hash)| (label, Sha256Digest(encode_hex(&hash.finalize()))))
        .collect()
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut hex = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        hex.push(char::from(HEX[usize::from(byte >> 4)]));
        hex.push(char::from(HEX[usize::from(byte & 15)]));
    }
    hex
}
