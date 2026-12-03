//! Synthetic HDD fixtures: exact mapped bytes, raw-path separation, and
//! an alternating same-process measurement of the two source-read paths.

use super::*;
use std::os::windows::fs::OpenOptionsExt;

fn pattern(n: usize) -> Vec<u8> { (0..n).map(|i| (i * 7 + i / 251) as u8).collect() }

fn readonly(path: &std::path::Path) -> std::fs::File {
    std::fs::OpenOptions::new().read(true).share_mode(1).open(path).unwrap()
}

fn bound(source: &std::path::Path, packed: &std::path::Path, size: usize, mapped: bool) -> Files {
    let file = readonly(packed);
    let view = mapped.then(|| std::sync::Arc::new(archive_map::Mapped::open(&file).expect("fixture mapping")));
    let text = format!("VICTORY_ARCHIVE_CACHE\t1\t{size}\t0\nF\ttest.rpf\t{size}\t0\nR\ttest.rpf\t0\t{size}\t0\n");
    let store = std::sync::Arc::new(ArchiveStore { files: Files::new(file, Io::Handles),
        index: archive_cache::Index::parse(&text).unwrap(), mapped: view });
    let mut file = Files::new(readonly(source), Io::Handles);
    file.read_ahead = 64 << 10;
    file.shared_read_ahead = true;
    file.archive = Some(ArchiveBinding { store, name: "test.rpf".into() });
    file
}

#[test]
fn mapped_pack_preserves_concurrent_exact_bytes_edges_and_raw_file_reads() {
    let dir = tempfile::tempdir().unwrap();
    let packed = dir.path().join("packed");
    let source = dir.path().join("source");
    let plain = pattern(300_001);
    std::fs::write(&packed, &plain).unwrap();
    std::fs::write(&source, vec![0x42; plain.len()]).unwrap();
    let file = bound(&source, &packed, plain.len(), true);
    // A writer cannot invalidate the view while requests use it.
    assert!(std::fs::OpenOptions::new().write(true).open(&packed).is_err());
    let before = MAPPED_READS.load(Ordering::Relaxed);
    std::thread::scope(|threads| {
        for worker in 0..8 {
            let (file, plain) = (&file, &plain);
            threads.spawn(move || {
                for i in 0..128usize {
                    let len = 1 + (i * 8191 + worker * 17) % 65536;
                    let at = (i * 3571 + worker * 2477) % (plain.len() - len + 1);
                    let mut out = vec![0; len];
                    assert_eq!(file.read_at(&mut out, at as u64).unwrap(), len);
                    assert_eq!(out, plain[at..at + len]);
                }
            });
        }
    });
    assert_eq!(MAPPED_READS.load(Ordering::Relaxed) - before, 8 * 128);
    let map = file.archive.as_ref().unwrap().store.mapped.as_ref().unwrap();
    let mut edge = [0; 1];
    assert_eq!(map.read(300_000, &mut edge), Some(1));
    assert_eq!(edge[0], plain[300_000]);
    for (at, len) in [(300_001, 1), (u64::MAX, 1), (300_000, 2)] {
        let mut untouched = vec![0xa5; len];
        assert_eq!(map.read(at, &mut untouched), None);
        assert!(untouched.iter().all(|&b| b == 0xa5));
    }
    assert_eq!(map.read(300_001, &mut []), Some(0));
    // Raw destinations retain ReadFile, even when the pack is mapped.
    let mapped_before = MAPPED_READS.load(Ordering::Relaxed);
    let calls_before = HOST_READS.load(Ordering::Relaxed);
    let mut out = [0; 4096];
    assert_eq!(file.read_uncached(&mut out, 123).unwrap(), out.len());
    assert_eq!(out, plain[123..123 + out.len()]);
    assert_eq!(MAPPED_READS.load(Ordering::Relaxed), mapped_before);
    assert_eq!(HOST_READS.load(Ordering::Relaxed), calls_before + 1);
    println!("mapped source hardware path executed: 1024 concurrent full-payload reads; raw path used file I/O");
}

