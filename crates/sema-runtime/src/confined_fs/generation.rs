//! Generation-checked source publication. A displaced inode is retained so an
//! editor holding its old descriptor cannot lose later writes. Publication never
//! replaces an entry another writer created after capture.
use super::imp::{
    open_directory_at, open_file_at, parent_from, require_regular, root_directory, Parent,
};
use std::ffi::CString;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

fn identity(file: &File) -> io::Result<(u64, u64)> {
    let m = file.metadata()?;
    Ok((m.dev(), m.ino()))
}
fn conflict(message: impl Into<String>) -> io::Error {
    io::Error::other(message.into())
}
fn contents(file: &mut File) -> io::Result<Vec<u8>> {
    require_regular(file)?;
    let limit = crate::loader::LOADER_MAX_SOURCE_BYTES;
    if file.metadata()?.len() > limit {
        return Err(conflict("source grew beyond the source limit"));
    }
    file.seek(SeekFrom::Start(0))?;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(conflict("source grew during validation"));
    }
    Ok(bytes)
}
fn rename_exclusive(from: &Parent, to: &Parent) -> io::Result<()> {
    // SAFETY: all descriptors are live owned directory handles and both names
    // are NUL terminated. Neither syscall replaces an existing destination.
    #[cfg(target_os = "macos")]
    let result = unsafe {
        libc::renameatx_np(
            from.directory.as_raw_fd(),
            from.leaf.as_ptr(),
            to.directory.as_raw_fd(),
            to.leaf.as_ptr(),
            libc::RENAME_EXCL,
        )
    };
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::renameat2(
            from.directory.as_raw_fd(),
            from.leaf.as_ptr(),
            to.directory.as_raw_fd(),
            to.leaf.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if matches!(
        error.raw_os_error(),
        Some(libc::ENOSYS | libc::EOPNOTSUPP | libc::EXDEV | libc::EINVAL)
    ) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "filesystem cannot provide confined exclusive source publication",
        ));
    }
    Err(error)
}
fn current_parent(
    root: &Path,
    relative: &Path,
    root_id: (u64, u64),
    parent_id: (u64, u64),
) -> bool {
    (|| -> io::Result<bool> {
        let current = root_directory(root)?;
        if identity(&current)? != root_id {
            return Ok(false);
        }
        Ok(identity(&parent_from(current, relative, false)?.directory)? == parent_id)
    })()
    .unwrap_or(false)
}
fn preserve_metadata(source: &File, target: &File) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        // SECURITY copies ownership, mode and ACL; XATTR also retains source
        // labels. DATA is deliberately absent: the replacement bytes stay put.
        let result = unsafe {
            libc::fcopyfile(
                source.as_raw_fd(),
                target.as_raw_fd(),
                std::ptr::null_mut(),
                libc::COPYFILE_METADATA,
            )
        };
        if result != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    #[cfg(target_os = "linux")]
    {
        // Fail closed on metadata this operation does not promise to reproduce.
        let attributes = unsafe { libc::flistxattr(source.as_raw_fd(), std::ptr::null_mut(), 0) };
        if attributes < 0 {
            return Err(io::Error::last_os_error());
        }
        if attributes != 0 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "source ACL/xattrs require a metadata-preserving editor fix on this platform",
            ));
        }
        let metadata = source.metadata()?;
        if unsafe { libc::fchown(target.as_raw_fd(), metadata.uid(), metadata.gid()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        target.set_permissions(metadata.permissions())?;
    }
    Ok(())
}
fn private_directory(parent: &File, name: &std::ffi::CStr) -> io::Result<File> {
    let result = unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) };
    if result != 0 && io::Error::last_os_error().kind() != io::ErrorKind::AlreadyExists {
        return Err(io::Error::last_os_error());
    }
    let directory = open_directory_at(parent.as_raw_fd(), name, false)?;
    let metadata = directory.metadata()?;
    if metadata.uid() != unsafe { libc::geteuid() } || metadata.mode() & 0o077 != 0 {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied,"source recovery requires an owner-only .sema directory; existing permissions were not changed"));
    }
    Ok(directory)
}

