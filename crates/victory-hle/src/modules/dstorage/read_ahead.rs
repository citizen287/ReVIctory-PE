//! Bounded windows for nearby archive reads on a rotating disk. Legacy
//! mode keeps one per worker; opt-in shared mode reuses blocks across workers.
//! File identities are monotonic: closing and reopening a handle cannot
//! reuse bytes belonging to an earlier file. Only read-only, write-denying
//! DirectStorage handles use this; direct/unbuffered reads bypass it.

#[derive(Default)]
pub(super) struct Window {
    file: u64,
    offset: u64,
    bytes: Vec<u8>,
}

impl Window {
    fn cached(&self, file: u64, offset: u64, out: &mut [u8]) -> Option<usize> {
        if self.file != file || offset < self.offset { return None; }
        let start = offset - self.offset;
        if start >= self.bytes.len() as u64 { return None; }
        let start = start as usize;
        let n = out.len().min(self.bytes.len() - start);
        out[..n].copy_from_slice(&self.bytes[start..start + n]);
        Some(n)
    }

    pub(super) fn read(
        &mut self,
        file: u64,
        offset: u64,
        out: &mut [u8],
        width: usize,
        read: impl FnMut(&mut [u8], u64) -> std::io::Result<usize>,
    ) -> std::io::Result<usize> {
        self.read_from(file, offset, offset, out, width, read)
    }

    fn read_from(
        &mut self, file: u64, offset: u64, fill_offset: u64, out: &mut [u8],
        width: usize, mut read: impl FnMut(&mut [u8], u64) -> std::io::Result<usize>,
    ) -> std::io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        if let Some(n) = self.cached(file, offset, out) { return Ok(n); }
        if width == 0 || out.len() >= width {
            return read(out, offset);
        }
        // The worker-local mode starts exactly at the requested offset.
        // Shared mode aligns fills so different workers reuse the block.
        // EOF is never cached beyond the bytes the host actually returned.
        self.bytes.clear();
        self.bytes.resize(width, 0);
        self.file = file;
        self.offset = fill_offset;
        match read(&mut self.bytes, fill_offset) {
            Ok(n) => {
                self.bytes.truncate(n);
                let start = (offset - fill_offset) as usize;
                if start >= n {
                    // A legal short host read can stop before the requested
                    // bytes. It is not evidence that the request is at EOF.
                    self.bytes.clear();
                    return read(out, offset);
                }
                let n = out.len().min(n - start);
                out[..n].copy_from_slice(&self.bytes[start..start + n]);
                Ok(n)
            }
            Err(_) => {
                // Speculative bytes can cross a boundary the original
                // request did not. Retry exactly that original request.
                self.bytes.clear();
                read(out, offset)
            }
        }
    }
}

/// The smallest cover of this request and nearby submitted source ranges.
/// A request crossing the block or address limit is read exactly. The
/// caller filters file identity, priority and submission state; empty or
/// overflowing candidates cannot enlarge the cover.
pub(super) fn pending_span(
    offset: u64, len: usize, width: usize,
    nearby: impl IntoIterator<Item = (u64, u64)>,
) -> Option<(u64, usize)> {
    if width == 0 || len == 0 || len >= width { return None; }
    let end = offset.checked_add(len as u64)?;
    let block = offset / width as u64 * width as u64;
    let limit = block.checked_add(width as u64)?;
    if end > limit { return None; }
    let (mut first, mut last) = (offset, end);
    for (at, len) in nearby {
        if len == 0 { continue; }
        if let Some(end) = at.checked_add(len)
            && at >= block && end <= limit
        {
            first = first.min(at);
            last = last.max(end);
        }
    }
    (first < offset || last > end).then_some((first, (last - first) as usize))
}

/// Fixed-size shared cache: nearby worker reads of an archive block use
/// one fill, including concurrent misses. Locks cover only one of 64 slots;
/// no global lock is held during I/O. Collisions replace a slot, so memory
/// stays bounded even as files close and new identities arrive. Large reads
/// bypass the cache; only immutable, writer-denying handles may use it.
pub(super) struct Shared {
    slots: [Slot; 64],
}

#[derive(Default)]
struct Slot {
    window: std::sync::Mutex<Window>,
    // A hint for exact reads encountering a busy slot. Fingerprint collisions
    // only cause an unnecessary wait; cached bytes are always checked under
    // the mutex against their full file identity and offset.
    filling: std::sync::atomic::AtomicU64,
}

