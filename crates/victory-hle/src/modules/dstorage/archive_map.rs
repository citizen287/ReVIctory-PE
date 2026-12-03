//! Compressed-source reads from the existing immutable HDD pack.
//!
//! GDK DirectStorage's overview identifies a kernel transition for every
//! small Win32 read as CPU overhead. The read-collision game trace recorded
//! 132,565 host reads; the packed file is already held read-only and warmed
//! by the HDD launcher. A mapping lets those reads copy the exact requested
//! bytes into owned decompression scratch without a Wine file call or a
//! read-ahead-slot lock. Its pages are file-backed and reclaimable, shared
//! with the launcher's mapping, not another private copy of the pack.
//!
//! `Files::read_at` copies into owned source scratch. With the separate
//! archive-borrow switch, `read_source` instead keeps an exact Read alive
//! through decompression, removing that scratch allocation, zero and copy.
//! Neither supplies raw reads into title pages whose protections may change.
//! Mapping failure keeps the existing reads.

use std::fs::File;
use std::os::windows::io::AsRawHandle;
use std::ops::{Deref, Range};
use std::sync::Arc;
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS,
    MapViewOfFile, PAGE_READONLY, UnmapViewOfFile,
};

pub(super) struct Mapped {
    at: MEMORY_MAPPED_VIEW_ADDRESS,
    len: usize,
    // Keep the same file open through unmapping, including after a rename.
    _file: File,
}

// SAFETY: an immutable view; readers only copy from checked slices
// into their own scratch. The archive's open handle denies file writers.
unsafe impl Send for Mapped {}
// SAFETY: as above; the view lives until its final owning store is dropped.
unsafe impl Sync for Mapped {}

impl Mapped {
    pub(super) fn open(file: &File) -> Option<Self> {
        let len = usize::try_from(file.metadata().ok()?.len()).ok()?;
        if len == 0 || len > isize::MAX as usize { return None; }
        let file = file.try_clone().ok()?;
        // SAFETY: the open immutable file backs the read-only mapping. Both
        // handles are owned here; the view survives closing the mapping handle.
        let at = unsafe {
            let mapping = CreateFileMappingW(file.as_raw_handle(), std::ptr::null(), PAGE_READONLY, 0, 0, std::ptr::null());
            if mapping.is_null() { return None; }
            let at = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, len);
            CloseHandle(mapping);
            at
        };
        if at.Value.is_null() { None } else { Some(Self { at, len, _file: file }) }
    }

    /// Full reads only: an invalid/truncated range falls back to file I/O.
    pub(super) fn read(&self, offset: u64, out: &mut [u8]) -> Option<usize> {
        let range = self.range(offset, out.len())?;
        // SAFETY: checked within the live immutable file view; `out` is
        // caller-owned scratch, never concurrently guarded title memory.
        let source = unsafe { std::slice::from_raw_parts(self.at.Value.cast::<u8>().add(range.start), out.len()) };
        out.copy_from_slice(source);
        Some(out.len())
    }

    fn range(&self, offset: u64, len: usize) -> Option<Range<usize>> {
        let at = usize::try_from(offset).ok()?;
        let end = at.checked_add(len)?;
        (end <= self.len).then_some(at..end)
    }

    /// An exact source slice, with its mapping and immutable file kept alive
    /// until decoding finishes, even if the original file object is released.
    pub(super) fn view(self: &Arc<Self>, offset: u64, len: usize) -> Option<Read> {
        let range = self.range(offset, len)?;
        Some(Read { map: self.clone(), range })
    }
}

pub(super) struct Read {
    map: Arc<Mapped>,
    range: Range<usize>,
}

impl Deref for Read {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        // SAFETY: view checked this range against the immutable file's size;
        // the owned Arc keeps its view and read-sharing handle alive. The
        // returned borrow cannot outlive this Read, including during unwind.
        unsafe { std::slice::from_raw_parts(self.map.at.Value.cast::<u8>().add(self.range.start), self.range.len()) }
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        // SAFETY: this owns the live view, with no readers left.
        unsafe { UnmapViewOfFile(self.at) };
    }
}
