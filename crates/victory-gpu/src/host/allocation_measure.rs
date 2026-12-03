//! Game-free allocation probe, kept out of normal builds. The AMD xmem
//! allocator reports large padding per small committed GPU buffer. Measure
//! this driver's cost before porting a pool or spending scarce local VRAM.
//! These fresh, non-overlapping placed resources do not test slot reuse.

use super::*;

const SLOT: u64 = 64 << 10;
const BLOCK: u64 = 4 << 20;
const COUNT: usize = 4096;

fn snapshot(host: &Host, placed: bool, width: u64, stage: &str) {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default()
    };
    // SAFETY: our own process and a sized, writable output structure.
    let queried = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
    assert_ne!(queried, 0, "process memory query must execute");
    let groups = host.video_memory_groups().expect("physical adapter memory counters");
    eprintln!("small buffer snapshot: placed={placed} width={width} stage={stage} local={} shared={} working_set={} commit={}",
        groups[0][1], groups[1][1], counters.WorkingSetSize, counters.PagefileUsage);
    // Give the external sampler a bounded window with all owners unchanged.
    std::thread::sleep(std::time::Duration::from_millis(900));
}

fn probe(placed: bool) {
    let host = host().expect("this ignored measurement needs a physical GPU");
    let adapter = host.adapter.as_ref().expect("adapter required");
    // SAFETY: the live adapter fills a plain description structure.
    let description = unsafe { adapter.GetDesc1().expect("adapter description") };
    assert_eq!(description.VendorId, 0x10de, "this measurement is for the NVIDIA comparison");
    let end = description.Description.iter().position(|c| *c == 0).unwrap_or(description.Description.len());
    eprintln!("small buffer physical adapter: {}", String::from_utf16_lossy(&description.Description[..end]));
    let width: u64 = std::env::var("VICTORY_BUFFER_PROBE_BYTES").ok()
        .and_then(|s| s.parse().ok()).unwrap_or(SLOT);
    assert!(matches!(width, 256 | SLOT), "only bounded small-buffer sizes are measured");
    let properties = D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, Width: width, Height: 1,
        DepthOrArraySize: 1, MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, ..Default::default()
    };
    // SAFETY: this plain query borrows a live descriptor slice.
    let info = unsafe { host.device.GetResourceAllocationInfo(0, &[desc]) };
    assert_eq!(info.Alignment, SLOT);
    assert_eq!(info.SizeInBytes, SLOT);
    let mut rig = crate::inplace::Rig::new(&host.device).expect("private fixture queue");
    rig.run(|_| {}).expect("initial queue completion");
    snapshot(host, placed, width, "baseline");
    let started = Instant::now();
    let mut heaps: Vec<ID3D12Heap> = Vec::new();
    let mut buffers: Vec<ID3D12Resource> = Vec::new();
    for index in 0..COUNT {
        let mut resource = None;
        if placed {
            if index % (BLOCK / SLOT) as usize == 0 {
                let mut heap = None;
                // SAFETY: a new buffer-only heap, owned until after every
                // placed buffer and its fenced GPU commands have gone.
                unsafe {
                    host.device.CreateHeap(&D3D12_HEAP_DESC {
                        SizeInBytes: BLOCK, Properties: properties, Alignment: SLOT,
                        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
                    }, &mut heap).expect("placed heap");
                }
                heaps.push(heap.expect("heap output"));
            }
            // SAFETY: each fresh resource has a disjoint, aligned slot in
            // the last owned heap; no aliasing or slot reuse occurs here.
            unsafe {
                host.device.CreatePlacedResource(heaps.last().unwrap(),
                    (index as u64 % (BLOCK / SLOT)) * SLOT, &desc,
                    D3D12_RESOURCE_STATE_COMMON, None, &mut resource).expect("placed buffer");
            }
        } else {
            // SAFETY: plain creation with the same zeroing, flags and
            // initial state as the ordinary local UAV-buffer path.
            unsafe {
                host.device.CreateCommittedResource(&properties, D3D12_HEAP_FLAG_NONE,
                    &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut resource).expect("committed buffer");
            }
        }
        buffers.push(resource.expect("resource output"));
    }
    eprintln!("small buffer allocation: placed={placed} width={width} count={COUNT} heaps={} requested_bytes={} placement_bytes={} create_us={}",
        heaps.len(), width * COUNT as u64, SLOT * COUNT as u64, started.elapsed().as_micros());
    snapshot(host, placed, width, "allocated");
    let total = width as usize * COUNT;
    let back = host.make_read_back_buffer(total as u64).expect("probe readback");
    rig.run(|list| {
        // SAFETY: fresh buffers, non-overlapping destination ranges, and
        // all command resources live through the private queue's fence.
        unsafe {
            for (i, buffer) in buffers.iter().enumerate() {
                list.ResourceBarrier(&[transition(buffer, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                list.CopyBufferRegion(&back, i as u64 * width, buffer, 0, width);
                list.ResourceBarrier(&[transition(buffer, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON)]);
            }
        }
    }).expect("zero readback commands");
    // SAFETY: the queue completed all writes, and this mapping is read-only.
    unsafe {
        let mut data = std::ptr::null_mut();
        back.Map(0, None, Some(&mut data)).expect("zero readback mapping");
        assert!(std::slice::from_raw_parts(data.cast::<u8>(), total).iter().all(|b| *b == 0), "new buffers must be zero initialized");
        back.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
    }
    snapshot(host, placed, width, "read_zero");
    let sample = width.min(4096) as usize;
    let (upload, data) = host.upload_buffer_own((sample * COUNT) as u64).expect("unique probe patterns");
    let pattern = |i: usize, n: usize| ((i * 73 + n * 31 + (i >> 8)) as u8).wrapping_add(19);
    // SAFETY: this fresh upload mapping covers the entire bounded pattern.
    unsafe {
        for i in 0..COUNT {
            for n in 0..sample { data.add(i * sample + n).write(pattern(i, n)); }
        }
    }
    let commands = |list: &ID3D12GraphicsCommandList| {
        // SAFETY: distinct slots, in-bounds copies, and resources retained
        // through each completed run. Every state transition is paired.
        unsafe {
            for (i, buffer) in buffers.iter().enumerate() {
                list.ResourceBarrier(&[transition(buffer, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST)]);
                list.CopyBufferRegion(buffer, 0, &upload, (i * sample) as u64, sample as u64);
                if width > sample as u64 { list.CopyBufferRegion(buffer, width - 4, &upload, (i * sample) as u64, 4); }
                list.ResourceBarrier(&[transition(buffer, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                list.CopyBufferRegion(&back, i as u64 * width, buffer, 0, width);
                list.ResourceBarrier(&[transition(buffer, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON)]);
            }
        }
    };
    let gpu_ms = rig.time(commands).expect("pattern commands and timestamps");
    // SAFETY: completed private queue writes; read every logical byte,
    // including the untouched zero gap and a separately written tail.
    unsafe {
        let mut data = std::ptr::null_mut();
        back.Map(0, None, Some(&mut data)).expect("pattern readback mapping");
        let all = std::slice::from_raw_parts(data.cast::<u8>(), total);
        for i in 0..COUNT {
            let row = &all[i * width as usize..(i + 1) * width as usize];
            for (n, &actual) in row.iter().enumerate() {
                let expected = if n < sample { pattern(i, n) }
                    else if n >= width as usize - 4 { pattern(i, n - (width as usize - 4)) }
                    else { 0 };
                assert_eq!(actual, expected, "resource {i} byte {n}");
            }
        }
        back.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
    }
    eprintln!("small buffer GPU oracle executed: placed={placed} width={width} count={COUNT} checked_bytes={total} gpu_copy_ms={gpu_ms}");
    snapshot(host, placed, width, "payload");
    drop(upload);
    drop(back);
    drop(buffers);
    drop(heaps);
    snapshot(host, placed, width, "released");
}

#[test]
#[ignore = "physical NVIDIA small-buffer memory measurement; no title needed"]
fn bench_small_committed_buffers() { probe(false); }

#[test]
#[ignore = "physical NVIDIA small-buffer memory measurement; no title needed"]
fn bench_small_placed_buffers() { probe(true); }
