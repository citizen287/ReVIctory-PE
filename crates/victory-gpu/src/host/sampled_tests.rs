//! GDKX-guided measurement of texture feedback's branch structure. These
//! synthetic shaders preserve the layer's read-before-atomic-OR protocol;
//! the complete bitmap and an independent per-lane output are checked on
//! the physical adapter. This experiment does not enable a production path.

use super::*;

const WORDS: usize = 1 << 17;
const GROUPS: usize = 2048;
const SITES: usize = 61;

fn source(combined: bool) -> String {
    let mark = if combined {
        "bool missing = (marks.Load(byte) & bit) == 0u;\n        bool first = WaveIsFirstLane();\n        [branch] if (missing && (per_lane != 0u || first)) { uint old; marks.InterlockedOr(byte, bit, old); }"
    } else {
        "[branch] if (per_lane != 0u || WaveIsFirstLane()) {\n            [branch] if ((marks.Load(byte) & bit) == 0u) { uint old; marks.InterlockedOr(byte, bit, old); }\n        }"
    };
    format!(r#"
#define RS "RootConstants(num32BitConstants=2, b0), UAV(u0), UAV(u1)"
cbuffer Settings : register(b0) {{ uint per_lane; uint divergent; }};
RWByteAddressBuffer marks : register(u0);
RWByteAddressBuffer output : register(u1);
[RootSignature(RS)]
[numthreads(64, 1, 1)]
void main(uint3 group : SV_GroupID, uint lane : SV_GroupIndex) {{
    uint value = 0u;
    [branch] if (divergent == 0u || (lane & 7u) >= 3u) {{
        [unroll] for (uint site = 0u; site < {SITES}u; ++site) {{
            uint index = (group.x * 193u + site * 65521u + (per_lane != 0u ? lane * 8191u : 0u)) & 4194303u;
            uint byte = (index >> 5u) * 4u;
            uint bit = 1u << (index & 31u);
            {mark}
            value = value * 16777619u ^ index;
        }}
    }}
    output.Store((group.x * 64u + lane) * 4u, value);
}}
"#)
}

#[test]
#[ignore = "physical GPU sampled-feedback branch measurement; no title needed"]
fn physical_feedback_branches_preserve_every_bit_and_measure_work() {
    let host = host().expect("physical adapter required");
    let mut rig = crate::inplace::Rig::new(&host.device).unwrap();
    let marks = host.uav_buffer((WORDS * 4) as u64).unwrap();
    let output = host.uav_buffer((GROUPS * 64 * 4) as u64).unwrap();
    let mut shaders = Vec::new();
    for combined in [false, true] {
        let code = crate::hlsl::dxc_compile("sampled feedback branches", &source(combined)).unwrap();
        // SAFETY: compiled bytecode stays live through both creations.
        let (root, pso): (ID3D12RootSignature, ID3D12PipelineState) = unsafe {
            let root = host.device.CreateRootSignature(0, &code).unwrap();
            let pso = host.device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                ..Default::default()
            }).unwrap();
            (root, pso)
        };
        shaders.push((combined, root, pso));
    }
    for per_lane in [0u32, 1] {
        for divergent in [0u32, 1] {
            for fill in [0u32, 0x55555555, u32::MAX] {
                let initial = vec![fill; WORDS];
                let mut want = initial.clone();
                let mut values = Vec::with_capacity(GROUPS * 64);
                for group in 0..GROUPS as u32 {
                    for lane in 0..64u32 {
                        let mut value = 0u32;
                        if divergent == 0 || lane & 7 >= 3 {
                            for site in 0..SITES as u32 {
                                let index = (group * 193 + site * 65521 + if per_lane != 0 { lane * 8191 } else { 0 }) & 4194303;
                                want[index as usize >> 5] |= 1 << (index & 31);
                                value = value.wrapping_mul(16777619) ^ index;
                            }
                        }
                        values.push(value);
                    }
                }
                let as_bytes = |words: &[u32]| words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>();
                let want = as_bytes(&want);
                let values = as_bytes(&values);
                let initial = as_bytes(&initial);
                let mut times = [Vec::new(), Vec::new()];
                for round in 0..12 {
                    for k in 0..2 {
                        let index = if round & 1 == 0 { k } else { 1 - k };
                        let (_, root, pso) = &shaders[index];
                        rig.store(&marks, 0, &initial).unwrap();
                        // SAFETY: both UAVs cover all computed addresses;
                        // Rig fences completion before upload or readback.
                        let ms = rig.time(|list| unsafe {
                            list.SetComputeRootSignature(root);
                            list.SetPipelineState(pso);
                            let constants = [per_lane, divergent];
                            list.SetComputeRoot32BitConstants(0, 2, constants.as_ptr().cast(), 0);
                            list.SetComputeRootUnorderedAccessView(1, marks.GetGPUVirtualAddress());
                            list.SetComputeRootUnorderedAccessView(2, output.GetGPUVirtualAddress());
                            list.Dispatch(GROUPS as u32, 1, 1);
                        }).unwrap();
                        assert_eq!(rig.fetch(&marks, 0, WORDS * 4).unwrap(), want, "bitmap variant={index} per_lane={per_lane} divergent={divergent} fill={fill:x}");
                        assert_eq!(rig.fetch(&output, 0, GROUPS * 64 * 4).unwrap(), values, "output variant={index}");
                        if round > 2 { times[index].push(ms); }
                    }
                }
                for time in &mut times { time.sort_by(f64::total_cmp); }
                eprintln!("feedback branches: per_lane={per_lane} divergent={divergent} fill={fill:08x} nested_ms={:.5} combined_ms={:.5}", times[0][4], times[1][4]);
            }
        }
    }
    eprintln!("sampled feedback hardware path executed: complete bitmap and every lane agree across 12 cases");
}
