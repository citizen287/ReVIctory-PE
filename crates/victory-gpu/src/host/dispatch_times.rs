//! Opt-in timestamps immediately around compute dispatch commands.
//!
//! Pipeline-binding spans include copies, barriers and other work. These
//! pairs enclose only Dispatch or a compute ExecuteIndirect. A recording
//! owns its queries until HostList::reset, after all of its GPU submissions
//! finished. read_backs only marks completion; no mapped bytes are read there.
//! Never-submitted and multiply-submitted recordings are discarded. Elapsed
//! time is never used as evidence that a query finished.
//!
//! Diagnostics only, VICTORY_DISPATCH_TIMES=1. At most 64 recording buffers,
//! each with 64 pairs (1 KiB readback, normally a 64 KiB allocation). Full
//! buffers or an exhausted pool lose samples, not draws. Timestamps can
//! perturb GPU overlap: this is attribution, not an ordinary FPS benchmark.

use super::*;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

const PAIRS: u32 = 64;
const RECORDINGS: usize = 64;
static ALLOCATED: AtomicUsize = AtomicUsize::new(0);
static SPARES: Mutex<Vec<Recording>> = Mutex::new(Vec::new());
static SKIPPED: AtomicU64 = AtomicU64::new(0);
static DISCARDED: AtomicU64 = AtomicU64::new(0);
static SAMPLED_OUT: AtomicU64 = AtomicU64::new(0);
static REQUESTS: Mutex<BTreeMap<(String, bool), u64>> = Mutex::new(BTreeMap::new());
type Totals = BTreeMap<String, (u64, u64, u64)>;
static TOTALS: Mutex<Totals> = Mutex::new(BTreeMap::new());

pub(super) fn on() -> bool { crate::asked_for!("VICTORY_DISPATCH_TIMES") }

fn parse_sample_rate(text: Option<&str>) -> u64 {
    text.and_then(|s| s.trim().parse::<u64>().ok()).filter(|&n| (1..=4096).contains(&n)).unwrap_or(64)
}

fn sample_rate() -> u64 {
    static RATE: OnceLock<u64> = OnceLock::new();
    *RATE.get_or_init(|| parse_sample_rate(std::env::var("VICTORY_DISPATCH_TIMES_EVERY").ok().as_deref()))
}

fn choose_sample(requests: &mut BTreeMap<(String, bool), u64>, name: &str, indirect: bool, rate: u64) -> Option<bool> {
    let key = (name.to_owned(), indirect);
    // Bound diagnostic metadata even with no filter and many title programs.
    if requests.len() >= 128 && !requests.contains_key(&key) {
        return None;
    }
    let n = requests.entry(key).or_default();
    let sample = (*n).is_multiple_of(rate);
    *n = n.wrapping_add(1);
    Some(sample)
}

fn request_sample(name: &str, indirect: bool) -> bool {
    match choose_sample(&mut REQUESTS.lock().unwrap_or_else(|e| e.into_inner()), name, indirect, sample_rate()) {
        Some(true) => true,
        Some(false) => { SAMPLED_OUT.fetch_add(1, Relaxed); false }
        None => { SKIPPED.fetch_add(1, Relaxed); false }
    }
}

fn selected(name: &str, filters: Option<&[String]>) -> bool {
    filters.is_none_or(|filters| name.split(|c: char| !c.is_ascii_hexdigit())
        .any(|word| word.len() == 16 && filters.iter().any(|hash| word.eq_ignore_ascii_case(hash))))
}

fn filter() -> Option<&'static [String]> {
    static FILTER: OnceLock<Option<Vec<String>>> = OnceLock::new();
    FILTER.get_or_init(|| std::env::var_os("VICTORY_DISPATCH_TIMES_FILTER").map(|raw| {
        let hashes: Vec<String> = raw.to_string_lossy().split(',').map(|s| s.trim().to_owned()).collect();
        if hashes.len() > 64 || hashes.iter().any(|s| s.len() != 16 || !s.bytes().all(|b| b.is_ascii_hexdigit())) {
            tracing::warn!("invalid VICTORY_DISPATCH_TIMES_FILTER: no dispatches will be sampled");
            Vec::new()
        } else { hashes }
    })).as_deref()
}

pub(super) struct Recording {
    heap: ID3D12QueryHeap,
    back: ID3D12Resource,
    mapped: usize,
    samples: Vec<String>,
    completions: usize,
    frequency: u64,
}

