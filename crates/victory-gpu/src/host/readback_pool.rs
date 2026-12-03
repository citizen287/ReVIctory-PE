//! Cache bookkeeping must not serialize driver readback allocations. Cache
//! misses allocate outside the lock, then recheck admission against current
//! occupancy. Only the cache's sole references are idle; GPU work keeps its
//! own resource reference until completion. Allocation-failure cleanup can
//! reclaim idle entries without touching those holders or their bytes.

use super::*;

const LARGEST: u64 = 256 << 20;
const KEPT: usize = 48;
const KEPT_BYTES: u64 = 1 << 30;
static POOL: Mutex<Vec<(u64, ID3D12Resource)>> = Mutex::new(Vec::new());

pub(super) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_READ_BACK_POOL").is_some_and(|v| v == "1"))
}

fn idle(buffer: &ID3D12Resource) -> bool {
    // SAFETY: the caller holds a live pool reference and its mutex. All
    // cache borrowers take their reference under that same mutex. The probe
    // temporarily adds one reference; two means the cache was the sole owner.
    unsafe {
        let vtable = Interface::vtable(buffer);
        let count = (vtable.base__.base__.base__.base__.AddRef)(buffer.as_raw());
        (vtable.base__.base__.base__.base__.Release)(buffer.as_raw());
        count == 2
    }
}

pub(super) fn obtain(
    size: u64,
    pooled: bool,
    create: impl FnOnce(u64) -> Option<ID3D12Resource>,
) -> Option<ID3D12Resource> {
    if !pooled || size > LARGEST { return create(size); }
    let size = match size {
        0..=0x100_0000 => size.max(64 << 10).next_power_of_two(),
        _ => size.next_multiple_of(8 << 20),
    };
    {
        let pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, buffer)) = pool.iter().find(|(kept, buffer)| *kept == size && idle(buffer)) {
            #[cfg(feature = "diagnostics")]
            crate::copystat::add(crate::copystat::C::ReadBacksReused, 1);
            return Some(buffer.clone());
        }
    }
    let buffer = create(size)?;
    let mut freed = Vec::new();
    {
        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        let full = |pool: &Vec<(u64, ID3D12Resource)>| {
            pool.len() >= KEPT || pool.iter().map(|(bytes, _)| bytes).sum::<u64>() + size > KEPT_BYTES
        };
        while full(&pool) {
            let Some(i) = pool.iter().position(|(_, b)| idle(b)) else { break; };
            freed.push(pool.swap_remove(i));
        }
        if !full(&pool) { pool.push((size, buffer.clone())); }
    }
    // Driver releases can block too: do them outside the cache lock.
    drop(freed);
    Some(buffer)
}

