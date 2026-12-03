//! Candidate for independent upload ranges. The installed GDKX's GPU
//! performance guide (Xbox Dev Days 2024, "Back-to-back copies and clears")
//! explains why legacy PC CopyBufferRegion calls serialize and recommends
//! measuring a multi-copy compute pass. This PC implementation uses buffer
//! views, not console-only global-address intrinsics. It accepts only
//! ordered, disjoint, dword-aligned destinations; all other inputs retain
//! the ordinary copy path. No production caller enables it yet.

const CHUNK: u64 = 16 * 1024;
const MAX_JOBS: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub(super) struct Job { pub source: u32, pub destination: u32, pub bytes: u32, pub reserved: u32 }

/// Source and destination are distinct buffers; jobs may read overlapping
/// immutable source ranges, but their writes must never overlap. Bounds
/// are checked before emitting any jobs, so rejection is atomic.
pub(super) fn plan(runs: &[(usize, u64, usize)], source_bytes: u64, destination_bytes: u64) -> Option<Vec<Job>> {
    if runs.is_empty() { return None; }
    let mut end = 0u64;
    let mut jobs = 0usize;
    for &(destination, source, bytes) in runs {
        let (destination, bytes) = (u64::try_from(destination).ok()?, u64::try_from(bytes).ok()?);
        let destination_end = destination.checked_add(bytes)?;
        let source_end = source.checked_add(bytes)?;
        if bytes == 0 || (destination | source | bytes) & 3 != 0 || destination < end
            || destination_end > destination_bytes || source_end > source_bytes
            || destination_end > u64::from(u32::MAX) || source_end > u64::from(u32::MAX) {
            return None;
        }
        end = destination_end;
        jobs = jobs.checked_add(usize::try_from(bytes.div_ceil(CHUNK)).ok()?)?;
        if jobs > MAX_JOBS { return None; }
    }
    let mut result = Vec::with_capacity(jobs);
    for &(destination, source, bytes) in runs {
        let mut at = 0u64;
        while at < bytes as u64 {
            let n = (bytes as u64 - at).min(CHUNK);
            result.push(Job { source: (source + at) as u32, destination: (destination as u64 + at) as u32, bytes: n as u32, reserved: 0 });
            at += n;
        }
    }
    Some(result)
}