// SAFETY: D3D12 objects are free-threaded. The mapping is read only after
// the recording's list has completed all submissions, under its owner lock.
unsafe impl Send for Recording {}

impl Drop for Recording {
    fn drop(&mut self) {
        // SAFETY: no read/write of the mapping remains, and the HostList owner
        // retains this object throughout all submissions, like its allocator.
        unsafe { self.back.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 })) };
        ALLOCATED.fetch_sub(1, Relaxed);
    }
}

fn make(host: &Host) -> Option<Recording> {
    if ALLOCATED.fetch_update(Relaxed, Relaxed, |n| (n < RECORDINGS).then_some(n + 1)).is_err() {
        return None;
    }
    let made = (|| -> windows::core::Result<Recording> {
        let mut heap = None;
        let mut back: Option<ID3D12Resource> = None;
        // SAFETY: fixed, bounded plain creation. Nothing uses these objects yet.
        unsafe {
            host.device.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC {
                Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: PAIRS * 2, NodeMask: 0,
            }, &mut heap)?;
            host.device.CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() },
                D3D12_HEAP_FLAG_NONE,
                &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, Width: u64::from(PAIRS) * 16,
                    Height: 1, DepthOrArraySize: 1, MipLevels: 1,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR, ..Default::default()
                }, D3D12_RESOURCE_STATE_COPY_DEST, None, &mut back)?;
            let back = back.ok_or_else(windows::core::Error::empty)?;
            let mut mapped = std::ptr::null_mut();
            back.Map(0, None, Some(&mut mapped))?;
            if mapped.is_null() {
                return Err(windows::core::Error::empty());
            }
            Ok(Recording { heap: heap.ok_or_else(windows::core::Error::empty)?, back,
                mapped: mapped as usize, samples: Vec::new(), completions: 0,
                frequency: host.timestamp_frequency() })
        }
    })();
    match made {
        Ok(recording) => Some(recording),
        Err(error) => {
            ALLOCATED.fetch_sub(1, Relaxed);
            tracing::warn!(%error, "dispatch timestamp allocation failed; dispatches still run");
            None
        }
    }
}

fn take(host: &Host) -> Option<Recording> {
    SPARES.lock().unwrap_or_else(|e| e.into_inner()).pop().or_else(|| make(host))
}

fn nanoseconds(begin: u64, end: u64, frequency: u64) -> Option<u64> {
    if end < begin || begin == 0 || frequency == 0 { return None; }
    u64::try_from(u128::from(end - begin) * 1_000_000_000 / u128::from(frequency)).ok()
}

impl Recording {
    fn begin(&mut self, list: &ID3D12GraphicsCommandList, name: &str) -> Option<u32> {
        if self.samples.len() >= PAIRS as usize { return None; }
        let pair = self.samples.len() as u32;
        self.samples.push(name.to_owned());
        // SAFETY: open list and the next unused pair owned by this recording.
        unsafe { list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, pair * 2) };
        Some(pair)
    }

    fn end(&self, list: &ID3D12GraphicsCommandList, pair: u32) {
        // SAFETY: begin reserved this pair on this same open list. The owner
        // retains the heap and mapping until every submission finishes.
        unsafe {
            list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, pair * 2 + 1);
            list.ResolveQueryData(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP,
                pair * 2, 2, &self.back, u64::from(pair) * 16);
        }
    }

    /// Only after every submission finished, or the recording was abandoned.
    /// A reset that never ran must not read stale bytes from a pooled buffer.
    fn finish(&mut self) -> Vec<(String, u64)> {
        let mut results = Vec::new();
        if self.completions == 1 {
            for (pair, name) in self.samples.iter().enumerate() {
                // SAFETY: HostList::reset's completion contract, plus one
                // completed execution noted by read_backs, cover these queries.
                let (begin, end) = unsafe {
                    let p = (self.mapped as *const u64).add(pair * 2);
                    (p.read_volatile(), p.add(1).read_volatile())
                };
                if let Some(ns) = nanoseconds(begin, end, self.frequency) {
                    results.push((name.clone(), ns));
                } else {
                    DISCARDED.fetch_add(1, Relaxed);
                }
            }
        } else {
            DISCARDED.fetch_add(self.samples.len() as u64, Relaxed);
        }
        self.samples.clear();
        self.completions = 0;
        results
    }
}