#[test]
fn mapped_pack_keeps_zlib_payload_and_raw_request_routing() {
    let dir = tempfile::tempdir().unwrap();
    let packed = dir.path().join("packed");
    let source = dir.path().join("source");
    let plain = pattern(300_001);
    let mut compressed = vec![0; zlib_rs::compress_bound(plain.len())];
    let (bytes, rc) = zlib_rs::compress_slice(&mut compressed, &plain, zlib_rs::DeflateConfig::new(6));
    assert_eq!(rc, zlib_rs::ReturnCode::Ok);
    std::fs::write(&packed, &*bytes).unwrap();
    std::fs::write(&source, vec![0x42; bytes.len()]).unwrap();
    let instance = Instance { base: Object::new("dstorage", &FILE_VTABLE), refs: AtomicU32::new(1),
        state: File { files: bound(&source, &packed, bytes.len(), true), name: "synthetic".into(), path: Vec::new() } };
    let mut request = Request { options: ZLIB, destination: std::ptr::null_mut(), page_offset: 0,
        destination_size: plain.len() as u32, source: (&raw const instance).cast(), offset: 0,
        source_size: bytes.len() as u32, intermediate_size: 0, tag: 0, name: std::ptr::null() };
    let before = MAPPED_READS.load(Ordering::Relaxed);
    let mut scratch = vec![0; bytes.len()];
    read_into(&request, &mut scratch).unwrap();
    let mut out = vec![0; plain.len()];
    assert_eq!(inflate(&scratch, &mut out), Ok(plain.len()));
    assert_eq!(out, plain);
    assert_eq!(MAPPED_READS.load(Ordering::Relaxed), before + 1);
    request.options = 0;
    read_into(&request, &mut scratch).unwrap();
    assert_eq!(scratch, bytes);
    assert_eq!(MAPPED_READS.load(Ordering::Relaxed), before + 1, "raw requests never memcpy from the map");
}

#[test]
fn empty_mapping_fails_cleanly_and_pack_misses_keep_original_reads() {
    let dir = tempfile::tempdir().unwrap();
    let packed = dir.path().join("packed");
    let source = dir.path().join("source");
    std::fs::write(&packed, []).unwrap();
    assert!(archive_map::Mapped::open(&readonly(&packed)).is_none());
    std::fs::write(&packed, pattern(4096)).unwrap();
    std::fs::write(&source, vec![0x42; 8192]).unwrap();
    let file = bound(&source, &packed, 4096, true);
    let before = MAPPED_READS.load(Ordering::Relaxed);
    let mut out = [0; 100];
    assert_eq!(file.read_at(&mut out, 5000).unwrap(), out.len());
    assert_eq!(out, [0x42; 100]);
    assert_eq!(MAPPED_READS.load(Ordering::Relaxed), before);
}

fn instance(files: Files) -> Instance<File> {
    Instance { base: Object::new("dstorage", &FILE_VTABLE), refs: AtomicU32::new(1),
        state: File { files, name: "synthetic".into(), path: Vec::new() } }
}

fn source_request(file: &Instance<File>, options: u64, offset: u64, len: usize) -> Request {
    Request { options, destination: std::ptr::null_mut(), page_offset: 0,
        destination_size: 0, source: std::ptr::from_ref(file).cast(), offset,
        source_size: len as u32, intermediate_size: 0, tag: 0, name: std::ptr::null() }
}

#[test]
fn borrowed_pack_keeps_exact_bytes_and_file_alive_after_source_object_release() {
    let dir = tempfile::tempdir().unwrap();
    let packed = dir.path().join("packed");
    let source = dir.path().join("source");
    let plain = pattern(300_001);
    let mut compressed = vec![0; zlib_rs::compress_bound(plain.len())];
    let (bytes, rc) = zlib_rs::compress_slice(&mut compressed, &plain, zlib_rs::DeflateConfig::new(6));
    assert_eq!(rc, zlib_rs::ReturnCode::Ok);
    std::fs::write(&packed, &*bytes).unwrap();
    std::fs::write(&source, vec![0x42; bytes.len()]).unwrap();
    let (held, weak) = {
        let file = instance(bound(&source, &packed, bytes.len(), true));
        let weak = std::sync::Arc::downgrade(file.state.files.archive.as_ref().unwrap().store.mapped.as_ref().unwrap());
        let held = read_source_with(&source_request(&file, ZLIB, 0, bytes.len()), true).unwrap();
        assert!(matches!(held, Held::Mapped(_)), "no source scratch on a mapped hit");
        assert_eq!(&*held, bytes);
        (held, weak)
    };
    assert!(weak.upgrade().is_some(), "the source object has gone, its view must stay");
    assert!(std::fs::OpenOptions::new().write(true).open(&packed).is_err());
    let mut out = vec![0; plain.len()];
    assert_eq!(inflate(&held, &mut out), Ok(plain.len()));
    assert_eq!(out, plain);
    drop(held);
    assert!(weak.upgrade().is_none(), "last decode released its mapping and file");
    assert!(std::fs::OpenOptions::new().write(true).open(&packed).is_ok());
    println!("borrowed source lifetime path executed: no scratch; file kept through decode and released afterward");
}

