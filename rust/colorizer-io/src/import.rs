use crate::{
    archive::{ZipPages, check_count, check_omissions, extract_rar},
    images::{
        self, Decoded, EntryKind, MAX_INPUT, MAX_PAGE_BYTES, MAX_PIXELS, entry_kind, read_file,
    },
    invalid, is_spread, metadata, natural_cmp, pdf,
};
use colorizer_ir::{
    ColorizerError, ColorizerResult, Page, PageId, PdfTransform, Project, RelativeWorkPath,
    Sha256Digest, SourceKind, SourceSpec, WorkRoot, commit_project, load_project,
};
use std::{
    fs::{self, File, TryLockError},
    io::{self, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug)]
pub enum InputSpec {
    SingleImage(PathBuf),
    Folder(PathBuf),
    Cbz(PathBuf),
    Cbr(PathBuf),
    Pdf(PathBuf),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ReadingDirection {
    #[default]
    LeftToRight,
    RightToLeft,
}

#[derive(Clone, Copy, Debug)]
pub struct ImportOptions {
    pub max_pixels_per_page: u64,
    pub pdf_dpi: f32,
    /// Reading direction does not reverse stored page order or split spreads.
    pub reading_direction: ReadingDirection,
    /// Keep the requested direction even when ComicInfo.xml declares right-to-left.
    pub reading_direction_explicit: bool,
    /// Keep supported pages and record the exact names of omitted entries.
    pub allow_partial_import: bool,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            max_pixels_per_page: MAX_PIXELS,
            pdf_dpi: 144.0,
            reading_direction: ReadingDirection::default(),
            reading_direction_explicit: false,
            allow_partial_import: false,
        }
    }
}

fn file_name(path: &Path) -> ColorizerResult<&str> {
    path.file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| invalid("input name is not UTF-8"))
}

fn source_name(path: &Path) -> ColorizerResult<String> {
    if path.file_name().is_some() {
        return Ok(file_name(path)?.into());
    }
    // Directory aliases such as "." and ".." have no lexical file name.
    let resolved = path.canonicalize()?;
    resolved
        .file_name()
        .unwrap_or(resolved.as_os_str())
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| invalid("input name is not UTF-8"))
}

fn immutable(path: &Path, bytes: &[u8]) -> ColorizerResult<()> {
    let mut f = File::options().write(true).create_new(true).open(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}

struct ImportStage<'a> {
    path: &'a Path,
    options: &'a ImportOptions,
    pages: Vec<Page>,
}

impl ImportStage<'_> {
    fn image(&mut self, name: &str, bytes: &[u8]) -> ColorizerResult<()> {
        let decoded = images::decode(bytes, self.options.max_pixels_per_page)?;
        let digest = Sha256Digest::from_bytes(bytes);
        let relative = format!("originals/{:05}.bin", self.pages.len() + 1);
        immutable(&self.path.join(&relative), bytes)?;
        self.page(name, &relative, digest, decoded, None)
    }

    fn page(
        &mut self,
        name: &str,
        original: &str,
        original_sha256: Sha256Digest,
        decoded: Decoded,
        pdf_transform: Option<PdfTransform>,
    ) -> ColorizerResult<()> {
        let source_order = self.pages.len();
        let page_id = PageId::new(format!("p{:05}", source_order + 1))?;
        let canonical = format!("source/{}.png", page_id.as_str());
        let canonical_file = self.path.join(&canonical);
        images::write_png(&decoded.image, &canonical_file)?;
        // Recovery can expose the first journaled revision even if the CLI never returns.
        let (classification, evidence) = colorizer_vision::classify_page_image(&decoded.image);
        let (width, height) = (decoded.image.width(), decoded.image.height());
        self.pages.push(Page {
            page_id,
            source_order,
            display_name: name.into(),
            original_relpath: RelativeWorkPath::new(original)?,
            original_sha256,
            canonical_relpath: RelativeWorkPath::new(canonical)?,
            canonical_sha256: Sha256Digest::from_bounded_file(canonical_file, images::MAX_INPUT)?,
            width,
            height,
            bit_depth: images::depth(&decoded.image),
            has_alpha: decoded.image.color().has_alpha(),
            exif_orientation: decoded.orientation,
            icc_policy: decoded.icc_policy.into(),
            pdf_transform,
            is_spread: is_spread(width, height),
            classification,
            color_pixel_ratio: evidence.color_pixel_ratio,
            mask_rev: None,
            layer_rev: None,
            rendered_rev: None,
            review_rev: None,
        });
        Ok(())
    }
}