/// Reclaim only entries no caller owns. No driver creation or release runs
/// under the lock, including when called by an allocation-failure retry.
pub(super) fn trim() -> u64 {
    let mut freed = Vec::new();
    {
        let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
        let mut i = 0;
        while i < pool.len() {
            if idle(&pool[i].1) { freed.push(pool.swap_remove(i)); }
            else { i += 1; }
        }
    }
    let bytes = freed.iter().map(|(bytes, _)| bytes).sum();
    drop(freed);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    static SERIAL: Mutex<()> = Mutex::new(());

    #[test]
    fn slow_allocation_does_not_block_reuse_or_unpooled_calls() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let Some(host) = host() else { return; };
        trim();
        let cached = obtain(1, true, |n| host.make_read_back_buffer(n)).expect("seed readback");
        let raw = cached.as_raw() as usize;
        drop(cached);
        let (began_tx, began_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let blocked = std::thread::spawn(move || obtain(128 << 10, true, |n| {
            began_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
            host.make_read_back_buffer(n)
        }));
        began_rx.recv_timeout(Duration::from_secs(10)).expect("allocation started");
        let (done_tx, done_rx) = mpsc::channel();
        let hit = std::thread::spawn(move || {
            let reused = obtain(1, true, |_| panic!("must hit the idle bucket"));
            let bypassed = obtain(37, false, |n| {
                assert_eq!(n, 37, "disabled cache keeps exact request");
                host.make_read_back_buffer(n)
            });
            done_tx.send((reused, bypassed)).unwrap();
        });
        let result = done_rx.recv_timeout(Duration::from_secs(3));
        // Always release and join before asserting, even if serialization regresses.
        release_tx.send(()).unwrap();
        let other = blocked.join().expect("allocation thread").expect("new readback");
        hit.join().expect("lookup thread");
        let (reused, bypassed) = result.expect("cache reuse and bypass must finish while another allocation is blocked");
        assert_eq!(reused.as_ref().unwrap().as_raw() as usize, raw);
        assert!(bypassed.is_some());
        assert_eq!(trim(), 0, "borrowers keep both pooled resources alive");
        drop((reused, bypassed, other));
        assert_eq!(trim(), (64 + 128) << 10);
        eprintln!("readback concurrent hardware path executed: reuse and bypass completed before blocked allocation was released");
    }

    #[test]
    fn idle_cleanup_preserves_live_gpu_payloads_and_cache_limits() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let Some(host) = host() else { return; };
        trim();
        let mut held = Vec::new();
        for i in 0..KEPT + 3 {
            let buffer = obtain(4097, true, |n| host.make_read_back_buffer(n)).expect("readback");
            assert!(held.iter().all(|b: &ID3D12Resource| b.as_raw() != buffer.as_raw()), "live buffers never alias");
            // SAFETY: plain query of a live resource.
            assert_eq!(unsafe { buffer.GetDesc() }.Width, 64 << 10);
            let (upload, data) = host.upload_buffer_own(4097).expect("upload");
            // SAFETY: exclusive mapped allocation of 4097 bytes; no GPU work yet.
            unsafe { std::ptr::write_bytes(data, (i * 17) as u8, 4097) };
            let commands = host.new_list().expect("copy list");
            // SAFETY: distinct live resources, both ranges fit; upload is
            // GENERIC_READ and readback is COPY_DEST. Both outlive the fence.
            unsafe { commands.list.CopyBufferRegion(&buffer, 0, &upload, 0, 4097) };
            commands.close();
            host.execute_sync_internal(&commands);
            assert_eq!(trim(), 0, "cleanup cannot reclaim a held readback");
            let mut mapped = std::ptr::null_mut();
            // SAFETY: execution completed; Map exposes 4097 initialized bytes.
            unsafe {
                buffer.Map(0, Some(&D3D12_RANGE { Begin: 0, End: 4097 }), Some(&mut mapped)).expect("map");
                assert!(std::slice::from_raw_parts(mapped.cast::<u8>(), 4097).iter().all(|&b| b == (i * 17) as u8));
                buffer.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
            }
            held.push(buffer);
        }
        {
            let pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
            assert_eq!(pool.len(), KEPT, "concurrent/live allocations do not exceed cache count cap");
        }
        drop(held);
        assert_eq!(trim(), KEPT as u64 * (64 << 10));
        assert_eq!(trim(), 0);
        // Failed allocation must leave the cache usable and unlocked.
        assert!(obtain(64 << 10, true, |_| None).is_none());
        assert!(POOL.try_lock().is_ok());
        eprintln!("readback lifecycle hardware path executed: 51 distinct held resources, complete 4097-byte GPU payloads verified, exactly 48 idle allocations reclaimed");
    }

    #[test]
    fn allocation_failure_cleanup_reclaims_both_scratch_kinds_and_idle_readbacks() {
        let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let Some(host) = host() else { return; };
        free_all_spares();
        let upload = take_chunk_kind(host, 64 << 10, false, false).expect("upload scratch");
        let shared = take_chunk_kind(host, 128 << 10, false, true).expect("shared scratch");
        let readback = obtain(64 << 10, true, |n| host.make_read_back_buffer(n)).expect("readback");
        assert_eq!(free_all_spares(), 0, "live callers protect all three buffers");
        let before = [ALIVE[1].load(Ordering::Relaxed), ALIVE[2].load(Ordering::Relaxed)];
        give_chunks_to(vec![upload], false);
        give_chunks_to(vec![shared], true);
        drop(readback);
        assert_eq!(free_all_spares(), (64 + 128 + 64) << 10);
        assert_eq!(ALIVE[1].load(Ordering::Relaxed), before[0] - 2);
        assert_eq!(ALIVE[2].load(Ordering::Relaxed), before[1] - ((64 + 128) << 10), "readback bytes must not enter scratch accounting");
        assert_eq!(free_all_spares(), 0, "cleanup is idempotent");
        eprintln!("readback cleanup hardware path executed: 256 KiB idle memory reclaimed across upload scratch, shared scratch and readback; live references and accounting preserved");
    }
}