pub(super) const SHADER: &str = r#"
#define RS "RootConstants(num32BitConstants=1, b0), SRV(t0), SRV(t1), UAV(u0)"
cbuffer Start : register(b0) { uint job_base; };
ByteAddressBuffer source : register(t0);
ByteAddressBuffer jobs : register(t1);
RWByteAddressBuffer destination : register(u0);
[RootSignature(RS)]
[numthreads(64, 1, 1)]
void main(uint3 group : SV_GroupID, uint lane : SV_GroupIndex) {
    uint4 job = jobs.Load4(job_base + group.x * 16u);
    for (uint at = lane * 16u; at < job.z; at += 1024u) {
        uint left = job.z - at;
        if (left >= 16u) destination.Store4(job.y + at, source.Load4(job.x + at));
        else {
            for (uint tail = 0u; tail < left; tail += 4u)
                destination.Store(job.y + at + tail, source.Load(job.x + at + tail));
        }
    }
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_byte_and_gap_matches_independent_copies() {
        let source: Vec<u8> = (0..(1 << 20)).map(|i| (i ^ (i >> 11)) as u8).collect();
        let mut random = 19u64;
        for case in 0..256 {
            let mut at = 4usize;
            let mut runs = Vec::new();
            for i in 0..case % 31 + 1 {
                random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
                let n = (1 + (random >> 32) as usize % 10000) * 4;
                let src = ((i * 7919) % (source.len() - n)) & !3;
                runs.push((at, src as u64, n)); at += n + (i % 13 + 1) * 4;
            }
            let jobs = plan(&runs, source.len() as u64, at as u64).unwrap();
            let mut expected = vec![0xcd; at];
            for &(dst, src, n) in &runs { expected[dst..dst + n].copy_from_slice(&source[src as usize..src as usize + n]); }
            let mut actual = vec![0xcd; at];
            // The same work distribution as the shader, deliberately in
            // reverse group/lane order to detect accidental dependencies.
            for job in jobs.iter().rev() {
                assert!(job.bytes <= CHUNK as u32 && job.bytes > 0);
                for lane in (0..64).rev() {
                    for offset in (lane * 16..job.bytes as usize).step_by(1024) {
                        let n = (job.bytes as usize - offset).min(16);
                        let (src, dst) = (job.source as usize + offset, job.destination as usize + offset);
                        actual[dst..dst + n].copy_from_slice(&source[src..src + n]);
                    }
                }
            }
            assert_eq!(actual, expected, "case={case}");
        }
    }

    #[test]
    fn ineligible_ranges_fall_back_without_partial_jobs() {
        assert!(plan(&[], 64, 64).is_none());
        for runs in [vec![(0, 0, 0)], vec![(1, 0, 4)], vec![(0, 1, 4)], vec![(0, 0, 5)],
            vec![(0, 0, 16), (12, 32, 16)], vec![(32, 0, 4), (0, 16, 4)],
            vec![(60, 0, 8)], vec![(0, 60, 8)], vec![(0, u64::MAX - 3, 8)], vec![(usize::MAX - 3, 0, 8)]] {
            assert!(plan(&runs, 64, 64).is_none(), "{runs:?}");
        }
        assert!(plan(&[(0, 0, (MAX_JOBS as u64 * CHUNK + 4) as usize)], u64::MAX, u64::MAX).is_none());
        assert!(plan(&[(0, 1 << 32, 4)], u64::MAX, u64::MAX).is_none());
        assert_eq!(plan(&[(0, 0, 4), (4, 0, 4)], 4, 8).unwrap().len(), 2, "shared sources are safe");
    }

    use crate::host::*;

    #[test]
    #[ignore = "isolated physical GPU: synthetic multi-copy bytes and GPU timestamps, no title needed"]
    fn physical_multicopy_preserves_bytes_and_measures_uploads() {
        let host = host().expect("physical adapter required");
        let mut rig = crate::inplace::Rig::new(&host.device).unwrap();
        let code = crate::hlsl::compile_compute("independent multi-copy measurement", SHADER).unwrap();
        // SAFETY: the PC compiler's shader/root bytes live through creation.
        let (root, pso): (ID3D12RootSignature, ID3D12PipelineState) = unsafe {
            let root = host.device.CreateRootSignature(0, &code).unwrap();
            let pso = host.device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            }).unwrap();
            (root, pso)
        };
        for (count, bytes) in [(8, 260usize), (32, 4096), (193, 12348), (64, 65540)] {
            let length = count * (bytes + 68) + 128;
            let input: Vec<u8> = (0..length).map(|i| ((i.wrapping_mul(17) ^ (i >> 12)) as u8).wrapping_add(31)).collect();
            let runs: Vec<_> = (0..count).map(|i| (64 + i * (bytes + 68), (i * (bytes + 68) + 4) as u64, bytes)).collect();
            let jobs = plan(&runs, length as u64, length as u64).unwrap();
            let (source, data) = host.upload_buffer_own(length as u64).unwrap();
            let (table, entries) = host.upload_buffer_own((jobs.len() * size_of::<Job>()) as u64).unwrap();
            let output = host.uav_buffer(length as u64).unwrap();
            // SAFETY: owned writable upload mappings; immutable until all
            // commands have finished. Source and destination never alias.
            unsafe {
                std::ptr::copy_nonoverlapping(input.as_ptr(), data, length);
                std::ptr::copy_nonoverlapping(jobs.as_ptr(), entries.cast::<Job>(), jobs.len());
            }
            let initial = vec![0xcdu8; length];
            let mut expected = initial.clone();
            for &(dst, src, n) in &runs { expected[dst..dst+n].copy_from_slice(&input[src as usize..src as usize+n]); }
            let record = |list: &ID3D12GraphicsCommandList, multi: bool| {
                // SAFETY: each range/job was validated against these live
                // distinct buffers. Every run is independently fenced.
                unsafe {
                    if multi {
                        list.ResourceBarrier(&[transition(&output, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_UNORDERED_ACCESS)]);
                        list.SetComputeRootSignature(&root);
                        list.SetPipelineState(&pso);
                        let constants = [0u32];
                        list.SetComputeRoot32BitConstants(0, 1, constants.as_ptr().cast(), 0);
                        list.SetComputeRootShaderResourceView(1, source.GetGPUVirtualAddress());
                        list.SetComputeRootShaderResourceView(2, table.GetGPUVirtualAddress());
                        list.SetComputeRootUnorderedAccessView(3, output.GetGPUVirtualAddress());
                        list.Dispatch(jobs.len() as u32, 1, 1);
                        list.ResourceBarrier(&[transition(&output, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COMMON)]);
                    } else {
                        for &(dst, src, n) in &runs { list.CopyBufferRegion(&output, dst as u64, &source, src, n as u64); }
                    }
                }
            };
            let mut times = [Vec::new(), Vec::new()];
            for round in 0..16 {
                for i in 0..2 {
                    let mode = (i + round) % 2;
                    rig.store(&output, 0, &initial).unwrap();
                    let ms = rig.time(|list| record(list, mode == 1)).unwrap();
                    if round > 2 { times[mode].push(ms); }
                    assert_eq!(rig.fetch(&output, 0, length).unwrap(), expected, "mode={mode} count={count} bytes={bytes}");
                }
            }
            for sample in &mut times { sample.sort_by(f64::total_cmp); }
            eprintln!("multi-copy GPU measurement: copies={count} run_bytes={bytes} jobs={} copy_ms={:.5} compute_ms={:.5}", jobs.len(), times[0][6], times[1][6]);
        }
        eprintln!("multi-copy hardware path executed: every destination byte and untouched gap verified");
    }
}
