use crate::invalid;
use colorizer_ir::{ColorizerError, ColorizerResult};
use std::{
    ffi::OsStr,
    fs::{self, File, Metadata},
    io,
    path::{Component, Path, PathBuf},
    rc::Rc,
};

/// An opened output directory and its path back to the filesystem root.
#[derive(Clone)]
pub(crate) struct Directory(Rc<OpenedDirectory>);

struct OpenedDirectory {
    path: PathBuf,
    handle: File,
    parent: Option<(Directory, PathBuf)>,
}

impl Directory {
    pub(crate) fn existing(path: &Path) -> ColorizerResult<Self> {
        let absolute = std::path::absolute(path)?;
        let mut prefix = PathBuf::new();
        let mut current: Option<Self> = None;
        for component in absolute.components() {
            match component {
                Component::Prefix(value) => prefix.push(value.as_os_str()),
                Component::RootDir => {
                    prefix.push(component.as_os_str());
                    current = Some(Self::open(prefix.clone(), None)?);
                }
                Component::Normal(name) => {
                    let parent = current
                        .as_ref()
                        .ok_or_else(|| invalid("output path needs a root"))?;
                    current = Some(parent.child(name)?);
                }
                Component::ParentDir => {
                    if let Some((parent, _)) = current.as_ref().and_then(|d| d.0.parent.as_ref()) {
                        current = Some(parent.clone());
                    }
                }
                Component::CurDir => {}
            }
        }
        current.ok_or_else(|| invalid("output path needs a root directory"))
    }

    fn open(path: PathBuf, parent: Option<(Self, PathBuf)>) -> ColorizerResult<Self> {
        check_directory(&fs::symlink_metadata(&path)?)?;
        let handle = open_directory(&path)?;
        check_directory(&handle.metadata()?)?;
        let directory = Self(Rc::new(OpenedDirectory {
            path: anchored_path(path, &handle),
            handle,
            parent,
        }));
        directory.check_location()?;
        Ok(directory)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0.path
    }

    pub(crate) fn child(&self, name: &OsStr) -> ColorizerResult<Self> {
        Self::open(
            self.path().join(name),
            Some((self.clone(), PathBuf::from(name))),
        )
    }

    pub(crate) fn ensure_attached(&self) -> ColorizerResult<()> {
        if let Some((parent, _)) = &self.0.parent {
            parent.ensure_attached()?;
        }
        self.check_location()
    }

    fn check_location(&self) -> ColorizerResult<()> {
        if let Some((parent, name)) = &self.0.parent {
            let attached = fs::symlink_metadata(parent.path().join(name))?;
            check_directory(&attached)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                let held = self.0.handle.metadata()?;
                if (attached.dev(), attached.ino()) != (held.dev(), held.ino()) {
                    return Err(ColorizerError::Conflict(
                        "output directory changed during export".into(),
                    ));
                }
            }
            #[cfg(not(unix))]
            check_directory(&self.0.handle.metadata()?)?;
        }
        Ok(())
    }

    pub(crate) fn publish_directory(
        &self,
        staged: &Self,
        payload: &str,
        leaf: &OsStr,
    ) -> ColorizerResult<()> {
        match fs::symlink_metadata(self.path().join(leaf)) {
            Ok(_) => return Err(ColorizerError::Conflict("export destination exists".into())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        #[cfg(target_os = "linux")]
        rustix::fs::renameat_with(
            &staged.0.handle,
            payload,
            &self.0.handle,
            leaf,
            rustix::fs::RenameFlags::NOREPLACE,
        )
        .map_err(io::Error::from)?;
        #[cfg(not(target_os = "linux"))]
        fs::rename(staged.path().join(payload), self.path().join(leaf))?;
        Ok(())
    }
}

/// Keep cleanup relative to the held stage. Drop the open directory before removing
/// its empty entry on Windows, where the handle denies deletion of its name.
pub(crate) struct StagingDirectory {
    pub(crate) directory: Directory,
    entry: EmptyEntry,
}

struct EmptyEntry(Option<PathBuf>);

impl Drop for EmptyEntry {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = fs::remove_dir(path);
        }
    }
}

impl StagingDirectory {
    pub(crate) fn new(parent: &Directory) -> ColorizerResult<Self> {
        let mut builder = tempfile::Builder::new();
        builder.prefix("colorizer-export-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let path = builder.tempdir_in(parent.path())?.keep();
        let entry = EmptyEntry(Some(path.clone()));
        let name = path
            .file_name()
            .ok_or_else(|| invalid("missing staging directory name"))?;
        let directory = parent.child(name)?;
        Ok(Self { directory, entry })
    }
}

impl Drop for StagingDirectory {
    fn drop(&mut self) {
        let payload = self.directory.path().join("payload");
        if let Ok(metadata) = fs::symlink_metadata(&payload) {
            if metadata.is_dir() && !metadata.file_type().is_symlink() {
                let _ = fs::remove_dir_all(&payload);
            } else {
                let _ = fs::remove_file(&payload);
            }
        }
        if self.directory.check_location().is_err() {
            self.entry.0 = None;
        }
    }
}

fn check_directory(metadata: &Metadata) -> ColorizerResult<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(invalid("output directory contains a reparse point"));
        }
    }
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(invalid("output path needs an existing, unlinked directory"));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn anchored_path(_: PathBuf, handle: &File) -> PathBuf {
    use std::os::fd::AsRawFd;
    PathBuf::from(format!("/proc/self/fd/{}", handle.as_raw_fd()))
}

#[cfg(not(target_os = "linux"))]
fn anchored_path(path: PathBuf, _: &File) -> PathBuf {
    path
}

#[cfg(target_os = "linux")]
fn open_directory(path: &Path) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags, open};
    Ok(File::from(open(
        path,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?))
}

#[cfg(windows)]
fn open_directory(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_SHARE_READ: u32 = 1;
    const FILE_SHARE_WRITE: u32 = 2;
    const FILE_READ_ATTRIBUTES: u32 = 0x80;
    // Only metadata access is needed to hold a traversable ancestor against replacement.
    File::options()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

#[cfg(not(any(windows, target_os = "linux")))]
fn open_directory(path: &Path) -> io::Result<File> {
    File::open(path)
}