pub fn import_project(
    input: &InputSpec,
    options: &ImportOptions,
    root: &WorkRoot,
) -> ColorizerResult<Project> {
    if options.max_pixels_per_page == 0 || !(12.0..=600.0).contains(&options.pdf_dpi) {
        return Err(invalid("invalid pixel budget or PDF DPI"));
    }
    let (kind, path) = match input {
        InputSpec::SingleImage(p) => (SourceKind::SingleImage, p),
        InputSpec::Folder(p) => (SourceKind::Folder, p),
        InputSpec::Cbz(p) => (SourceKind::Cbz, p),
        InputSpec::Cbr(p) => (SourceKind::Cbr, p),
        InputSpec::Pdf(p) => (SourceKind::Pdf, p),
    };
    let _lock = acquire_import_lock(root)?;
    let manifest = work_path(root, "project.json")?;
    let state = work_path(root, ".import.state.json")?;
    let staging = work_path(root, ".import.stage")?;
    let published = file_present(&manifest)?;
    if published || file_present(&work_path(root, "project.intent.json")?)? {
        let recorded = file_present(&state)?;
        if recorded || !published {
            // Complete the durable intent and verify published data before retiring staging.
            load_project(root)?;
        }
        if recorded {
            validate_import_record(&state)?;
            finish_import(root, &state, &staging)?;
        }
        return Err(committed());
    }
    recover_staging(root, &state, &staging)?;
    for name in ["originals", "source"] {
        let destination = work_path(root, name)?;
        if fs::read_dir(destination)?.next().transpose()?.is_some() {
            return Err(ColorizerError::Conflict(format!(
                "import destination already contains {name} files"
            )));
        }
    }
    let mut record = tempfile::NamedTempFile::new_in(root.path())?;
    record.write_all(IMPORT_STATE)?;
    record.as_file().sync_all()?;
    record.persist_noclobber(&state).map_err(|e| e.error)?;
    sync_work_dir(root.path())?;
    let result = stage_and_commit(input, options, root, kind, path, &staging);
    if result.is_ok()
        || (!file_present(&manifest)? && !file_present(&work_path(root, "project.intent.json")?)?)
    {
        if result.is_ok() {
            finish_import(root, &state, &staging)?;
        } else {
            recover_staging(root, &state, &staging)?;
        }
    }
    result
}

