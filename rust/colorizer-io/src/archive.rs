use crate::{
    images::{EntryKind, MAX_INPUT, MAX_PAGE_BYTES, entry_kind, read_file, read_limited},
    invalid, metadata, natural_cmp,
};
use colorizer_ir::{ColorizerError, ColorizerResult};
use rars::{ArchiveReadOptions, ArchiveReader};
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use zip::{CompressionMethod, ZipArchive};

pub(crate) const MAX_PAGES: usize = 4096;
const MAX_MEMBERS: usize = MAX_PAGES * 2;
const MAX_TOTAL: u64 = 2 << 30;

fn name(raw: &str, directory: bool, seen: &mut HashSet<String>) -> ColorizerResult<String> {
    let value = raw.replace('\\', "/");
    let name = if directory {
        value.strip_suffix('/').unwrap_or(&value)
    } else {
        &value
    };
    if name.len() > 4096
        || name.split('/').any(|p| {
            p.is_empty()
                || p == "."
                || p == ".."
                || p.ends_with(['.', ' '])
                || p.chars().any(|c| c.is_control() || c == ':')
        })
    {
        return Err(invalid(format!("unsafe archive member path: {name:?}")));
    }
    if !seen.insert(name.to_lowercase()) {
        return Err(invalid(format!("duplicate archive member: {name:?}")));
    }
    Ok(name.into())
}

fn budget(size: u64, packed: u64, total: &mut u64, member_limit: u64) -> ColorizerResult<()> {
    *total = total.saturating_add(size);
    if size > member_limit
        || *total > MAX_TOTAL
        || size > packed.saturating_mul(2000).saturating_add(1 << 20)
    {
        return Err(ColorizerError::BudgetExhausted(
            "archive expansion limit".into(),
        ));
    }
    Ok(())
}

pub(crate) struct ZipPages {
    archive: ZipArchive<File>,
    pub(crate) entries: Vec<(String, usize)>,
    pub(crate) comic_info: Option<(String, usize)>,
    pub(crate) member_count: usize,
}

impl ZipPages {
    pub(crate) fn open(
        path: &Path,
        allow_partial: bool,
        omitted: &mut Vec<String>,
    ) -> ColorizerResult<Self> {
        Self::open_with_limits(path, allow_partial, omitted, false)
    }

    pub(crate) fn delivery(path: &Path) -> ColorizerResult<Self> {
        Self::open_with_limits(path, false, &mut Vec::new(), true)
    }

    fn open_with_limits(
        path: &Path,
        allow_partial: bool,
        omitted: &mut Vec<String>,
        delivery: bool,
    ) -> ColorizerResult<Self> {
        let file = File::open(path)?;
        if file.metadata()?.len() > MAX_INPUT {
            return Err(ColorizerError::BudgetExhausted("ZIP input limit".into()));
        }
        let bad = |e| invalid(format!("ZIP archive: {e}"));
        let mut archive = ZipArchive::new(file).map_err(bad)?;
        // ZipArchive indexes by raw name. Its length and indexed entries
        // already collapse exact duplicates before our normalized-name check.
        if archive.has_duplicate_names() {
            return Err(invalid(
                "duplicate archive member name in CBZ. Give each page a unique name and keep only one ComicInfo.xml before retrying.",
            ));
        }
        if archive.len() > MAX_MEMBERS {
            return Err(ColorizerError::BudgetExhausted("ZIP member limit".into()));
        }
        let mut entries = Vec::new();
        let mut comic_info = None;
        let (mut seen, mut total) = (HashSet::new(), 0);
        for i in 0..archive.len() {
            let entry = archive.by_index(i).map_err(bad)?;
            if entry.is_symlink()
                || !matches!(
                    entry.compression(),
                    CompressionMethod::Stored | CompressionMethod::Deflated
                )
            {
                return Err(ColorizerError::UnsupportedInput(
                    "ZIP member type or compression".into(),
                ));
            }
            let raw = std::str::from_utf8(entry.name_raw())
                .map_err(|_| invalid("ZIP member name is not UTF-8"))?;
            let n = name(raw, entry.is_dir(), &mut seen)?;
            // Only verified delivery PNGs may exceed the original-import limit.
            // The reader compares them directly to the approved bytes.
            let limit = if delivery && n.starts_with("page-") && n.ends_with(".png") {
                MAX_INPUT
            } else {
                MAX_PAGE_BYTES
            };
            budget(entry.size(), entry.compressed_size(), &mut total, limit)?;
            if !entry.is_dir() {
                match entry_kind(&n) {
                    EntryKind::Page => entries.push((n, i)),
                    EntryKind::Metadata if metadata::is_comic_info(&n) => {
                        metadata::check_size(entry.size())?;
                        if comic_info.replace((n, i)).is_some() {
                            return Err(invalid("multiple ComicInfo.xml entries"));
                        }
                    }
                    EntryKind::Metadata => (),
                    EntryKind::Unsupported => omitted.push(raw.into()),
                }
            }
        }
        check_omissions(omitted, allow_partial)?;
        check_count(entries.len())?;
        entries.sort_by(|a, b| natural_cmp(&a.0, &b.0));
        Ok(Self {
            member_count: archive.len(),
            archive,
            entries,
            comic_info,
        })
    }

