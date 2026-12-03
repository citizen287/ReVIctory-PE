//! Isolated measurements of the renderer's own compare shader. The inputs
//! are synthetic, and every candidate must preserve all 128 hash bits as
//! well as the packed change flags before its timing is useful.

use super::*;

const FINISH: &str = "    [loop]\n    for (uint i = 1u; i < 64u; ++i) {\n        h = (h ^ parts[i]) * uint4(0x01000193u, 0x9E3779B1u, 0x85EBCA77u, 0xC2B2AE3Du);\n        h = h.yzwx ^ (h >> 15);\n    }";

fn candidate(source: &str, grain: usize) -> String {
    assert!(source.contains(FINISH));
    if grain == 1 { return source.to_owned(); }
    let mix = |index: String| format!("        h = (h ^ parts[{index}]) * uint4(0x01000193u, 0x9E3779B1u, 0x85EBCA77u, 0xC2B2AE3Du);\n        h = h.yzwx ^ (h >> 15);\n");
    let mut finish = String::new();
    if grain == 64 {
        for i in 1..64 { finish.push_str(&mix(format!("{i}u"))); }
    } else {
        // Do the prefix first, then complete groups: no new branch or
        // out-of-bounds shared-memory read in the final group.
        for i in 1..grain { finish.push_str(&mix(format!("{i}u"))); }
        finish.push_str(&format!("    [loop]\n    for (uint i = {grain}u; i < 64u; i += {grain}u) {{\n"));
        for i in 0..grain { finish.push_str(&mix(format!("i + {i}u"))); }
        finish.push_str("    }");
    }
    source.replace(FINISH, &finish)
}

#[test]
fn reduction_candidates_visit_every_lane_once_in_the_original_order() {
    for grain in [1, 4, 8, 64] {
        let indices: Vec<_> = if grain == 64 { (1..64).collect() }
            else { (1..grain).chain((grain..64).step_by(grain).flat_map(|i| i..i + grain)).collect() };
        assert_eq!(indices, (1..64).collect::<Vec<_>>());
        for source in [CARD_COMPARE, CARD_COMPARE_BATCH] {
            let changed = candidate(source, grain);
            assert_eq!(changed.contains(FINISH), grain == 1);
            assert!(changed.contains("if (compare == 2u) hashes.Store4(piece * 16u, h);"));
        }
    }
}