fn stage_and_commit(
    input: &InputSpec,
    options: &ImportOptions,
    root: &WorkRoot,
    kind: SourceKind,
    path: &Path,
    staging: &Path,
) -> ColorizerResult<Project> {
    fs::create_dir(staging)?;
    for dir in ["originals", "source"] {
        fs::create_dir(staging.join(dir))?;
    }
    let mut stage = ImportStage {
        path: staging,
        options,
        pages: Vec::new(),
    };
    let mut omitted = Vec::new();
    let mut chapter_metadata = None;
    match input {
        InputSpec::SingleImage(p) => stage.image(file_name(p)?, &read_file(p, MAX_PAGE_BYTES)?)?,
        InputSpec::Folder(p) => {
            let mut entries = Vec::new();
            let mut comic_info = None;
            let mut skipped_directories = Vec::new();
            for entry in fs::read_dir(p)? {
                let entry = entry?;
                let kind = entry.file_type()?;
                let n = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| invalid("folder entry name is not UTF-8"))?;
                if kind.is_dir() {
                    if !root.path().starts_with(entry.path().canonicalize()?)
                        && !matches!(entry_kind(&format!("{n}/child")), EntryKind::Metadata)
                    {
                        skipped_directories.push(format!("{n}/"));
                    }
                    continue;
                }
                match entry_kind(&n) {
                    EntryKind::Page if !kind.is_file() => {
                        return Err(invalid(format!("image entry is not a regular file: {n}")));
                    }
                    EntryKind::Page => {
                        entries.push((n, entry.path()));
                        if entries.len() > crate::archive::MAX_PAGES {
                            return Err(invalid("folder page count exceeds limit"));
                        }
                    }
                    EntryKind::Metadata if metadata::is_comic_info(&n) => {
                        if !kind.is_file() {
                            return Err(invalid("ComicInfo.xml is not a regular file"));
                        }
                        if comic_info.replace(entry.path()).is_some() {
                            return Err(invalid("multiple ComicInfo.xml entries"));
                        }
                    }
                    EntryKind::Unsupported if kind.is_file() => omitted.push(n),
                    _ => (),
                }
            }
            check_omissions(&mut omitted, options.allow_partial_import)?;
            if entries.is_empty() && !skipped_directories.is_empty() {
                skipped_directories.sort_by(|a, b| natural_cmp(a, b));
                return Err(invalid(format!(
                    "folder contains no immediate image pages; skipped subdirectories: {}",
                    skipped_directories.join(", ")
                )));
            }
            omitted.extend(skipped_directories);
            omitted.sort_by(|a, b| natural_cmp(a, b));
            if let Some(path) = comic_info {
                chapter_metadata = metadata::import(&read_file(&path, metadata::MAX_BYTES)?)?;
            }
            entries.sort_by(|a, b| natural_cmp(&a.0, &b.0));
            for (n, p) in entries {
                stage.image(&n, &read_file(&p, MAX_PAGE_BYTES)?)?;
            }
        }
        InputSpec::Cbz(p) => {
            let originals = staging.join("originals/book.cbz");
            immutable(&originals, &read_file(p, MAX_INPUT)?)?;
            let mut zip = ZipPages::open(&originals, options.allow_partial_import, &mut omitted)?;
            if let Some((_, index)) = zip.comic_info.take() {
                chapter_metadata = metadata::import(&zip.read(index)?)?;
            }
            for (name, index) in std::mem::take(&mut zip.entries) {
                stage.image(&name, &zip.read(index)?)?;
            }
        }
        InputSpec::Cbr(p) => {
            let raw = staging.join("originals/book.cbr");
            immutable(&raw, &read_file(p, MAX_INPUT)?)?;
            let extracted = tempfile::tempdir_in(staging)?;
            let rar = extract_rar(
                &raw,
                extracted.path(),
                options.allow_partial_import,
                &mut omitted,
            )?;
            if let Some(path) = rar.comic_info {
                chapter_metadata = metadata::import(&read_file(&path, metadata::MAX_BYTES)?)?;
            }
            for (name, path) in rar.entries {
                stage.image(&name, &read_file(&path, MAX_PAGE_BYTES)?)?;
            }
        }
        InputSpec::Pdf(p) => {
            let bytes = read_file(p, MAX_INPUT)?;
            let digest = Sha256Digest::from_bytes(&bytes);
            let original = "originals/book.pdf";
            immutable(&staging.join(original), &bytes)?;
            pdf::rasterize(
                bytes,
                options.pdf_dpi,
                options.max_pixels_per_page,
                |index, image, transform| {
                    stage.page(
                        &format!("Page {}", index + 1),
                        original,
                        digest.clone(),
                        Decoded {
                            image,
                            orientation: None,
                            icc_policy: "rasterized_srgb",
                        },
                        Some(transform),
                    )
                },
            )?;
        }
    }
    check_count(stage.pages.len())?;
    let mut identity = b"comic-chapter-v1\0".to_vec();
    identity.extend_from_slice(&(stage.pages.len() as u64).to_be_bytes());
    for page in &stage.pages {
        identity.extend_from_slice(page.original_sha256.as_str().as_bytes());
        identity.extend_from_slice(page.canonical_sha256.as_str().as_bytes());
    }
    let digest = Sha256Digest::from_bytes(&identity);
    let infer_rtl = !options.reading_direction_explicit
        && chapter_metadata
            .as_ref()
            .and_then(|m| m.manga.as_deref())
            .is_some_and(|m| m.trim() == metadata::RTL);
    let reading_direction = if infer_rtl {
        ReadingDirection::RightToLeft
    } else {
        options.reading_direction
    };
    let mut project = Project::new(
        format!("comic-{}", &digest.as_str()[..16]),
        SourceSpec {
            kind,
            original_name: source_name(path)?,
            page_count: stage.pages.len(),
            chapter_metadata,
        },
        env!("CARGO_PKG_VERSION"),
    )?;
    project.pages = stage.pages;
    project.reading_direction = Some(match reading_direction {
        ReadingDirection::LeftToRight => "left-to-right".into(),
        ReadingDirection::RightToLeft => "right-to-left".into(),
    });
    project.omitted_input_entries = omitted;
    project.validate()?;
    for dir in ["originals", "source"] {
        let source = staging.join(dir);
        let destination = work_path(root, dir)?;
        sync_work_dir(&source)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            fs::hard_link(entry.path(), destination.join(entry.file_name()))?;
        }
        sync_work_dir(&destination)?;
    }
    sync_work_dir(staging)?;
    commit_project(root, &project)
}