struct Filling<'a>(&'a std::sync::atomic::AtomicU64);

impl Drop for Filling<'_> {
    fn drop(&mut self) { self.0.store(0, std::sync::atomic::Ordering::Release); }
}

impl Default for Shared {
    fn default() -> Self {
        Self { slots: std::array::from_fn(|_| Default::default()) }
    }
}

impl Shared {
    #[cfg(test)]
    pub(super) fn read(
        &self, file: u64, offset: u64, out: &mut [u8], width: usize,
        read: impl FnMut(&mut [u8], u64) -> std::io::Result<usize>,
    ) -> std::io::Result<usize> {
        if width == 0 || out.len() >= width || out.is_empty() {
            let mut read = read;
            return read(out, offset);
        }
        let block = offset / width as u64;
        let index = (block ^ file.wrapping_mul(0x9e37_79b9)) as usize % self.slots.len();
        self.slots[index].window.lock().unwrap_or_else(|e| e.into_inner())
            .read_from(file, offset, block * width as u64, out, width, read)
    }

    /// Only fill the supplied cover of already-submitted requests. Without
    /// a cover a cache hit is still useful, but a miss reads exactly `out`.
    /// Covers are validated here as well, before any allocation or I/O.
    pub(super) fn read_pending(
        &self, file: u64, offset: u64, out: &mut [u8], width: usize,
        cover: Option<(u64, usize)>,
        mut read: impl FnMut(&mut [u8], u64) -> std::io::Result<usize>,
    ) -> std::io::Result<usize> {
        if width == 0 || out.len() >= width || out.is_empty() {
            return read(out, offset);
        }
        let block = offset / width as u64;
        let limit = block.checked_add(1).and_then(|b| b.checked_mul(width as u64));
        let cover = cover.filter(|&(first, len)| {
            first >= block * width as u64 && first <= offset && len <= width
                && first.checked_add(len as u64).zip(offset.checked_add(out.len() as u64))
                    .is_some_and(|(end, needed)| end >= needed && limit.is_some_and(|limit| end <= limit))
        });
        let (first, len) = cover.unwrap_or((offset, 0));
        let index = (block ^ file.wrapping_mul(0x9e37_79b9)) as usize % self.slots.len();
        let timed = super::read_timing::start();
        let shared = &self.slots[index];
        let key = (block ^ file.wrapping_mul(0x9e37_79b9_7f4a_7c15)).max(1);
        let mut slot = match shared.window.try_lock() {
            Ok(slot) => slot,
            Err(std::sync::TryLockError::Poisoned(error)) => error.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                let filling = shared.filling.load(std::sync::atomic::Ordering::Acquire);
                if out.len() >= len && filling != 0 && filling != key {
                    // An exact read has no shared fill to deduplicate, and a
                    // different block's fill cannot serve it. Read its original
                    // bytes without waiting for that unrelated host I/O.
                    let sampled = super::read_timing::locked(timed);
                    super::read_timing::access(sampled, super::read_timing::Access::Bypass);
                    return read(out, offset);
                }
                shared.window.lock().unwrap_or_else(|e| e.into_inner())
            }
        };
        let sampled = super::read_timing::locked(timed);
        if let Some(n) = slot.cached(file, offset, out) {
            super::read_timing::access(sampled, super::read_timing::Access::Hit);
            return Ok(n);
        }
        if out.len() >= len {
            // No window will be filled or changed. Holding the slot through
            // this exact read only serializes unrelated hash collisions.
            // Preserve the old window and release the lock before host I/O.
            drop(slot);
            super::read_timing::access(sampled, super::read_timing::Access::Exact);
            return read(out, offset);
        }
        super::read_timing::access(sampled, super::read_timing::Access::Fill);
        shared.filling.store(key, std::sync::atomic::Ordering::Release);
        let _filling = Filling(&shared.filling);
        slot.read_from(file, offset, first, out, len, read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocked_fill_does_not_block_an_exact_read_of_a_different_block() {
        use std::sync::mpsc;
        use std::time::Duration;
        let cache = Shared::default();
        let (started, filling) = mpsc::channel();
        let (finish, finished) = mpsc::channel();
        std::thread::scope(|threads| {
            let cache = &cache;
            let worker = threads.spawn(move || {
                let mut out = [0; 16];
                cache.read_pending(1, 123, &mut out, 65536, Some((123, 32)), |out, at| {
                    assert_eq!((at, out.len()), (123, 32));
                    started.send(()).unwrap(); finished.recv().unwrap();
                    out.fill(7); Ok(32)
                }).unwrap();
                assert_eq!(out, [7; 16]);
            });
            filling.recv_timeout(Duration::from_secs(2)).unwrap();
            let (sent, received) = mpsc::channel();
            let other = threads.spawn(move || {
                let mut out = [0; 16];
                cache.read_pending(1, 64 * 65536 + 123, &mut out, 65536, None, |out, at| {
                    assert_eq!((at, out.len()), (64 * 65536 + 123, 16));
                    out.fill(9); Ok(16)
                }).unwrap();
                sent.send(out).unwrap();
            });
            let result = received.recv_timeout(Duration::from_secs(2));
            finish.send(()).unwrap(); worker.join().unwrap(); other.join().unwrap();
            assert_eq!(result.unwrap(), [9; 16]);
        });
        let mut out = [0; 16];
        cache.read_pending(1, 123, &mut out, 65536, None, |_, _| panic!("original fill must still be cached")).unwrap();
        assert_eq!(out, [7; 16]);
    }

    #[test]
    fn exact_read_of_the_same_block_waits_for_one_existing_fill() {
        use std::sync::mpsc;
        use std::time::Duration;
        let cache = Shared::default();
        let (started, filling) = mpsc::channel();
        let (finish, finished) = mpsc::channel();
        std::thread::scope(|threads| {
            let cache = &cache;
            let worker = threads.spawn(move || {
                cache.read_pending(1, 123, &mut [0; 16], 65536, Some((123, 32)), |out, _| {
                    started.send(()).unwrap(); finished.recv().unwrap(); out.fill(7); Ok(32)
                }).unwrap();
            });
            filling.recv_timeout(Duration::from_secs(2)).unwrap();
            let (sent, received) = mpsc::channel();
            let other = threads.spawn(move || {
                let mut out = [0; 16];
                cache.read_pending(1, 139, &mut out, 65536, None, |_, _| panic!("same block must reuse the fill")).unwrap();
                sent.send(out).unwrap();
            });
            let early = received.recv_timeout(Duration::from_millis(100));
            finish.send(()).unwrap(); worker.join().unwrap(); other.join().unwrap();
            assert!(matches!(early, Err(mpsc::RecvTimeoutError::Timeout)));
            assert_eq!(received.recv().unwrap(), [7; 16]);
        });
    }

    #[test]
    fn blocked_exact_read_leaves_its_shared_slot_available_to_colliding_reads() {
        use std::sync::mpsc;
        use std::time::Duration;
        let cache = Shared::default();
        let width = 65536;
        let offset = 123u64;
        // Blocks 0 and 64 have the same slot for a given file.
        let collision = 64 * width as u64 + offset;
        let (started, reading) = mpsc::channel();
        let (finish, finished) = mpsc::channel();
        std::thread::scope(|threads| {
            let cache = &cache;
            let worker = threads.spawn(move || {
                let mut out = [0; 16];
                let result = cache.read_pending(1, offset, &mut out, width, None, |out, at| {
                    assert_eq!((at, out.len()), (offset, 16));
                    started.send(()).unwrap();
                    finished.recv().unwrap();
                    out.fill(7); Ok(16)
                });
                assert_eq!(result.unwrap(), 16);
                assert_eq!(out, [7; 16]);
            });
            reading.recv_timeout(Duration::from_secs(2)).unwrap();
            let (sent, received) = mpsc::channel();
            let other = threads.spawn(move || {
                let mut out = [0; 16];
                let result = cache.read_pending(1, collision, &mut out, width,
                    Some((collision, 32)), |out, at| {
                        assert_eq!((at, out.len()), (collision, 32));
                        out.fill(9); Ok(32)
                    });
                sent.send((result.unwrap(), out)).unwrap();
            });
            let result = received.recv_timeout(Duration::from_secs(2));
            finish.send(()).unwrap();
            worker.join().unwrap();
            other.join().unwrap();
            assert_eq!(result.unwrap(), (16, [9; 16]), "exact-read I/O must not hold up a colliding window fill");
        });
        // The exact read finishing must not erase the newer shared fill.
        let mut out = [0; 16];
        cache.read_pending(1, collision, &mut out, width, None, |_, _| panic!("filled window must remain cached")).unwrap();
        assert_eq!(out, [9; 16]);
    }

    #[test]
    fn pending_covers_stop_at_known_bytes_and_reject_cross_block_and_overflow() {
        assert_eq!(pending_span(100, 20, 65536, []), None);
        assert_eq!(pending_span(100, 20, 65536, [(110, 5), (120, 0)]), None);
        assert_eq!(pending_span(100, 20, 65536, [(80, 10), (140, 5), (65530, 20), (u64::MAX, 8)]), Some((80, 65)));
        assert_eq!(pending_span(65530, 20, 65536, [(65500, 8)]), None);
        assert_eq!(pending_span(u64::MAX - 5, 8, 65536, []), None);
        assert_eq!(pending_span(u64::MAX - 10, 4, 65536, []), None);
        assert_eq!(pending_span(100, 20, 0, []), None);
    }

    #[test]
    fn submitted_neighbours_share_only_the_required_cover() {
        let cache = Shared::default();
        let cover = pending_span(1024, 512, 65536, [(1536, 512), (8192, 512)]);
        assert_eq!(cover, Some((1024, 7680)));
        let (mut calls, mut bytes) = (0, 0);
        for at in [1024u64, 1536, 8192] {
            let mut out = [0; 512];
            let hint = if at == 1024 { cover } else { None };
            let n = cache.read_pending(1, at, &mut out, 65536, hint, |out, at| {
                calls += 1; bytes += out.len();
                for (i, byte) in out.iter_mut().enumerate() { *byte = (at + i as u64) as u8; }
                Ok(out.len())
            }).unwrap();
            assert_eq!(n, 512);
            assert_eq!(out, std::array::from_fn(|i| (at + i as u64) as u8));
        }
        assert_eq!(calls, 1);
        assert_eq!(bytes, 7680);
    }

    #[test]
    fn isolated_requests_and_invalid_covers_read_exactly_the_original_bytes() {
        let cache = Shared::default();
        for (at, cover) in [(123u64, None), (65530, None), (123, Some((0, 100))),
            (123, Some((0, 1 << 20))), (123, Some((124, 4096))), (123, Some((0, 0)))] {
            let mut out = [0; 16];
            let mut calls = 0;
            cache.read_pending(1, at, &mut out, 65536, cover, |out, offset| {
                calls += 1; assert_eq!((offset, out.len()), (at, 16));
                out.fill(9); Ok(out.len())
            }).unwrap();
            assert_eq!(calls, 1);
            assert_eq!(out, [9; 16]);
        }
    }

    #[test]
    fn concurrent_nearby_workers_share_one_host_fill() {
        use std::sync::{Barrier, atomic::{AtomicUsize, Ordering}};
        let cache = Shared::default();
        let calls = AtomicUsize::new(0);
        let barrier = Barrier::new(8);
        std::thread::scope(|scope| {
            for worker in 0..8 {
                let (cache, calls, barrier) = (&cache, &calls, &barrier);
                scope.spawn(move || {
                    barrier.wait();
                    for item in 0..32 {
                        let at = (worker * 32 + item) * 97;
                        let mut out = [0; 97];
                        let n = cache.read(1, at, &mut out, 65536, |out, offset| {
                            calls.fetch_add(1, Ordering::Relaxed);
                            for (i, b) in out.iter_mut().enumerate() { *b = (offset + i as u64) as u8; }
                            Ok(out.len())
                        }).unwrap();
                        assert_eq!(n, out.len());
                        assert_eq!(out, std::array::from_fn(|i| (at + i as u64) as u8));
                    }
                });
            }
        });
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn shared_collisions_short_reads_and_file_changes_preserve_bytes() {
        let cache = Shared::default();
        let mut seed = 19u64;
        for _ in 0..12000 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let file = 1 + seed % 7;
            let at = (seed >> 8) % 20001;
            let len = (seed >> 32) as usize % 1000;
            let mut out = vec![0; len];
            let mut done = 0;
            while done < len {
                let n = cache.read(file, at + done as u64, &mut out[done..], 512, |out, at| {
                    let n = out.len().min(113).min(20000u64.saturating_sub(at) as usize);
                    for (i, b) in out[..n].iter_mut().enumerate() { *b = (file * 31 + at + i as u64) as u8; }
                    Ok(n)
                }).unwrap();
                if n == 0 { break; }
                done += n;
            }
            assert_eq!(done, len.min(20000u64.saturating_sub(at) as usize));
            for (i, &b) in out[..done].iter().enumerate() { assert_eq!(b, (file * 31 + at + i as u64) as u8); }
        }
    }

    #[test]
    fn shared_speculation_errors_retry_exact_request_and_do_not_cache_failures() {
        let cache = Shared::default();
        for _ in 0..2 {
            let mut calls = Vec::new();
            let mut out = [0; 4];
            cache.read(1, 123, &mut out, 512, |out, at| {
                calls.push((at, out.len()));
                if at != 123 { return Err(std::io::ErrorKind::PermissionDenied.into()); }
                out.fill(9);
                Ok(out.len())
            }).unwrap();
            assert_eq!(calls, [(0, 512), (123, 4)]);
            assert_eq!(out, [9; 4]);
        }
        assert!(cache.read(2, 123, &mut [0; 4], 512, |_, _| Err(std::io::ErrorKind::Other.into())).is_err());
        let mut out = [0; 4];
        assert_eq!(cache.read(2, u64::MAX - 1, &mut out, 512, |out, _| { out.fill(7); Ok(out.len()) }).unwrap(), 2);
        assert_eq!(&out[..2], &[7; 2]);
    }

    #[test]
    fn nearby_reads_preserve_bytes_with_fewer_host_calls() {
        let input: Vec<u8> = (0..100_003).map(|i| (i * 37) as u8).collect();
        let mut window = Window::default();
        let mut calls = 0;
        for offset in (0..input.len()).step_by(97) {
            let mut out = [0u8; 97];
            let n = window.read(1, offset as u64, &mut out, 4096, |out, at| {
                calls += 1;
                let at = at as usize;
                let n = out.len().min(input.len().saturating_sub(at));
                out[..n].copy_from_slice(&input[at..at + n]);
                Ok(n)
            }).unwrap();
            assert_eq!(&out[..n], &input[offset..offset + n]);
        }
        assert!(calls < 30, "{calls} host calls for over 1,000 nearby reads");
    }

    #[test]
    fn switching_files_and_backward_reads_never_reuse_other_bytes() {
        let mut window = Window::default();
        for (file, offset) in [(1, 100), (2, 100), (1, 99), (1, 110), (3, 110)] {
            let mut out = [0u8; 4];
            window.read(file, offset, &mut out, 32, |out, at| {
                for (i, byte) in out.iter_mut().enumerate() {
                    *byte = (file + at + i as u64) as u8;
                }
                Ok(out.len())
            }).unwrap();
            assert_eq!(out, std::array::from_fn(|i| (file + offset + i as u64) as u8));
        }
    }

    #[test]
    fn mixed_sizes_and_short_reads_match_the_uncached_stream() {
        let input: Vec<u8> = (0..131_101).map(|i| (i * 19 + i / 31) as u8).collect();
        let mut window = Window::default();
        let mut seed = 17u64;
        for width in [0, 128, 4096] {
            for _ in 0..2000 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                let at = seed as usize % (input.len() + 100);
                let len = (seed >> 32) as usize % 8192;
                let expected = len.min(input.len().saturating_sub(at));
                let mut out = vec![0; len];
                let mut done = 0;
                while done < len {
                    let n = window.read(1, (at + done) as u64, &mut out[done..], width, |out, at| {
                        let at = (at as usize).min(input.len());
                        // Exercise legal short reads even before EOF.
                        let n = out.len().min(997).min(input.len() - at);
                        out[..n].copy_from_slice(&input[at..at + n]);
                        Ok(n)
                    }).unwrap();
                    if n == 0 { break; }
                    done += n;
                }
                assert_eq!(done, expected);
                let at = at.min(input.len());
                assert_eq!(&out[..done], &input[at..at + done]);
            }
        }
    }

    #[test]
    fn eof_and_speculative_failure_preserve_original_request() {
        let mut window = Window::default();
        let mut out = [0u8; 8];
        let mut calls = 0;
        assert_eq!(window.read(1, 0, &mut out, 32, |out, _| {
            calls += 1;
            if out.len() > 8 { return Err(std::io::ErrorKind::InvalidInput.into()); }
            out.fill(7);
            Ok(8)
        }).unwrap(), 8);
        assert_eq!(calls, 2);
        assert_eq!(out, [7; 8]);
        assert_eq!(window.read(1, 20, &mut out, 32, |out, _| {
            out[..3].fill(9);
            Ok(3)
        }).unwrap(), 3);
        assert_eq!(window.read(1, 23, &mut out, 32, |_, _| Ok(0)).unwrap(), 0);
        assert_eq!(window.read(1, u64::MAX, &mut [], 32, |_, _| panic!("empty read")).unwrap(), 0);
    }
}
