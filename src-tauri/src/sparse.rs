//! Sparse files: files whose unwritten parts take no room on the drive. A microVM sandbox's disk is
//! one (sandbox/microvm), and copying one, for a snapshot or when the data folder moves, keeps its
//! holes, so a 16 GB disk with 1 GB written stays 1 GB.

use std::{fs, io, path::Path};

/// Whether a file is sparse, from its metadata.
pub fn is_sparse(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_SPARSE_FILE: u32 = 0x200;
        meta.file_attributes() & FILE_ATTRIBUTE_SPARSE_FILE != 0
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        false
    }
}

#[cfg(windows)]
mod ntfs {
    use std::{fs, io, os::windows::io::AsRawHandle};

    use windows_sys::Win32::{Foundation::HANDLE, System::IO::DeviceIoControl};

    const FSCTL_SET_SPARSE: u32 = 0x0009_00c4;
    const FSCTL_QUERY_ALLOCATED_RANGES: u32 = 0x0009_40cf;
    const ERROR_MORE_DATA: i32 = 234;

    #[repr(C)]
    #[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
    pub struct Range {
        pub offset: i64,
        pub length: i64,
    }

    pub fn set_sparse(file: &fs::File) -> io::Result<()> {
        let mut returned = 0u32;
        // SAFETY: no buffers; the handle is valid for the call.
        let ok = unsafe {
            DeviceIoControl(file.as_raw_handle() as HANDLE, FSCTL_SET_SPARSE, std::ptr::null(), 0, std::ptr::null_mut(), 0, &mut returned, std::ptr::null_mut())
        };
        if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
    }

    /// The parts of a file that hold data, in order.
    pub fn allocated(file: &fs::File) -> io::Result<Vec<Range>> {
        let length = file.metadata()?.len() as i64;
        let mut ranges = Vec::new();
        let mut from = 0i64;
        while from < length {
            let query = Range { offset: from, length: length - from };
            let mut out = [Range::default(); 256];
            let mut returned = 0u32;
            // SAFETY: the buffers are the sizes the call is told they are.
            let ok = unsafe {
                DeviceIoControl(
                    file.as_raw_handle() as HANDLE,
                    FSCTL_QUERY_ALLOCATED_RANGES,
                    (&raw const query).cast(),
                    size_of::<Range>() as u32,
                    out.as_mut_ptr().cast(),
                    size_of_val(&out) as u32,
                    &mut returned,
                    std::ptr::null_mut(),
                )
            };
            let more = ok == 0 && io::Error::last_os_error().raw_os_error() == Some(ERROR_MORE_DATA);
            if ok == 0 && !more {
                return Err(io::Error::last_os_error());
            }
            let count = returned as usize / size_of::<Range>();
            ranges.extend_from_slice(&out[..count]);
            match (more, out[..count].last()) {
                (true, Some(last)) => from = last.offset + last.length,
                _ => break,
            }
        }
        Ok(ranges)
    }
}

/// Makes an empty sparse file of `length` bytes.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn create(path: &Path, length: u64) -> io::Result<()> {
    let file = fs::File::create(path)?;
    #[cfg(windows)]
    ntfs::set_sparse(&file)?;
    file.set_len(length)
}

/// Copies a file's data and keeps its holes, checking `stop` between chunks and passing the bytes
/// copied so far to `progress`. Stopping returns an `Interrupted` error and leaves the partial copy
/// for the caller to remove. Returns the bytes copied.
pub fn copy(from: &Path, to: &Path, stop: &dyn Fn() -> bool, progress: &mut dyn FnMut(u64)) -> io::Result<u64> {
    use std::io::{Read, Seek, SeekFrom, Write};
    let mut source = fs::File::open(from)?;
    let length = source.metadata()?.len();
    #[cfg(windows)]
    let ranges: Vec<(u64, u64)> =
        ntfs::allocated(&source).map(|r| r.iter().map(|r| (r.offset as u64, r.length as u64)).collect()).unwrap_or_else(|_| vec![(0, length)]);
    #[cfg(not(windows))]
    let ranges = vec![(0u64, length)];
    let mut dest = fs::File::create(to)?;
    #[cfg(windows)]
    let _ = ntfs::set_sparse(&dest);
    dest.set_len(length)?;
    let mut copied = 0u64;
    let mut buf = vec![0u8; 1 << 20];
    for (offset, length) in ranges {
        source.seek(SeekFrom::Start(offset))?;
        dest.seek(SeekFrom::Start(offset))?;
        let mut left = length;
        while left > 0 {
            if stop() {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
            }
            let take = left.min(buf.len() as u64) as usize;
            let n = source.read(&mut buf[..take])?;
            if n == 0 {
                break;
            }
            dest.write_all(&buf[..n])?;
            left -= n as u64;
            copied += n as u64;
            progress(copied);
        }
    }
    dest.sync_all()?;
    Ok(copied)
}

/// The bytes a file takes on its drive: what a sparse file holds, or its length.
pub fn used_bytes(path: &Path) -> Option<u64> {
    let meta = fs::metadata(path).ok()?;
    #[cfg(windows)]
    if is_sparse(&meta) {
        let file = fs::File::open(path).ok()?;
        return ntfs::allocated(&file).ok().map(|ranges| ranges.iter().map(|r| r.length as u64).sum());
    }
    Some(meta.len())
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Seek, SeekFrom, Write};

    use super::*;

    #[test]
    fn a_copy_keeps_the_holes_and_the_data() {
        let dir = std::env::temp_dir().join(format!("quayside-sparse-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (from, to) = (dir.join("disk.ext4"), dir.join("copy.ext4"));
        create(&from, 64 << 20).unwrap();
        {
            let mut f = fs::OpenOptions::new().write(true).open(&from).unwrap();
            f.seek(SeekFrom::Start(32 << 20)).unwrap();
            f.write_all(b"superblock").unwrap();
        }
        let mut seen = 0;
        let copied = copy(&from, &to, &|| false, &mut |n| seen = n).unwrap();
        assert_eq!(fs::metadata(&to).unwrap().len(), 64 << 20, "the copy is as long as the disk");
        let mut back = vec![0u8; 10];
        let mut f = fs::File::open(&to).unwrap();
        f.seek(SeekFrom::Start(32 << 20)).unwrap();
        f.read_exact(&mut back).unwrap();
        assert_eq!(&back, b"superblock");
        assert_eq!(seen, copied);
        if cfg!(windows) {
            assert!(is_sparse(&fs::metadata(&to).unwrap()));
            assert!(copied < 8 << 20, "only the written part is copied: {copied}");
            assert!(used_bytes(&to).unwrap() < 8 << 20);
        }
        let stopped = copy(&from, &dir.join("stopped.ext4"), &|| true, &mut |_| {});
        assert!(stopped.is_err_and(|e| e.kind() == io::ErrorKind::Interrupted));
        let _ = fs::remove_dir_all(&dir);
    }
}
