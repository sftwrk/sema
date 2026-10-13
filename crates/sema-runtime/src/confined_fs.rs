//! Descriptor-relative filesystem operations confined beneath a project root.

use std::ffi::OsString;
use std::io;
use std::path::Path;

pub(crate) const MAX_READ_BYTES: u64 = 256 * 1024 * 1024;

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod generation;

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) use generation::replace_checked;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EntryKind {
    File,
    Directory,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, message.into())
}

#[cfg(unix)]
mod imp {
    use std::ffi::{CStr, CString, OsStr, OsString};
    use std::fs::File;
    use std::io::{self, Read, Write};
    use std::mem::MaybeUninit;
    use std::os::fd::{AsRawFd, FromRawFd, RawFd};
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::path::{Component, Path};

    use super::{invalid, EntryKind, MAX_READ_BYTES};

    const MAX_REMOVE_DEPTH: usize = 64;
    const MAX_REMOVE_ENTRIES: usize = 1_000_000;

    pub(super) struct Parent {
        pub(super) directory: File,
        pub(super) leaf: CString,
    }

    fn components(relative: &Path) -> io::Result<Vec<CString>> {
        if relative.is_absolute() {
            return Err(invalid("confined path must be relative"));
        }
        let mut result = Vec::new();
        for component in relative.components() {
            match component {
                Component::Normal(value) => result.push(c_string(value)?),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(invalid("confined path contains a forbidden component"));
                }
            }
        }
        Ok(result)
    }

    fn c_string(value: &OsStr) -> io::Result<CString> {
        CString::new(value.as_bytes()).map_err(|_| invalid("confined path contains NUL"))
    }

    fn nofollow_error(parent: RawFd, name: &CStr) -> io::Error {
        let original = io::Error::last_os_error();
        let mut metadata = MaybeUninit::<libc::stat>::uninit();
        // SAFETY: `parent` is live, `name` is NUL-terminated, and `metadata`
        // points to writable storage for one `stat` value.
        let status = unsafe {
            libc::fstatat(
                parent,
                name.as_ptr(),
                metadata.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if status == 0 {
            // SAFETY: fstatat initialized `metadata` after returning success.
            let metadata = unsafe { metadata.assume_init() };
            if metadata.st_mode & libc::S_IFMT == libc::S_IFLNK {
                return invalid("confined path contains a symbolic link");
            }
        }
        original
    }

    pub(super) fn root_directory(root: &Path) -> io::Result<File> {
        let root = c_string(root.as_os_str())?;
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        // SAFETY: `root` is NUL-terminated and open returns a separately owned descriptor.
        let descriptor = unsafe { libc::open(root.as_ptr(), flags) };
        if descriptor < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: open returned a new owned descriptor for a non-symlink directory.
        Ok(unsafe { File::from_raw_fd(descriptor) })
    }

    pub(super) fn open_directory_at(parent: RawFd, name: &CStr, create: bool) -> io::Result<File> {
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        // SAFETY: `parent` is a live directory descriptor and `name` is NUL-terminated.
        let mut descriptor = unsafe { libc::openat(parent, name.as_ptr(), flags) };
        if descriptor < 0 && create && io::Error::last_os_error().kind() == io::ErrorKind::NotFound
        {
            // SAFETY: arguments have the same validity as the openat call above.
            let status = unsafe { libc::mkdirat(parent, name.as_ptr(), 0o777) };
            if status < 0 && io::Error::last_os_error().kind() != io::ErrorKind::AlreadyExists {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: arguments have the same validity as the first openat call.
            descriptor = unsafe { libc::openat(parent, name.as_ptr(), flags) };
        }
        if descriptor < 0 {
            return Err(nofollow_error(parent, name));
        }
        // SAFETY: openat returned a new owned descriptor.
        Ok(unsafe { File::from_raw_fd(descriptor) })
    }

    fn directory(root: &Path, relative: &Path, create: bool) -> io::Result<File> {
        let mut current = root_directory(root)?;
        for component in components(relative)? {
            current = open_directory_at(current.as_raw_fd(), &component, create)?;
        }
        Ok(current)
    }

    pub(super) fn parent(root: &Path, relative: &Path, create: bool) -> io::Result<Parent> {
        parent_from(root_directory(root)?, relative, create)
    }

    pub(super) fn parent_from(
        mut directory: File,
        relative: &Path,
        create: bool,
    ) -> io::Result<Parent> {
        let mut components = components(relative)?;
        let leaf = components
            .pop()
            .ok_or_else(|| invalid("confined file path must name a project child"))?;
        for component in components {
            directory = open_directory_at(directory.as_raw_fd(), &component, create)?;
        }
        Ok(Parent { directory, leaf })
    }

    pub(super) fn open_file_at(
        parent: &Parent,
        flags: libc::c_int,
        mode: libc::mode_t,
    ) -> io::Result<File> {
        // SAFETY: the parent descriptor is live and the leaf is NUL-terminated.
        let descriptor = unsafe {
            libc::openat(
                parent.directory.as_raw_fd(),
                parent.leaf.as_ptr(),
                flags | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                libc::c_uint::from(mode),
            )
        };
        if descriptor < 0 {
            return Err(nofollow_error(parent.directory.as_raw_fd(), &parent.leaf));
        }
        // SAFETY: openat returned a new owned descriptor.
        Ok(unsafe { File::from_raw_fd(descriptor) })
    }

    pub(super) fn require_regular(file: &File) -> io::Result<()> {
        if file.metadata()?.is_file() {
            Ok(())
        } else {
            Err(invalid("confined file operation requires a regular file"))
        }
    }

    fn stat_at(parent: RawFd, name: &CStr) -> io::Result<Option<libc::stat>> {
        let mut metadata = MaybeUninit::<libc::stat>::zeroed();
        // SAFETY: the output points to valid writable storage and the path arguments are valid.
        let status = unsafe {
            libc::fstatat(
                parent,
                name.as_ptr(),
                metadata.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if status == 0 {
            // SAFETY: fstatat initialized the structure on success.
            return Ok(Some(unsafe { metadata.assume_init() }));
        }
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::NotFound {
            Ok(None)
        } else {
            Err(error)
        }
    }

    fn stat_kind(metadata: &libc::stat) -> io::Result<EntryKind> {
        let kind = metadata.st_mode & libc::S_IFMT;
        if kind == libc::S_IFREG {
            Ok(EntryKind::File)
        } else if kind == libc::S_IFDIR {
            Ok(EntryKind::Directory)
        } else if kind == libc::S_IFLNK {
            Err(invalid("confined filesystem operations reject symlinks"))
        } else {
            Err(invalid(
                "confined filesystem operations reject special files",
            ))
        }
    }

    pub(super) fn read(root: &Path, relative: &Path) -> io::Result<Vec<u8>> {
        let parent = parent(root, relative, false)?;
        let mut file = open_file_at(&parent, libc::O_RDONLY, 0)?;
        require_regular(&file)?;
        let length = file.metadata()?.len();
        if length > MAX_READ_BYTES {
            return Err(invalid(format!(
                "confined read exceeds {MAX_READ_BYTES} bytes"
            )));
        }
        let mut output = Vec::with_capacity(usize::try_from(length).unwrap_or(0));
        Read::by_ref(&mut file)
            .take(MAX_READ_BYTES + 1)
            .read_to_end(&mut output)?;
        if output.len() as u64 > MAX_READ_BYTES {
            return Err(invalid(format!(
                "confined read exceeds {MAX_READ_BYTES} bytes"
            )));
        }
        Ok(output)
    }

    pub(super) fn write(root: &Path, relative: &Path, bytes: &[u8]) -> io::Result<()> {
        let parent = parent(root, relative, true)?;
        let mut file = open_file_at(
            &parent,
            libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC,
            0o666,
        )?;
        require_regular(&file)?;
        file.write_all(bytes)
    }

    pub(super) fn append(root: &Path, relative: &Path, bytes: &[u8]) -> io::Result<()> {
        let parent = parent(root, relative, true)?;
        let mut file = open_file_at(
            &parent,
            libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND,
            0o666,
        )?;
        require_regular(&file)?;
        file.write_all(bytes)
    }

    pub(super) fn touch(root: &Path, relative: &Path) -> io::Result<()> {
        let parent = parent(root, relative, true)?;
        let file = open_file_at(&parent, libc::O_WRONLY | libc::O_CREAT, 0o666)?;
        require_regular(&file)
    }

    pub(super) fn create_dir_all(root: &Path, relative: &Path) -> io::Result<()> {
        directory(root, relative, true).map(drop)
    }

    pub(super) fn copy(root: &Path, source: &Path, destination: &Path) -> io::Result<()> {
        let source_parent = parent(root, source, false)?;
        let mut input = open_file_at(&source_parent, libc::O_RDONLY, 0)?;
        require_regular(&input)?;
        let destination_parent = parent(root, destination, true)?;
        let mut output = open_file_at(
            &destination_parent,
            libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC,
            0o666,
        )?;
        require_regular(&output)?;
        io::copy(&mut input, &mut output).map(drop)
    }

    pub(super) fn rename(root: &Path, source: &Path, destination: &Path) -> io::Result<()> {
        let source_parent = parent(root, source, false)?;
        let destination_parent = parent(root, destination, true)?;
        let source_metadata = stat_at(source_parent.directory.as_raw_fd(), &source_parent.leaf)?
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        stat_kind(&source_metadata)?;
        if let Some(destination_metadata) = stat_at(
            destination_parent.directory.as_raw_fd(),
            &destination_parent.leaf,
        )? {
            stat_kind(&destination_metadata)?;
        }
        // SAFETY: both directory descriptors and both NUL-terminated leaf names remain live.
        let status = unsafe {
            libc::renameat(
                source_parent.directory.as_raw_fd(),
                source_parent.leaf.as_ptr(),
                destination_parent.directory.as_raw_fd(),
                destination_parent.leaf.as_ptr(),
            )
        };
        if status == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    fn directory_names(directory: &File) -> io::Result<Vec<CString>> {
        // SAFETY: dup receives a live descriptor and returns a separately owned descriptor.
        let duplicate = unsafe { libc::dup(directory.as_raw_fd()) };
        if duplicate < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: fdopendir takes ownership of the duplicated directory descriptor.
        let stream = unsafe { libc::fdopendir(duplicate) };
        if stream.is_null() {
            // SAFETY: fdopendir failed and did not take ownership.
            unsafe { libc::close(duplicate) };
            return Err(io::Error::last_os_error());
        }
        let mut names = Vec::new();
        loop {
            // SAFETY: the DIR pointer remains live until closed below.
            let entry = unsafe { libc::readdir(stream) };
            if entry.is_null() {
                break;
            }
            // SAFETY: POSIX guarantees d_name is NUL-terminated for a returned entry.
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
            if name.to_bytes() == b"." || name.to_bytes() == b".." {
                continue;
            }
            if names.len() == MAX_REMOVE_ENTRIES {
                // SAFETY: stream is live and owns its descriptor.
                unsafe { libc::closedir(stream) };
                return Err(invalid(format!(
                    "confined removal exceeds {MAX_REMOVE_ENTRIES} entries"
                )));
            }
            names.push(name.to_owned());
        }
        // SAFETY: stream is live and this is its single close.
        if unsafe { libc::closedir(stream) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(names)
    }

    fn remove_at(parent: RawFd, name: &CStr, depth: usize, count: &mut usize) -> io::Result<()> {
        if depth > MAX_REMOVE_DEPTH {
            return Err(invalid(format!(
                "confined removal exceeds depth {MAX_REMOVE_DEPTH}"
            )));
        }
        *count = count
            .checked_add(1)
            .ok_or_else(|| invalid("confined removal entry count overflow"))?;
        if *count > MAX_REMOVE_ENTRIES {
            return Err(invalid(format!(
                "confined removal exceeds {MAX_REMOVE_ENTRIES} entries"
            )));
        }
        let metadata =
            stat_at(parent, name)?.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        match stat_kind(&metadata)? {
            EntryKind::File => {
                // SAFETY: the parent descriptor and leaf name remain valid.
                if unsafe { libc::unlinkat(parent, name.as_ptr(), 0) } == 0 {
                    Ok(())
                } else {
                    Err(io::Error::last_os_error())
                }
            }
            EntryKind::Directory => {
                let directory = open_directory_at(parent, name, false)?;
                for child in directory_names(&directory)? {
                    remove_at(directory.as_raw_fd(), &child, depth + 1, count)?;
                }
                drop(directory);
                // SAFETY: the parent descriptor and leaf name remain valid.
                if unsafe { libc::unlinkat(parent, name.as_ptr(), libc::AT_REMOVEDIR) } == 0 {
                    Ok(())
                } else {
                    Err(io::Error::last_os_error())
                }
            }
        }
    }

    pub(super) fn remove(root: &Path, relative: &Path) -> io::Result<()> {
        let parent = parent(root, relative, false)?;
        let mut count = 0;
        remove_at(parent.directory.as_raw_fd(), &parent.leaf, 0, &mut count)
    }

    pub(super) fn entry_kind(root: &Path, relative: &Path) -> io::Result<Option<EntryKind>> {
        let parent = match parent(root, relative, false) {
            Ok(parent) => parent,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        stat_at(parent.directory.as_raw_fd(), &parent.leaf)?
            .map(|metadata| stat_kind(&metadata))
            .transpose()
    }

    pub(super) fn list(root: &Path, relative: &Path) -> io::Result<Vec<OsString>> {
        let directory = directory(root, relative, false)?;
        directory_names(&directory).map(|names| {
            let mut names = names
                .into_iter()
                .map(|name| OsString::from_vec(name.into_bytes()))
                .collect::<Vec<_>>();
            names.sort();
            names
        })
    }
}

#[cfg(not(unix))]
mod imp {
    use std::ffi::OsString;
    use std::fs::{self, File, OpenOptions};
    use std::io::{self, Read, Write};
    use std::path::{Component, Path, PathBuf};

    use super::{invalid, EntryKind, MAX_READ_BYTES};

    fn path(root: &Path, relative: &Path, create_parent: bool) -> io::Result<PathBuf> {
        if relative.is_absolute()
            || relative.components().any(|component| {
                matches!(
                    component,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return Err(invalid("confined path contains a forbidden component"));
        }
        let root = root.canonicalize()?;
        let output = root.join(relative);
        if create_parent {
            if let Some(parent) = output.parent() {
                fs::create_dir_all(parent)?;
            }
        }
        let parent = output.parent().unwrap_or(&root).canonicalize()?;
        if !parent.starts_with(&root) {
            return Err(invalid("confined path escapes the project root"));
        }
        let mut cursor = root.clone();
        for component in relative.parent().into_iter().flat_map(Path::components) {
            if let Component::Normal(component) = component {
                cursor.push(component);
                if cursor.symlink_metadata()?.file_type().is_symlink() {
                    return Err(invalid("confined filesystem operations reject symlinks"));
                }
            }
        }
        if let Ok(metadata) = output.symlink_metadata() {
            if metadata.file_type().is_symlink() {
                return Err(invalid("confined filesystem operations reject symlinks"));
            }
        }
        Ok(output)
    }

    pub(super) fn read(root: &Path, relative: &Path) -> io::Result<Vec<u8>> {
        let path = path(root, relative, false)?;
        let mut file = File::open(path)?;
        if !file.metadata()?.is_file() || file.metadata()?.len() > MAX_READ_BYTES {
            return Err(invalid("confined read requires a bounded regular file"));
        }
        let mut output = Vec::new();
        file.by_ref()
            .take(MAX_READ_BYTES + 1)
            .read_to_end(&mut output)?;
        if output.len() as u64 > MAX_READ_BYTES {
            return Err(invalid("confined read exceeds its byte limit"));
        }
        Ok(output)
    }

    pub(super) fn write(root: &Path, relative: &Path, bytes: &[u8]) -> io::Result<()> {
        let path = path(root, relative, true)?;
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)?
            .write_all(bytes)
    }

    pub(super) fn append(root: &Path, relative: &Path, bytes: &[u8]) -> io::Result<()> {
        let path = path(root, relative, true)?;
        OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)?
            .write_all(bytes)
    }

    pub(super) fn touch(root: &Path, relative: &Path) -> io::Result<()> {
        OpenOptions::new()
            .write(true)
            .create(true)
            .open(path(root, relative, true)?)
            .map(drop)
    }

    pub(super) fn create_dir_all(root: &Path, relative: &Path) -> io::Result<()> {
        fs::create_dir_all(path(root, relative, true)?)
    }

    pub(super) fn copy(root: &Path, source: &Path, destination: &Path) -> io::Result<()> {
        fs::copy(path(root, source, false)?, path(root, destination, true)?).map(drop)
    }

    pub(super) fn rename(root: &Path, source: &Path, destination: &Path) -> io::Result<()> {
        fs::rename(path(root, source, false)?, path(root, destination, true)?)
    }

    pub(super) fn remove(root: &Path, relative: &Path) -> io::Result<()> {
        let path = path(root, relative, false)?;
        if path.is_dir() {
            fs::remove_dir_all(path)
        } else {
            fs::remove_file(path)
        }
    }

    pub(super) fn entry_kind(root: &Path, relative: &Path) -> io::Result<Option<EntryKind>> {
        let path = match path(root, relative, false) {
            Ok(path) => path,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        match path.symlink_metadata() {
            Ok(metadata) if metadata.is_file() => Ok(Some(EntryKind::File)),
            Ok(metadata) if metadata.is_dir() => Ok(Some(EntryKind::Directory)),
            Ok(_) => Err(invalid(
                "confined filesystem operations reject special files",
            )),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub(super) fn list(root: &Path, relative: &Path) -> io::Result<Vec<OsString>> {
        let mut names = fs::read_dir(path(root, relative, false)?)?
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect::<io::Result<Vec<_>>>()?;
        names.sort();
        Ok(names)
    }
}

pub(crate) fn read(root: &Path, relative: &Path) -> io::Result<Vec<u8>> {
    imp::read(root, relative)
}

pub(crate) fn write(root: &Path, relative: &Path, bytes: &[u8]) -> io::Result<()> {
    imp::write(root, relative, bytes)
}

pub(crate) fn append(root: &Path, relative: &Path, bytes: &[u8]) -> io::Result<()> {
    imp::append(root, relative, bytes)
}

pub(crate) fn touch(root: &Path, relative: &Path) -> io::Result<()> {
    imp::touch(root, relative)
}

pub(crate) fn create_dir_all(root: &Path, relative: &Path) -> io::Result<()> {
    imp::create_dir_all(root, relative)
}

pub(crate) fn copy(root: &Path, source: &Path, destination: &Path) -> io::Result<()> {
    imp::copy(root, source, destination)
}

pub(crate) fn rename(root: &Path, source: &Path, destination: &Path) -> io::Result<()> {
    imp::rename(root, source, destination)
}

pub(crate) fn remove(root: &Path, relative: &Path) -> io::Result<()> {
    imp::remove(root, relative)
}

pub(crate) fn entry_kind(root: &Path, relative: &Path) -> io::Result<Option<EntryKind>> {
    imp::entry_kind(root, relative)
}

pub(crate) fn list(root: &Path, relative: &Path) -> io::Result<Vec<OsString>> {
    imp::list(root, relative)
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::Path;

    #[test]
    fn descriptor_relative_mutations_reject_symlink_components() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("project");
        let outside = temporary.path().join("outside");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();
        symlink(&outside, root.join("alias")).unwrap();

        assert!(super::write(&root, Path::new("alias/escaped.txt"), b"blocked").is_err());
        assert!(!outside.join("escaped.txt").exists());
    }

    #[test]
    fn descriptor_relative_recursive_remove_never_follows_symlinks() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path().join("project");
        let outside = temporary.path().join("outside");
        fs::create_dir_all(root.join("tree/child")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(root.join("tree/child/local.txt"), b"local").unwrap();
        fs::write(outside.join("retained.txt"), b"outside").unwrap();
        symlink(&outside, root.join("tree/escape")).unwrap();

        let error = super::remove(&root, Path::new("tree")).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(outside.join("retained.txt").is_file());
    }
}