#[test]
#[ignore = "isolated physical GPU compare-shader correctness and measurement; no title needed"]
fn physical_compare_reductions_preserve_hashes_and_measure_work() {
    const PIECES: usize = 64;
    const BYTES: usize = PIECES * 65536;
    const REPEATS: usize = 32;
    let host = host().expect("physical adapter required");
    let mut rig = crate::inplace::Rig::new(&host.device).unwrap();
    let now = host.uav_buffer(BYTES as u64).unwrap();
    let hashes = host.uav_buffer((PIECES * 16) as u64).unwrap();
    let differs = host.uav_buffer((PIECES * REPEATS * 4) as u64).unwrap();
    let bytes: Vec<u8> = (0..BYTES).map(|i| ((i.wrapping_mul(257) ^ (i >> 13)) as u8).wrapping_add(37)).collect();
    rig.store(&now, 0, &bytes).unwrap();
    let mut shaders = Vec::new();
    for grain in [1, 4, 8, 64] {
        let code = crate::hlsl::compile_compute("compare reduction measurement", &candidate(CARD_COMPARE, grain)).unwrap();
        // SAFETY: compiled shader/root bytes stay live through creation.
        let (root, pso): (ID3D12RootSignature, ID3D12PipelineState) = unsafe {
            let root = host.device.CreateRootSignature(0, &code).unwrap();
            let pso = host.device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            }).unwrap();
            (root, pso)
        };
        shaders.push((grain, root, pso));
    }
    let mut oracle = Vec::new();
    // Offset first pieces and short tails exercise lanes without loads.
    for (skew, size) in [(0, BYTES), (37, BYTES - 65536), (65520, 65536)] {
        let count = (size + skew).div_ceil(65536);
        for (grain, root, pso) in &shaders {
            // SAFETY: owned buffers cover every computed input/output piece;
            // Rig fences every dispatch before a readback or later reuse.
            rig.run(|list| unsafe {
                list.SetComputeRootSignature(root);
                list.SetPipelineState(pso);
                list.SetComputeRootShaderResourceView(1, now.GetGPUVirtualAddress());
                list.SetComputeRootUnorderedAccessView(2, hashes.GetGPUVirtualAddress());
                list.SetComputeRootUnorderedAccessView(3, differs.GetGPUVirtualAddress());
                let constants = [0u32, skew as u32, size as u32, count as u32, 0, 0];
                list.SetComputeRoot32BitConstants(0, 6, constants.as_ptr().cast(), 0);
                list.Dispatch(count as u32, 1, 1);
            }).unwrap();
            let result = rig.fetch(&hashes, 0, count * 16).unwrap();
            if *grain == 1 { oracle = result; } else { assert_eq!(result, oracle, "grain={grain} skew={skew} size={size}"); }
        }
    }
    // Restore full-span baseline hashes, then change every other piece.
    let (_, root, pso) = &shaders[0];
    let dispatch = |list: &ID3D12GraphicsCommandList, root: &ID3D12RootSignature, pso: &ID3D12PipelineState, mode: u32, repeats: usize| {
        // SAFETY: buffers and constants cover full pieces; compares write
        // disjoint outputs and read stable hashes throughout this list.
        unsafe {
            list.SetComputeRootSignature(root);
            list.SetPipelineState(pso);
            list.SetComputeRootShaderResourceView(1, now.GetGPUVirtualAddress());
            list.SetComputeRootUnorderedAccessView(2, hashes.GetGPUVirtualAddress());
            list.SetComputeRootUnorderedAccessView(3, differs.GetGPUVirtualAddress());
            for i in 0..repeats {
                let constants = [0u32, 0, BYTES as u32, PIECES as u32, (i * PIECES * 4) as u32, mode];
                list.SetComputeRoot32BitConstants(0, 6, constants.as_ptr().cast(), 0);
                list.Dispatch(PIECES as u32, 1, 1);
            }
        }
    };
    rig.run(|list| dispatch(list, root, pso, 0, 1)).unwrap();
    for piece in (0..PIECES).step_by(2) { rig.store(&now, (piece * 65536 + 123) as u64, &[0xa5, 0x5a, 0xe7, 0x19]).unwrap(); }
    let mut flags = Vec::new();
    let mut timings = vec![Vec::new(); shaders.len()];
    for round in 0..32 {
        // Alternate order to expose warmup/order effects.
        for k in 0..shaders.len() {
            let index = if round % 2 == 0 { k } else { shaders.len() - 1 - k };
            let (grain, root, pso) = &shaders[index];
            let ms = rig.time(|list| dispatch(list, root, pso, 1, REPEATS)).unwrap();
            if round > 2 { timings[index].push(ms); }
            let got = rig.fetch(&differs, 0, PIECES * REPEATS * 4).unwrap();
            if flags.is_empty() { flags = got.clone(); }
            assert_eq!(got, flags, "all folded bits and flags, grain={grain}");
            for (i, word) in got.chunks_exact(4).enumerate() {
                assert_eq!(u32::from_le_bytes(word.try_into().unwrap()) & 1, u32::from(i % 2 == 0));
            }
        }
    }
    for ((grain, _, _), mut times) in shaders.into_iter().zip(timings) {
        times.sort_by(f64::total_cmp);
        eprintln!("compare reduction measurement: grain={grain} median_ms={:.4} min_ms={:.4} pieces={PIECES} repeats={REPEATS}", times[times.len()/2], times[0]);
    }
    eprintln!("compare reduction hardware path executed: all 128 hash bits, edge pieces and change flags agree");
}
