//! Synthetic Windows client for Wine's memory-view server paths.
//! Map one private file at many addresses, verify alias bytes, query names
//! at interior addresses, then unmap alternating views. No title data.
//! Build outside the source tree with scripts/build-wineserver-client-linux.sh.
use std::{ffi::c_void, os::windows::io::AsRawHandle, time::Instant};
type Handle = *mut c_void;
#[link(name="kernel32")]
unsafe extern "system" {
    fn CreateFileMappingW(file: Handle, attr: *const c_void, protect: u32, hi: u32, lo: u32, name: *const u16) -> Handle;
    fn MapViewOfFile(mapping: Handle, access: u32, hi: u32, lo: u32, bytes: usize) -> *mut c_void;
    fn UnmapViewOfFile(address: *const c_void) -> i32;
    fn CloseHandle(handle: Handle) -> i32;
    fn GetCurrentProcess() -> Handle;
    fn K32GetMappedFileNameW(process: Handle, address: *const c_void, name: *mut u16, size: u32) -> u32;
    fn GetLastError() -> u32;
}
fn main() {
    let path = std::env::args().nth(1).expect("synthetic backing-file path");
    let count: usize = std::env::args().nth(2).unwrap_or_else(|| "20000".into()).parse().unwrap();
    assert!((1..=100_000).contains(&count), "view count must be 1..=100000");
    let leaf = std::path::Path::new(&path).file_name().unwrap().to_string_lossy().to_lowercase();
    let file = std::fs::OpenOptions::new().create_new(true).read(true).write(true).open(&path).unwrap();
    file.set_len(65536).unwrap();
    // SAFETY: one private file mapping; every view stays live until all
    // queries complete, and every handle is released exactly once.
    unsafe {
        let mapping = CreateFileMappingW(file.as_raw_handle(), std::ptr::null(), 4, 0, 65536, std::ptr::null());
        assert!(!mapping.is_null(), "mapping error {}", GetLastError());
        let start = Instant::now();
        let mut views = Vec::with_capacity(count);
        for _ in 0..count {
            let view = MapViewOfFile(mapping, 2, 0, 0, 65536);
            assert!(!view.is_null(), "view error {}", GetLastError());
            views.push(view);
        }
        let map_ms = start.elapsed().as_secs_f64() * 1000.;
        views[0].cast::<u8>().add(17).write_volatile(0xa5);
        for &view in &views { assert_eq!(view.cast::<u8>().add(17).read_volatile(), 0xa5); }
        let mut name = [0u16; 1024];
        let start = Instant::now();
        for i in 0..5000usize {
            let at = views[(i * 7919) % count].cast::<u8>().add(17);
            let n = K32GetMappedFileNameW(GetCurrentProcess(), at.cast(), name.as_mut_ptr(), name.len() as u32);
            assert!(n > 0 && n < name.len() as u32, "name query error {}", GetLastError());
            assert!(String::from_utf16_lossy(&name[..n as usize]).to_lowercase().ends_with(&leaf));
        }
        let query_ms = start.elapsed().as_secs_f64() * 1000.;
        let start = Instant::now();
        // Alternating removal exercises holes and tree deletion.
        for parity in 0..2 { for i in (parity..count).step_by(2) { assert_ne!(UnmapViewOfFile(views[i]), 0); } }
        let unmap_ms = start.elapsed().as_secs_f64() * 1000.;
        assert_ne!(CloseHandle(mapping), 0);
        println!("PASS views={count} map_ms={map_ms:.3} query5000_ms={query_ms:.3} unmap_ms={unmap_ms:.3}");
    }
    drop(file);
    std::fs::remove_file(path).unwrap();
}
