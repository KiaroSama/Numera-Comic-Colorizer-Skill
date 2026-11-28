use crate::{
    archive::{ZipPages, check_count, extract_rar},
    images::{self, Decoded, MAX_INPUT, MAX_PAGE_BYTES, MAX_PIXELS, read_file},
    invalid, is_spread, natural_cmp, pdf,
};
use colorizer_ir::{
    ColorizerError, ColorizerResult, Page, PageId, PdfTransform, Project, RelativeWorkPath,
    Sha256Digest, SourceKind, SourceSpec, WorkRoot, commit_project,
};
use std::{
    fs::{self, File},
    io::Write,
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
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            max_pixels_per_page: MAX_PIXELS,
            pdf_dpi: 144.0,
            reading_direction: ReadingDirection::default(),
        }
    }
}

fn file_name(path: &Path) -> ColorizerResult<&str> {
    path.file_name()
        .and_then(|s| s.to_str())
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
        let (classification, color_pixel_ratio) = images::classify(&decoded.image);
        let (width, height) = (decoded.image.width(), decoded.image.height());
        self.pages.push(Page {
            page_id,
            source_order,
            display_name: name.into(),
            original_relpath: RelativeWorkPath::new(original)?,
            original_sha256,
            canonical_relpath: RelativeWorkPath::new(canonical)?,
            canonical_sha256: Sha256Digest::from_file(canonical_file)?,
            width,
            height,
            bit_depth: images::depth(&decoded.image),
            has_alpha: decoded.image.color().has_alpha(),
            exif_orientation: decoded.orientation,
            icc_policy: decoded.icc_policy.into(),
            pdf_transform,
            is_spread: is_spread(width, height),
            classification,
            color_pixel_ratio,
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
    let lock = root.resolve(&RelativeWorkPath::new(".import.lock")?)?;
    File::options().write(true).create_new(true).open(&lock)?;
    let _lock = ImportLock(lock);
    if root.path().join("project.json").symlink_metadata().is_ok() {
        return Err(ColorizerError::Conflict(
            "import destination already contains project.json".into(),
        ));
    }
    for name in ["originals", "source"] {
        let destination = root.resolve(&RelativeWorkPath::new(name)?)?;
        if fs::read_dir(destination)?.next().is_some() {
            return Err(ColorizerError::Conflict(format!(
                "import destination already contains {name} files"
            )));
        }
    }
    let temp = tempfile::Builder::new()
        .prefix("import-")
        .tempdir_in(root.path())?;
    fs::create_dir(temp.path().join("originals"))?;
    fs::create_dir(temp.path().join("source"))?;
    let mut stage = ImportStage {
        path: temp.path(),
        options,
        pages: Vec::new(),
    };
    match input {
        InputSpec::SingleImage(p) => stage.image(file_name(p)?, &read_file(p, MAX_PAGE_BYTES)?)?,
        InputSpec::Folder(p) => {
            let mut entries = Vec::new();
            for entry in fs::read_dir(p)? {
                let entry = entry?;
                let n = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| invalid("folder entry name is not UTF-8"))?;
                if images::supported_name(&n) {
                    if !entry.file_type()?.is_file() {
                        return Err(invalid(format!("image entry is not a regular file: {n}")));
                    }
                    entries.push((n, entry.path()));
                    if entries.len() > crate::archive::MAX_PAGES {
                        return Err(invalid("folder page count exceeds limit"));
                    }
                }
            }
            entries.sort_by(|a, b| natural_cmp(&a.0, &b.0));
            for (n, p) in entries {
                stage.image(&n, &read_file(&p, MAX_PAGE_BYTES)?)?;
            }
        }
        InputSpec::Cbz(p) => {
            let originals = temp.path().join("originals/book.cbz");
            immutable(&originals, &read_file(p, MAX_INPUT)?)?;
            let mut zip = ZipPages::open(&originals)?;
            for (name, index) in std::mem::take(&mut zip.entries) {
                stage.image(&name, &zip.read(index)?)?;
            }
        }
        InputSpec::Cbr(p) => {
            let raw = temp.path().join("originals/book.cbr");
            immutable(&raw, &read_file(p, MAX_INPUT)?)?;
            let extracted = tempfile::tempdir_in(temp.path())?;
            for (name, path) in extract_rar(&raw, extracted.path())? {
                stage.image(&name, &read_file(&path, MAX_PAGE_BYTES)?)?;
            }
        }
        InputSpec::Pdf(p) => {
            let bytes = read_file(p, MAX_INPUT)?;
            let digest = Sha256Digest::from_bytes(&bytes);
            let original = "originals/book.pdf";
            immutable(&temp.path().join(original), &bytes)?;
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
    let digest = stage
        .pages
        .first()
        .ok_or_else(|| invalid("no source pages"))?
        .original_sha256
        .as_str();
    let mut project = Project::new(
        format!("comic-{}", &digest[..16]),
        SourceSpec {
            kind,
            original_name: file_name(path)?.into(),
            page_count: stage.pages.len(),
        },
        env!("CARGO_PKG_VERSION"),
    )?;
    project.pages = stage.pages;
    project.validate()?;
    let mut promoted = Vec::new();
    for dir in ["originals", "source"] {
        for entry in fs::read_dir(temp.path().join(dir))? {
            let entry = entry?;
            let destination = root.path().join(dir).join(entry.file_name());
            if let Err(error) = fs::hard_link(entry.path(), &destination) {
                for path in promoted {
                    fs::remove_file(path)?;
                }
                return Err(error.into());
            }
            promoted.push(destination);
        }
    }
    // Keep promoted originals if a journal commit fails; recovery may need them.
    commit_project(root, &project)
}

struct ImportLock(PathBuf);
impl Drop for ImportLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