#[test]
fn borrowed_source_preserves_raw_memory_unmapped_and_cache_gap_routes() {
    let dir = tempfile::tempdir().unwrap();
    let packed = dir.path().join("packed");
    let source = dir.path().join("source");
    let plain = pattern(4096);
    std::fs::write(&packed, &plain).unwrap();
    std::fs::write(&source, vec![0x42; 8192]).unwrap();
    for mapped in [false, true] {
        let file = instance(bound(&source, &packed, plain.len(), mapped));
        for options in [ZLIB, 7 << 1, ZLIB | 7 << 1] {
            for borrow in [false, true] {
                for i in 0..128usize {
                    let at = i * 23 % 3000;
                    let len = 1 + i * 7 % (plain.len() - at);
                    let held = read_source_with(&source_request(&file, options, at as u64, len), borrow).unwrap();
                    assert_eq!(matches!(held, Held::Mapped(_)), mapped && borrow);
                    assert_eq!(&*held, &plain[at..at + len]);
                }
            }
        }
        let raw = read_source_with(&source_request(&file, 0, 123, 512), true).unwrap();
        assert!(matches!(raw, Held::Scratch(_)));
        assert_eq!(&*raw, &plain[123..635]);
        let gap = read_source_with(&source_request(&file, ZLIB, 5000, 100), true).unwrap();
        assert!(matches!(gap, Held::Scratch(_)));
        assert_eq!(&*gap, &[0x42; 100]);
        assert!(matches!(read_source_with(&source_request(&file, ZLIB, 9000, 100), true), Err(END_OF_FILE)));
        let mut memory = source_request(&file, ZLIB | MEMORY_SOURCE, 0, plain.len());
        memory.source = plain.as_ptr().cast();
        let held = read_source_with(&memory, true).unwrap();
        assert!(matches!(held, Held::Borrowed(_)));
        assert_eq!(held.as_ptr(), plain.as_ptr());
        assert_eq!(&*held, &plain);
    }
}

#[test]
fn mapped_views_check_every_range_without_copying_or_extending_lifetime_implicitly() {
    let dir = tempfile::tempdir().unwrap();
    let packed = dir.path().join("packed");
    let bytes = pattern(1025);
    std::fs::write(&packed, &bytes).unwrap();
    let file = readonly(&packed);
    let map = std::sync::Arc::new(archive_map::Mapped::open(&file).unwrap());
    for at in 0..1100usize {
        for len in [0, 1, 2, 31, 64, 1024, usize::MAX] {
            let view = map.view(at as u64, len);
            let expected = at.checked_add(len).filter(|&end| end <= bytes.len());
            assert_eq!(view.is_some(), expected.is_some());
            if let Some(end) = expected {
                let view = view.unwrap();
                assert_eq!(&*view, &bytes[at..end]);
                let mut copy = vec![0; len];
                assert_eq!(map.read(at as u64, &mut copy), Some(len));
                assert_eq!(&*view, copy);
            }
        }
    }
    assert!(map.view(u64::MAX, 1).is_none());
    assert_eq!(std::sync::Arc::strong_count(&map), 1, "all temporary views released");
}