impl HostList {
    pub(crate) fn dispatch_time_begin(&self, name: &str, indirect: bool) -> Option<u32> {
        if !on() || !selected(name, filter()) || !request_sample(name, indirect) { return None; }
        let mut slot = self.dispatch_times.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_none() && let Some(host) = host() { *slot = take(host); }
        let span = slot.as_mut().and_then(|r| r.begin(&self.list,
            &format!("{} {name}", if indirect { "indirect" } else { "direct" })));
        if span.is_none() { SKIPPED.fetch_add(1, Relaxed); }
        span
    }

    pub(crate) fn dispatch_time_end(&self, span: Option<u32>) {
        if let Some(pair) = span
            && let Some(recording) = self.dispatch_times.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
        {
            recording.end(&self.list, pair);
        }
    }

    pub(super) fn dispatch_time_completed(&self) {
        if let Some(r) = self.dispatch_times.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            r.completions = r.completions.saturating_add(1);
        }
    }

    pub(super) fn dispatch_time_reset(&self) {
        let recording = self.dispatch_times.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(mut recording) = recording {
            let results = recording.finish();
            {
                let mut totals = TOTALS.lock().unwrap_or_else(|e| e.into_inner());
                for (name, ns) in results {
                    let t = totals.entry(name).or_default();
                    t.0 += 1;
                    t.1 += ns;
                    t.2 = t.2.max(ns);
                }
            }
            SPARES.lock().unwrap_or_else(|e| e.into_inner()).push(recording);
        }
    }
}