const IMPORT_STATE: &[u8] = br#"{"version":1,"stage":".import.stage"}"#;

fn acquire_import_lock(root: &WorkRoot) -> ColorizerResult<File> {
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(work_path(root, ".import.lock")?)?;
    // Keep the lock file name stable while the OS releases the handle on exit.
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(ColorizerError::Conflict(
            "import already in progress".into(),
        )),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

fn work_path(root: &WorkRoot, name: &str) -> ColorizerResult<PathBuf> {
    root.resolve(&RelativeWorkPath::new(name)?)
}

fn file_present(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn committed() -> ColorizerError {
    ColorizerError::Conflict("import destination already contains project.json".into())
}

fn sync_work_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn validate_import_record(state: &Path) -> ColorizerResult<()> {
    if read_file(state, IMPORT_STATE.len() as u64)? != IMPORT_STATE {
        return Err(ColorizerError::Conflict(
            "unrecognized import staging record".into(),
        ));
    }
    Ok(())
}

fn finish_import(root: &WorkRoot, state: &Path, staging: &Path) -> ColorizerResult<()> {
    if file_present(staging)? {
        clear_recorded_stage(root, staging, true)?;
    }
    fs::remove_file(state)?;
    sync_work_dir(root.path())?;
    Ok(())
}

fn recover_staging(root: &WorkRoot, state: &Path, staging: &Path) -> ColorizerResult<()> {
    if file_present(state)? {
        validate_import_record(state)?;
        if file_present(staging)? {
            clear_recorded_stage(root, staging, false)?;
        }
        fs::remove_file(state)?;
        sync_work_dir(root.path())?;
    } else if file_present(staging)? {
        return Err(ColorizerError::Conflict(
            "import staging directory has no transaction record".into(),
        ));
    } else {
        for entry in fs::read_dir(root.path())? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(suffix) = name.to_str().and_then(|name| name.strip_prefix("import-")) else {
                continue;
            };
            if suffix.len() == 6
                && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
                && entry.file_type()?.is_dir()
            {
                let stage = work_path(root, &format!("import-{suffix}"))?;
                if let Some(files) = StagedFiles::read(root, &stage, true)? {
                    files.remove(root, &stage, false, true)?;
                }
            }
        }
    }
    Ok(())
}

fn is_page_number(number: &str) -> bool {
    number.len() == 5 && number.bytes().all(|b| b.is_ascii_digit())
}

fn is_legacy_suffix(suffix: &str) -> bool {
    suffix.len() == 6 && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
}

#[derive(Default)]
struct StagedFiles {
    pages: Vec<(PathBuf, PathBuf)>,
    rar_members: Vec<PathBuf>,
    directories: Vec<PathBuf>,
}

fn clear_recorded_stage(root: &WorkRoot, stage: &Path, published: bool) -> ColorizerResult<()> {
    let files = StagedFiles::read(root, stage, false)?.ok_or_else(|| {
        ColorizerError::Conflict("unexpected import staging entry; retained for recovery".into())
    })?;
    files.remove(root, stage, published, false)
}

impl StagedFiles {
    fn read(root: &WorkRoot, stage: &Path, legacy: bool) -> ColorizerResult<Option<Self>> {
        let mut files = Self::default();
        let mut page_directories = 0;
        for dir in fs::read_dir(stage)? {
            let dir = dir?;
            let name = dir.file_name();
            let path = dir.path();
            if !dir.file_type()?.is_dir() || path.canonicalize()? != path {
                return Ok(None);
            }
            match name.to_str() {
                Some(kind @ ("originals" | "source")) => {
                    page_directories += 1;
                    let destination = work_path(root, kind)?;
                    for item in fs::read_dir(&path)? {
                        let item = item?;
                        let name = item.file_name();
                        let known = name.to_str().is_some_and(|n| match kind {
                            "originals" => {
                                matches!(n, "book.cbz" | "book.cbr" | "book.pdf")
                                    || n.strip_suffix(".bin").is_some_and(is_page_number)
                            }
                            _ => n
                                .strip_prefix('p')
                                .and_then(|n| n.strip_suffix(".png"))
                                .is_some_and(is_page_number),
                        });
                        if !known || !item.file_type()?.is_file() {
                            return Ok(None);
                        }
                        files.pages.push((item.path(), destination.join(name)));
                    }
                }
                Some(n) if n.strip_prefix(".tmp").is_some_and(is_legacy_suffix) => {
                    for member in fs::read_dir(&path)? {
                        let member = member?;
                        let known = member.file_name().to_str().is_some_and(|n| {
                            (!legacy && n == metadata::NAME)
                                || (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                        });
                        if !known || !member.file_type()?.is_file() {
                            return Ok(None);
                        }
                        files.rar_members.push(member.path());
                    }
                }
                _ => return Ok(None),
            }
            files.directories.push(path);
        }
        // The old random staging names have no recorded owner. Recognize only their full layout.
        Ok((!legacy || page_directories == 2).then_some(files))
    }

    fn remove(
        self,
        root: &WorkRoot,
        stage: &Path,
        published: bool,
        legacy: bool,
    ) -> ColorizerResult<()> {
        if published && !self.rar_members.is_empty() {
            return Err(ColorizerError::Conflict(
                "unexpected loose RAR files after publication; retained for recovery".into(),
            ));
        }
        let mut promoted = Vec::new();
        for (staged, target) in &self.pages {
            let linked = match target.symlink_metadata() {
                Ok(metadata) => {
                    let linked = metadata.is_file() && same_file::is_same_file(staged, target)?;
                    if legacy && !linked {
                        return Err(ColorizerError::Conflict(
                            "ambiguous legacy import stage retained".into(),
                        ));
                    }
                    linked
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => false,
                Err(error) => return Err(error.into()),
            };
            if published && !linked {
                return Err(ColorizerError::Conflict(format!(
                    "published import staging file has no matching hard link: {}",
                    staged.display()
                )));
            }
            if linked && !published {
                promoted.push(target);
            }
        }
        if legacy && promoted.is_empty() {
            return Ok(());
        }
        if !promoted.is_empty() {
            for path in promoted {
                fs::remove_file(path)?;
            }
            for dir in ["originals", "source"] {
                sync_work_dir(&work_path(root, dir)?)?;
            }
        }
        for (staged, _) in self.pages {
            fs::remove_file(staged)?;
        }
        for path in self.rar_members {
            fs::remove_file(path)?;
        }
        for dir in self.directories {
            fs::remove_dir(dir)?;
        }
        // If an unknown file appears during cleanup, preserve it and the transaction marker.
        fs::remove_dir(stage)?;
        sync_work_dir(root.path())?;
        Ok(())
    }
}
