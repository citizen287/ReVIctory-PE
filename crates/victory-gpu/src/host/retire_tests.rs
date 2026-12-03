//! Game-free checks of collected resource ownership and the real enqueue path.

use super::*;

fn is_fixture(entry: &Retired, addresses: &[usize]) -> bool {
    let ours = |r: &ID3D12Resource| addresses.contains(&(r.as_raw() as usize));
    match entry {
        Retired::Resource(r) => ours(r),
        Retired::Any(value) => value.downcast_ref::<Vec<ID3D12Resource>>()
            .is_some_and(|resources| !resources.is_empty() && resources.iter().all(ours)),
    }
}

/// Remove only this fixture's owners, without changing global completion
/// watermarks or consuming another test's pending retirements.
fn take_fixture(addresses: &[usize]) -> Vec<(u64, Retired)> {
    let mut result = Vec::new();
    for shard in &RETIRED {
        let mut queue = shard.lock().unwrap_or_else(|e| e.into_inner());
        for _ in 0..queue.len() {
            if let Some(entry) = queue.pop_front() {
                if is_fixture(&entry.1, addresses) { result.push(entry); }
                else { queue.push_back(entry); }
            }
        }
    }
    result
}

#[test]
fn collected_resources_keep_every_owner_and_the_submission_deadline() {
    let Some(host) = host() else { return; };
    // The normal positive lag queues even resources with no title submissions.
    if bury_lag() == 0 { return; }
    let mut sources = Vec::new();
    let mut expected = Vec::new();
    for i in 0..4usize {
        let (source, data) = host.upload_buffer_own(4096).expect("fixture source");
        let bytes: Vec<u8> = (0..4096).map(|n| (n * 31 + i * 73) as u8).collect();
        // SAFETY: a new writable upload mapping, 4096 bytes long.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len()) };
        expected.extend(bytes);
        sources.push(source);
    }
    let addresses: Vec<_> = sources.iter().map(|r| r.as_raw() as usize).collect();
    let original_counts: Vec<_> = sources.iter().map(references).collect();
    let back = host.make_read_back_buffer(expected.len() as u64).expect("fixture readback");
    // SAFETY: private command objects and live, bounded source/destination
    // buffers. The queue is blocked until the fixture inspects its owners.
    unsafe {
        let queue: ID3D12CommandQueue = host.device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()).unwrap();
        let gate: ID3D12Fence = host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        let done: ID3D12Fence = host.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
        let allocator: ID3D12CommandAllocator = host.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
        let list: ID3D12GraphicsCommandList = host.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &allocator, None).unwrap();
        for (i, source) in sources.iter().enumerate() {
            list.CopyBufferRegion(&back, i as u64 * 4096, source, 0, 4096);
        }
        list.Close().unwrap();
        // Unblock even if an ownership assertion panics, before command
        // resources unwind and the private queue is destroyed.
        struct Unblock(ID3D12Fence, ID3D12Fence);
        impl Drop for Unblock {
            fn drop(&mut self) {
                // SAFETY: the fixture owns this live fence.
                unsafe {
                    let _ = self.0.Signal(1);
                    while self.1.GetCompletedValue() < 1 { std::thread::yield_now(); }
                }
            }
        }
        queue.Wait(&gate, 1).unwrap();
        queue.ExecuteCommandLists(&[Some(list.cast().unwrap())]);
        queue.Signal(&done, 1).unwrap();
        let unblock = Unblock(gate.clone(), done.clone());
        let owners = (0..4096).map(|n| sources[n % sources.len()].clone()).collect();
        let deadline = STARTED.load(Ordering::Acquire) + crate::queue::queued();
        retire_resources(owners);
        let held = take_fixture(&addresses);
        assert_eq!(held.len(), if crate::asked_for!("VICTORY_RETIRE_BATCH") { 1 } else { 4096 });
        assert!(held.iter().all(|(at, _)| *at == deadline));
        assert_eq!(done.GetCompletedValue(), 0, "the GPU is still blocked");
        for (source, &count) in sources.iter().zip(&original_counts) {
            assert_eq!(references(source), count + 1024, "no owner released before completion");
        }
        gate.Signal(1).unwrap();
        let event = CreateEventW(None, false, false, None).unwrap();
        wait_host_fence(&done, 1, event, "collected resource ownership fixture");
        assert_eq!(done.GetCompletedValue(), 1);
        let mut mapped = std::ptr::null_mut();
        back.Map(0, None, Some(&mut mapped)).unwrap();
        assert_eq!(std::slice::from_raw_parts(mapped.cast::<u8>(), expected.len()), expected);
        back.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
        drop(held);
        for (source, &count) in sources.iter().zip(&original_counts) {
            assert_eq!(references(source), count, "each collected owner released exactly once");
        }
        windows::Win32::Foundation::CloseHandle(event).unwrap();
        drop(unblock);
    }
    // Empty and singleton cases keep their original allocation-free paths.
    retire_resources(Vec::new());
    retire_resources(vec![sources[0].clone()]);
    let single = take_fixture(&addresses);
    assert_eq!(single.len(), 1);
    assert!(matches!(single[0].1, Retired::Resource(_)));
    drop(single);
    eprintln!("collected retirement GPU oracle executed: 4096 owners, 4 full payloads, blocked fence and unchanged deadline; batch={}", crate::asked_for!("VICTORY_RETIRE_BATCH"));
}

#[test]
#[ignore = "measurement without a game: enqueue and drain collected COM owners"]
fn bench_collected_resource_retirement() {
    let Some(host) = host() else { return; };
    assert!(bury_lag() > 0);
    let (source, _) = host.upload_buffer_own(256).expect("benchmark source");
    let address = [source.as_raw() as usize];
    for _ in 0..9 {
        let owners = vec![source.clone(); 262_144];
        let started = Instant::now();
        retire_resources(owners);
        let queued = started.elapsed();
        // All these entries were just enqueued by this thread; no GPU
        // commands reference the fixture, so destruction is safe now.
        let mut queue = retired_shard().lock().unwrap_or_else(|e| e.into_inner());
        let count = queue.iter().rev().take_while(|(_, entry)| is_fixture(entry, &address)).count();
        let from = queue.len() - count;
        let drained = Instant::now();
        let ready: Vec<_> = queue.drain(from..).collect();
        drop(queue);
        let drain = drained.elapsed();
        let dropping = Instant::now();
        drop(ready);
        let release = dropping.elapsed();
        assert_eq!(references(&source), 1);
        eprintln!("collected retirement measurement: batch={} references=262144 entries={count} enqueue_us={} drain_us={} release_us={} total_us={}",
            crate::asked_for!("VICTORY_RETIRE_BATCH"), queued.as_micros(), drain.as_micros(), release.as_micros(),
            (queued + drain + release).as_micros());
    }
}