pub(super) fn line(frames: f64) {
    if !on() { return; }
    let mut totals: Vec<_> = std::mem::take(&mut *TOTALS.lock().unwrap_or_else(|e| e.into_inner())).into_iter().collect();
    totals.sort_by_key(|(_, (_, ns, _))| std::cmp::Reverse(*ns));
    tracing::info!(frames, skipped = SKIPPED.swap(0, Relaxed), discarded = DISCARDED.swap(0, Relaxed),
        sample_rate = sample_rate(), sampled_out = SAMPLED_OUT.swap(0, Relaxed),
        allocated = ALLOCATED.load(Relaxed),
        "dispatch timestamps: completed recordings only; largest command spans follow (not baseline FPS)");
    for (name, (n, ns, max)) in totals.into_iter().take(24) {
        tracing::info!("dispatch time {:.3} ms/frame, {n} samples, mean {:.3} ms, max {:.3} ms: {name}",
            ns as f64 / 1e6 / frames, ns as f64 / 1e6 / n as f64, max as f64 / 1e6);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_units_reject_incomplete_or_removed_results() {
        assert_eq!(nanoseconds(1, 101, 1000), Some(100_000_000));
        assert_eq!(nanoseconds(9, 9, 1000), Some(0));
        assert_eq!(nanoseconds(0, 99, 1000), None);
        assert_eq!(nanoseconds(100, 99, 1000), None);
        assert_eq!(nanoseconds(1, 99, 0), None);
        assert_eq!(nanoseconds(1, u64::MAX, 1), None);
    }

    #[test]
    fn shader_filter_matches_complete_hashes_only() {
        let hashes = ["0123456789abcdef".to_owned()];
        assert!(selected("[compute 0123456789ABCDEF]", Some(&hashes)));
        assert!(!selected("[compute 00123456789abcdef]", Some(&hashes)));
        assert!(!selected("[compute 0123456789abcdef0]", Some(&hashes)));
        assert!(!selected("[compute fedcba9876543210]", Some(&hashes)));
        assert!(!selected("[compute 0123456789abcdef]", Some(&[])));
        assert!(selected("any compute pipeline", None));
    }

    #[test]
    fn sampling_default_is_sparse_and_explicit_dense_sampling_is_supported() {
        assert_eq!(parse_sample_rate(None), 64);
        for text in ["0", "-1", "4097", "bad"] { assert_eq!(parse_sample_rate(Some(text)), 64); }
        let mut requests = BTreeMap::new();
        let chosen: Vec<usize> = (0..130).filter(|_| choose_sample(&mut requests, "A", false, 64) == Some(true)).collect();
        assert_eq!(chosen, [0, 64, 128]);
        assert_eq!(choose_sample(&mut requests, "A", true, 64), Some(true), "indirect has its own stream");
        assert_eq!(choose_sample(&mut requests, "B", false, 64), Some(true), "pipelines are independent");
        for i in 0..125 { assert_eq!(choose_sample(&mut requests, &format!("other {i}"), false, 64), Some(true)); }
        assert_eq!(requests.len(), 128);
        assert_eq!(choose_sample(&mut requests, "over limit", false, 64), None);
        assert_eq!(choose_sample(&mut requests, "A", false, 1), Some(true), "existing keys work at capacity");
        for rate in [1, 64, 4096] {
            assert_eq!(parse_sample_rate(Some(&rate.to_string())), rate);
        }
    }

    #[test]
    fn dispatch_timestamp_queries_follow_completion_and_keep_all_output_bytes() {
        let Some(host) = host() else { return; };
        let source = r#"
            #define RS "UAV(u0)"
            RWByteAddressBuffer output : register(u0);
            [RootSignature(RS)] [numthreads(64, 1, 1)]
            void main(uint3 id : SV_DispatchThreadID) { output.Store(id.x * 4, id.x * 71 + 19); }
        "#;
        let code = compile(source, windows::core::s!("main"), windows::core::s!("cs_5_1")).expect("test compiler");
        // SAFETY: the compiler's embedded root and the code are live throughout creation.
        let root: ID3D12RootSignature = unsafe { host.device.CreateRootSignature(0, &code) }.unwrap();
        // SAFETY: the code and borrowed embedded root remain live for creation.
        let pso: ID3D12PipelineState = unsafe {
            host.device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            })
        }.unwrap();
        let output = host.uav_buffer(256).unwrap();
        let back = host.read_back_buffer(256).unwrap();
        let list = host.new_list().unwrap();
        let mut recording = make(host).expect("real GPU timestamp resources");
        // First abandon a recorded pair. Its bytes must not be read or returned.
        let abandoned = recording.begin(&list.list, "abandoned").unwrap();
        recording.end(&list.list, abandoned);
        assert!(recording.finish().is_empty());
        // Remove the abandoned commands before reusing those query indices.
        list.close();
        list.reset();
        // SAFETY: the list is open, the resources are kept through the fence.
        unsafe {
            list.list.SetComputeRootSignature(&root);
            list.list.SetPipelineState(&pso);
            list.list.SetComputeRootUnorderedAccessView(0, output.GetGPUVirtualAddress());
            list.list.ResourceBarrier(&[transition(&output, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)]);
        }
        for _ in 0..PAIRS {
            let span = recording.begin(&list.list, "synthetic").unwrap();
            // SAFETY: one 64-thread group writes all 64 words in the owned UAV.
            unsafe { list.list.Dispatch(1, 1, 1) };
            recording.end(&list.list, span);
            // SAFETY: order repeated writes to this same output between dispatches.
            unsafe { list.list.ResourceBarrier(&[D3D12_RESOURCE_BARRIER {
                Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
                Anonymous: D3D12_RESOURCE_BARRIER_0 { UAV: std::mem::ManuallyDrop::new(
                    D3D12_RESOURCE_UAV_BARRIER { pResource: std::mem::ManuallyDrop::new(None) }) },
                ..Default::default()
            }]) };
        }
        assert!(recording.begin(&list.list, "over capacity").is_none());
        // SAFETY: the writes precede this copy and the resources live through completion.
        unsafe {
            list.list.ResourceBarrier(&[transition(&output, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            list.list.CopyBufferRegion(&back, 0, &output, 0, 256);
        }
        list.close();
        *list.dispatch_times.lock().unwrap_or_else(|e| e.into_inner()) = Some(recording);
        host.execute(&[&list]);
        let mut recording = list.dispatch_times.lock().unwrap_or_else(|e| e.into_inner()).take().unwrap();
        assert_eq!(recording.completions, 1, "the completed host submission marks its queries");
        let results = recording.finish();
        assert_eq!(results.len(), PAIRS as usize);
        assert!(results.iter().all(|(_, ns)| *ns > 0));
        // SAFETY: the synchronous host fence completed the complete 256-byte copy.
        unsafe {
            let mut p = std::ptr::null_mut();
            back.Map(0, None, Some(&mut p)).unwrap();
            let actual = std::slice::from_raw_parts(p.cast::<u32>(), 64);
            let expected: Vec<u32> = (0..64).map(|i| i * 71 + 19).collect();
            assert_eq!(actual, expected);
            back.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
        }
        // Repeated executions cannot be attributed one-to-one to query pairs.
        recording.samples.push("repeated".into());
        recording.completions = 2;
        assert!(recording.finish().is_empty());
        eprintln!("dispatch timestamp GPU oracle executed: abandoned/repeated recordings discarded, 64 completed pairs and every UAV output word checked");
    }
}