pub(crate) fn replace_checked(
    root: &Path,
    relative: &Path,
    expected: &[u8],
    replacement: &[u8],
    root_id: (u64, u64),
    source_id: (u64, u64),
    mut phase: impl FnMut(&str),
) -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let anchor = root_directory(root)?;
    if identity(&anchor)? != root_id {
        return Err(conflict("project root changed before source publication"));
    }
    let source = parent_from(anchor.try_clone()?, relative, false)?;
    let parent_id = identity(&source.directory)?;
    let mut opened = open_file_at(&source, libc::O_RDONLY | libc::O_NONBLOCK, 0)?;
    if identity(&opened)? != source_id || contents(&mut opened)? != expected {
        return Err(conflict("source changed before source publication"));
    }
    if parent_id.0 != root_id.0 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "cross-filesystem source fixes are not supported",
        ));
    }
    let sema = private_directory(&anchor, c".sema")?;
    let recovery_root = private_directory(&sema, c"lint-recovery")?;
    if identity(&recovery_root)?.0 != root_id.0 {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "recovery storage must share the source filesystem",
        ));
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let mut recovery = None;
    for _ in 0..16 {
        let name = format!(
            "{}-{nonce}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let c_name = CString::new(name.as_bytes()).map_err(io::Error::other)?;
        let result = unsafe { libc::mkdirat(recovery_root.as_raw_fd(), c_name.as_ptr(), 0o700) };
        if result == 0 {
            recovery = Some((
                name,
                open_directory_at(recovery_root.as_raw_fd(), &c_name, false)?,
            ));
            break;
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::AlreadyExists {
            return Err(error);
        }
    }
    let (name, directory) =
        recovery.ok_or_else(|| conflict("cannot reserve a private source recovery directory"))?;
    let saved = Parent {
        directory: directory.try_clone()?,
        leaf: c"original.sema".to_owned(),
    };
    let staged = Parent {
        directory: directory.try_clone()?,
        leaf: c"replacement.sema".to_owned(),
    };
    let recovery = Path::new(".sema/lint-recovery")
        .join(name)
        .join("original.sema");
    let mut staged_file =
        open_file_at(&staged, libc::O_RDWR | libc::O_CREAT | libc::O_EXCL, 0o600)?;
    staged_file.write_all(replacement)?;
    staged_file.sync_all()?;
    let mut captured = false;
    let mut published = false;
    let transaction = (|| -> io::Result<()> {
        phase("before_capture");
        if !current_parent(root, relative, root_id, parent_id) {
            return Err(conflict("source parent changed before capture"));
        }
        rename_exclusive(&source, &saved)?;
        captured = true;
        phase("after_capture");
        let mut original = open_file_at(&saved, libc::O_RDONLY | libc::O_NONBLOCK, 0)?;
        if identity(&original)? != source_id || contents(&mut original)? != expected {
            return Err(conflict("captured source generation changed"));
        }
        preserve_metadata(&original, &staged_file)?;
        staged_file.sync_all()?;
        phase("before_publish");
        if !current_parent(root, relative, root_id, parent_id) {
            return Err(conflict("source parent changed during publication"));
        }
        if contents(&mut original)? != expected {
            return Err(conflict("captured source changed before publication"));
        }
        rename_exclusive(&staged, &source)?;
        published = true;
        phase("after_publish");
        if !current_parent(root, relative, root_id, parent_id) {
            return Err(conflict("source parent changed after publication"));
        }
        let mut current = open_file_at(&source, libc::O_RDONLY | libc::O_NONBLOCK, 0)?;
        if identity(&current)? != identity(&staged_file)? || contents(&mut current)? != replacement
        {
            return Err(conflict("published source changed during readback"));
        }
        Ok(())
    })();
    if let Err(error) = transaction {
        // Restore only into an absent name in the same admitted parent. Never
        // roll back over an editor's newly created primary file.
        let restored = captured
            && !published
            && current_parent(root, relative, root_id, parent_id)
            && rename_exclusive(&saved, &source).is_ok();
        if !published {
            // The staging entry was created exclusively in our private directory.
            unsafe { libc::unlinkat(staged.directory.as_raw_fd(), staged.leaf.as_ptr(), 0) };
        }
        let disposition = if restored {
            "captured source restored without replacing another entry".to_string()
        } else if captured {
            format!(
                "captured source retained at {}",
                root.join(&recovery).display()
            )
        } else {
            "original source was not moved".to_string()
        };
        return Err(io::Error::new(
            error.kind(),
            format!("{error}; {disposition}"),
        ));
    }
    // Deliberately retain the original inode, even after successful readback:
    // an old editor descriptor may write to it after this operation returns.
    Ok(recovery)
}
