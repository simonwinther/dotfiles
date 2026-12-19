use crate::job::Cancellation;
use anyhow::{Context, Result, ensure};
use std::{
    ffi::{CStr, CString},
    fs::{self, File},
    io,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

/// One text/uri-list record, preserving the original Unix filename bytes.
pub fn file_uri(path: &Path) -> Vec<u8> {
    const HEX: &[u8] = b"0123456789ABCDEF";
    let mut uri = b"file://".to_vec();
    for &byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            uri.push(byte);
        } else {
            uri.extend_from_slice(&[b'%', HEX[(byte >> 4) as usize], HEX[(byte & 15) as usize]]);
        }
    }
    uri.extend_from_slice(b"\r\n");
    uri
}

pub struct TemporaryOutput {
    directory: PathBuf,
    pub path: PathBuf,
}

impl TemporaryOutput {
    pub fn new(parent: &Path, format: &str) -> Result<Self> {
        let template = parent.join(".desktop-transcode-XXXXXX");
        let mut bytes = CString::new(template.as_os_str().as_bytes())?.into_bytes_with_nul();
        // SAFETY: mkdtemp gets a writable, NUL-terminated template. It creates
        // an unpredictable private (0700) directory on the destination FS.
        let directory = unsafe {
            let pointer = libc::mkdtemp(bytes.as_mut_ptr().cast());
            if pointer.is_null() {
                return Err(io::Error::last_os_error())
                    .context("Could not create temporary output");
            }
            PathBuf::from(std::ffi::OsString::from_vec(
                CStr::from_ptr(pointer).to_bytes().to_vec(),
            ))
        };
        let path = directory.join(format!("output.{format}"));
        Ok(Self { directory, path })
    }

    pub fn publish(&self, destination: &Path, cancel: &Cancellation) -> Result<()> {
        let metadata = fs::symlink_metadata(&self.path).context("Encoder produced no output")?;
        ensure!(
            metadata.is_file() && metadata.len() > 0,
            "Encoder produced no complete file"
        );
        File::open(&self.path)?
            .sync_all()
            .context("Could not flush encoded output")?;
        let source = CString::new(self.path.as_os_str().as_bytes())?;
        let destination_c = CString::new(destination.as_os_str().as_bytes())?;
        cancel.check()?;
        // SAFETY: both paths are NUL-terminated and remain live during the
        // syscall. RENAME_NOREPLACE is one atomic move: existing files, links
        // (including dangling links), and directories are never replaced.
        let result = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                source.as_ptr(),
                libc::AT_FDCWD,
                destination_c.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if result != 0 {
            return Err(io::Error::last_os_error()).with_context(|| {
                format!(
                    "Could not publish output without replacing {}",
                    destination.display()
                )
            });
        }
        Ok(())
    }
}

impl Drop for TemporaryOutput {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.directory) {
            eprintln!("Could not clean up {}: {error}", self.directory.display());
        }
    }
}

#[test]
fn file_uri_escapes_delimiters_and_non_utf8_bytes() {
    let path = Path::new(std::ffi::OsStr::from_bytes(
        b"/tmp/a b/\xc3\xb8#?%23\n\xff-low.jpg",
    ));
    assert_eq!(
        file_uri(path),
        b"file:///tmp/a%20b/%C3%B8%23%3F%2523%0A%FF-low.jpg\r\n"
    );
}
