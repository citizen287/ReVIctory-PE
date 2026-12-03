//! Isolated measurement of the translator's private LDS wave allocator.
//! All lanes currently add either a ticket width or zero; only the first
//! lane's returned value is broadcast. A first-lane-only candidate must
//! preserve a bijection of the entire group, including partial waves.

use super::*;

#[test]
#[ignore = "physical GPU wave-ticket correctness and measurement; no title needed"]
fn physical_wave_tickets_preserve_group_ids_and_measure_atomics() {
    const GROUPS: usize = 2048;
    let host = host().expect("physical adapter required");
    let mut rig = crate::inplace::Rig::new(&host.device).unwrap();
    for [x, y, z] in [[31,1,1], [33,1,1], [48,1,1], [64,1,1], [96,1,1], [128,1,1], [8,8,1], [4,4,4]] {
        let threads = x*y*z;
        let output = host.uav_buffer((GROUPS * threads * 4) as u64).unwrap();
        let mut shaders = Vec::new();
        for elected in [false, true] {
            let atomic = if elected {
                "uint old = 0u; [branch] if (rank == 0u) InterlockedAdd(counter, take, old);"
            } else {
                "uint old; InterlockedAdd(counter, rank == 0u ? take : 0u, old);"
            };
            let source = format!(r#"
RWByteAddressBuffer output : register(u0);
groupshared uint counter;
[RootSignature("UAV(u0)")]
[numthreads({x},{y},{z})]
void main(uint3 group : SV_GroupID, uint flat : SV_GroupIndex) {{
    if (flat == 0u) counter = 0u;
    GroupMemoryBarrierWithGroupSync();
    uint count = WaveActiveSum(1u);
    uint rank = WavePrefixSum(1u);
    uint take = count == 32u ? 32u : count << 16u;
    {atomic}
    uint found = WaveReadLaneFirst(old);
    uint base = count == 32u ? found & 65535u : {threads}u / 32u * 32u + (found >> 16u);
    output.Store((group.x * {threads}u + flat) * 4u, base + rank);
}}
"#);
            let code = crate::hlsl::dxc_compile("wave ticket measurement", &source).unwrap();
            // SAFETY: compiled code stays live through both creations.
            let (root, pso): (ID3D12RootSignature, ID3D12PipelineState) = unsafe {
                let root = host.device.CreateRootSignature(0, &code).unwrap();
                let pso = host.device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                    ..Default::default()
                }).unwrap();
                (root, pso)
            };
            shaders.push((root, pso));
        }
        let mut timings = [Vec::new(), Vec::new()];
        for round in 0..16 {
            for k in 0..2 {
                let variant = if round & 1 == 0 { k } else { 1 - k };
                let (root, pso) = &shaders[variant];
                // SAFETY: output covers all groups and lanes; Rig fences
                // each submission before the readback and next dispatch.
                let ms = rig.time(|list| unsafe {
                    list.SetComputeRootSignature(root);
                    list.SetPipelineState(pso);
                    list.SetComputeRootUnorderedAccessView(0, output.GetGPUVirtualAddress());
                    list.Dispatch(GROUPS as u32, 1, 1);
                }).unwrap();
                let bytes = rig.fetch(&output, 0, GROUPS * threads * 4).unwrap();
                for (group, bytes) in bytes.chunks_exact(threads * 4).enumerate() {
                    let mut ids: Vec<u32> = bytes.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect();
                    ids.sort_unstable();
                    assert_eq!(ids, (0..threads as u32).collect::<Vec<_>>(), "variant={variant} shape={x}x{y}x{z} group={group}");
                }
                if round > 2 { timings[variant].push(ms); }
            }
        }
        for t in &mut timings { t.sort_by(f64::total_cmp); }
        eprintln!("wave ticket measurement: shape={x}x{y}x{z} all_lanes_ms={:.5} elected_ms={:.5}", timings[0][6], timings[1][6]);
    }
    eprintln!("wave ticket hardware path executed: every group is a complete thread-ID bijection across eight shapes");
}