#[test]
#[ignore = "same-process source acquisition plus zlib measurement, no title"]
fn borrowed_pack_decode_bench() {
    const LOOPS: usize = 512;
    for size in [64 << 10, 256 << 10] {
        let dir = tempfile::tempdir().unwrap();
        let packed = dir.path().join("packed");
        let source = dir.path().join("source");
        // Roughly three-to-one compression, instead of an almost constant
        // input which would make compressed source copies unrealistically tiny.
        let mut plain = Vec::with_capacity(size);
        let mut rng = 17u32;
        while plain.len() < size {
            let block: Vec<u8> = (0..512).map(|_| { rng ^= rng << 13; rng ^= rng >> 17; rng ^= rng << 5; rng as u8 }).collect();
            for _ in 0..3 { plain.extend_from_slice(&block); }
        }
        plain.truncate(size);
        let mut compressed = vec![0; zlib_rs::compress_bound(size)];
        let (bytes, rc) = zlib_rs::compress_slice(&mut compressed, &plain, zlib_rs::DeflateConfig::new(6));
        assert_eq!(rc, zlib_rs::ReturnCode::Ok);
        std::fs::write(&packed, &*bytes).unwrap();
        std::fs::write(&source, &*bytes).unwrap();
        for round in 0..6 {
            for borrow in if round % 2 == 0 { [false, true] } else { [true, false] } {
                let began = std::time::Instant::now();
                let checksum = std::thread::scope(|threads| {
                    let jobs: Vec<_> = (0..8).map(|_| {
                        let (packed, source, plain, bytes) = (&packed, &source, &plain, &*bytes);
                        threads.spawn(move || {
                            let file = instance(bound(source, packed, bytes.len(), true));
                            let request = source_request(&file, ZLIB, 0, bytes.len());
                            let mut out = vec![0; plain.len()];
                            let mut checksum = 0u64;
                            for i in 0..LOOPS {
                                let held = read_source_with(&request, borrow).unwrap();
                                assert_eq!(matches!(held, Held::Mapped(_)), borrow);
                                assert_eq!(inflate(&held, &mut out), Ok(plain.len()));
                                checksum += u64::from(std::hint::black_box(out[i % out.len()]));
                            }
                            assert_eq!(out, *plain);
                            checksum
                        })
                    }).collect();
                    jobs.into_iter().map(|t| t.join().unwrap()).sum::<u64>()
                });
                println!("borrowed decode bench size={size} packed={} round={round} borrowed={borrow} decodes={} us={} checksum={checksum}",
                    bytes.len(), 8 * LOOPS, began.elapsed().as_micros());
            }
        }
    }
}

#[test]
#[ignore = "same-process synthetic HDD source-read measurement, no title"]
fn mapped_pack_source_read_bench() {
    const SIZE: usize = 32 << 20;
    const READS: usize = 32768;
    let dir = tempfile::tempdir().unwrap();
    let packed = dir.path().join("packed");
    let source = dir.path().join("source");
    let plain = pattern(SIZE);
    std::fs::write(&packed, &plain).unwrap();
    std::fs::write(&source, &plain).unwrap();
    let direct = bound(&source, &packed, SIZE, false);
    let mapped = bound(&source, &packed, SIZE, true);
    // Match the launcher's warm-file condition before measuring either path.
    let mut warm = vec![0; SIZE];
    assert_eq!(mapped.read_at(&mut warm, 0).unwrap(), SIZE);
    assert_eq!(warm, plain);
    drop(warm);
    for len in [1024usize, 16384, 65536] {
        for round in 0..6 {
            for is_map in if round % 2 == 0 { [false, true] } else { [true, false] } {
                let file = if is_map { &mapped } else { &direct };
                let start = std::time::Instant::now();
                let hash = std::thread::scope(|threads| {
                    let jobs: Vec<_> = (0..8).map(|worker| threads.spawn(move || {
                        let mut out = vec![0; len];
                        let mut sum = 0u64;
                        for i in 0..READS {
                            let at = (i * 17191 + worker * 2387) % (SIZE - len);
                            assert_eq!(file.read_at(&mut out, at as u64).unwrap(), len);
                            sum += u64::from(std::hint::black_box(out[i % len]));
                        }
                        sum
                    })).collect();
                    jobs.into_iter().map(|t| t.join().unwrap()).sum::<u64>()
                });
                println!("archive source bench len={len} round={round} mapped={is_map} reads={} us={} checksum={hash}",
                    READS * 8, start.elapsed().as_micros());
            }
        }
    }
}