    pub(crate) fn member(&mut self, index: usize) -> ColorizerResult<(u64, impl Read + '_)> {
        let entry = self
            .archive
            .by_index(index)
            .map_err(|e| invalid(format!("ZIP member: {e}")))?;
        Ok((entry.size(), entry))
    }

    pub(crate) fn read(&mut self, index: usize) -> ColorizerResult<Vec<u8>> {
        let (size, entry) = self.member(index)?;
        let data = read_limited(entry, size)?;
        if data.len() as u64 != size {
            return Err(invalid("ZIP member has an invalid size"));
        }
        Ok(data)
    }
}

pub(crate) fn check_count(count: usize) -> ColorizerResult<()> {
    if count == 0 || count > MAX_PAGES {
        return Err(invalid(format!(
            "expected 1 through {MAX_PAGES} pages, found {count}"
        )));
    }
    Ok(())
}

pub(crate) fn check_omissions(omitted: &mut [String], allow_partial: bool) -> ColorizerResult<()> {
    omitted.sort_unstable();
    if !allow_partial && !omitted.is_empty() {
        return Err(ColorizerError::UnsupportedInput(format!(
            "unsupported candidate page file(s): {}",
            omitted.join(", ")
        )));
    }
    Ok(())
}

pub(crate) struct RarPages {
    pub(crate) entries: Vec<(String, PathBuf)>,
    pub(crate) comic_info: Option<PathBuf>,
}

pub(crate) fn extract_rar(
    path: &Path,
    stage: &Path,
    allow_partial: bool,
    omitted: &mut Vec<String>,
) -> ColorizerResult<RarPages> {
    let options = ArchiveReadOptions::new()
        .with_max_header_count(MAX_MEMBERS as u64)
        .with_max_header_bytes(16 << 20)
        .with_max_reader_workspace_bytes(MAX_PAGE_BYTES)
        .with_max_member_output_bytes(MAX_PAGE_BYTES)
        .with_max_total_output_bytes(MAX_TOTAL)
        .with_rar50_dictionary_size_limit(MAX_PAGE_BYTES)
        .with_threads(1);
    let bad = |e| {
        invalid(format!(
            "RAR archive is malformed, encrypted, or unsupported: {e}"
        ))
    };
    let archive = ArchiveReader::read_owned_with_options(read_file(path, MAX_INPUT)?, options)
        .map_err(bad)?;
    if archive.truncation().is_some() || !archive.header_damage().is_empty() {
        return Err(invalid("RAR archive has incomplete or malformed headers"));
    }
    if archive.is_volume() || !archive.skipped_blocks().is_empty() {
        return Err(ColorizerError::UnsupportedInput(
            "RAR multi-volume or unsupported blocks".into(),
        ));
    }
    let (mut entries, mut seen, mut total) = (Vec::new(), HashSet::new(), 0);
    let mut targets = HashMap::new();
    let mut comic_info = None;
    for member in archive.members() {
        let m = member.meta;
        if m.is_encrypted || m.is_split_before || m.is_split_after || m.is_redirection {
            return Err(ColorizerError::UnsupportedInput(
                "RAR encrypted, split, or redirected member".into(),
            ));
        }
        let raw =
            std::str::from_utf8(&m.name).map_err(|_| invalid("RAR member name is not UTF-8"))?;
        let n = name(raw, m.is_directory, &mut seen)?;
        budget(m.unpacked_size, m.packed_size, &mut total, MAX_PAGE_BYTES)?;
        if !m.is_directory {
            match entry_kind(&n) {
                EntryKind::Page => {
                    let dest = stage.join(entries.len().to_string());
                    targets.insert(m.name.to_vec(), dest.clone());
                    entries.push((n, dest));
                }
                EntryKind::Metadata if metadata::is_comic_info(&n) => {
                    metadata::check_size(m.unpacked_size)?;
                    let dest = stage.join(metadata::NAME);
                    if comic_info.replace(dest.clone()).is_some() {
                        return Err(invalid("multiple ComicInfo.xml entries"));
                    }
                    targets.insert(m.name.to_vec(), dest);
                }
                EntryKind::Metadata => (),
                EntryKind::Unsupported => omitted.push(raw.into()),
            }
        }
    }
    check_omissions(omitted, allow_partial)?;
    check_count(entries.len())?;
    archive
        .extract_to_with_options(options, |m| {
            let output: Box<dyn Write> = match targets.get(m.name.as_slice()) {
                Some(dest) => Box::new(File::options().write(true).create_new(true).open(dest)?),
                None => Box::new(io::sink()),
            };
            Ok(output)
        })
        .map_err(bad)?;
    if entries.iter().any(|(_, path)| !path.is_file())
        || comic_info.as_ref().is_some_and(|path| !path.is_file())
    {
        return Err(invalid("RAR extraction omitted a page or ComicInfo.xml"));
    }
    entries.sort_by(|a, b| natural_cmp(&a.0, &b.0));
    Ok(RarPages {
        entries,
        comic_info,
    })
}
