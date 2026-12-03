//! Production reserved-texture creation and tile uploads on the physical
//! NVIDIA/Proton stack. The older tiles rig requires the Windows debug
//! layer; this separate probe requires the Vulkan validation layer instead.
//! No title data, shader rewrites, or default residency changes are involved.

use super::*;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter1, IDXGIFactory4};

const LEVELS: usize = 11;
const EACH: usize = 32;
const ALL: u32 = (1 << LEVELS) - 1;

struct Item {
    texture: ID3D12Resource,
    tiled: crate::tiles::Tiled,
    upload: ID3D12Resource,
    mapped: usize,
    back: ID3D12Resource,
    footprints: Vec<D3D12_PLACED_SUBRESOURCE_FOOTPRINT>,
    rows: Vec<u32>,
    widths: Vec<u64>,
    total: u64,
}

impl Drop for Item {
    fn drop(&mut self) {
        // SAFETY: all commands using the item were synchronously fenced;
        // no pointer into this upload mapping survives its owner.
        unsafe { self.upload.Unmap(0, None) };
    }
}

fn sub(resource: &ID3D12Resource, level: usize) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: a borrowed COM pointer retained by the caller, never
        // released by this ManuallyDrop field of the copy location.
        pResource: unsafe { std::mem::transmute_copy(resource) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: level as u32 },
    }
}

fn placed(resource: &ID3D12Resource, footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        // SAFETY: the same borrowed-pointer lifetime as sub().
        pResource: unsafe { std::mem::transmute_copy(resource) },
        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
    }
}

fn byte(item: usize, phase: usize, level: usize, row: usize, column: usize) -> u8 {
    (item * 73 + phase * 19 + level * 31 + row * 11 + column * 7) as u8
}

#[test]
#[ignore = "physical NVIDIA/Proton mip readback with VK_LAYER_KHRONOS_validation; no title needed"]
fn production_reserved_mips_preserve_every_loaded_byte() {
    // Wine consumes native Vulkan variables before constructing the Windows
    // environment. The runner requests the layer, checks its loader insertion
    // message, and rejects every validation error; this marker gates that rig.
    assert!(crate::asked_for!("VICTORY_MIP_VALIDATION"), "run through the Vulkan validation fixture runner");
    let host = crate::host::host().expect("physical host required");
    let device = &host.device;
    // SAFETY: query the adapter of this live device, not a separately
    // selected default adapter which could name different hardware.
    let adapter = unsafe {
        let factory: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).expect("DXGI factory");
        let adapter: IDXGIAdapter1 = factory.EnumAdapterByLuid(device.GetAdapterLuid()).expect("device adapter");
        adapter.GetDesc1().expect("physical adapter description")
    };
    assert_eq!(adapter.VendorId, 0x10de, "NVIDIA comparison fixture");
    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
    // SAFETY: a sized, writable feature-query output.
    unsafe { device.CheckFeatureSupport(D3D12_FEATURE_D3D12_OPTIONS, (&raw mut options).cast(), size_of_val(&options) as u32) }
        .expect("tiled resource tier query");
    assert!(options.TiledResourcesTier.0 >= 2, "defined null tile reads/writes required");
    let mut items = Vec::new();
    for format in [DXGI_FORMAT_BC1_UNORM, DXGI_FORMAT_BC3_UNORM, DXGI_FORMAT_BC5_UNORM, DXGI_FORMAT_BC7_UNORM] {
        for _ in 0..EACH {
            let desc = ResourceDesc {
                dimension: 3, alignment: 0, width: 1024, height: 1024,
                depth_or_array_size: 1, mip_levels: LEVELS as u16,
                format: format.0 as u32, sample_count: 1, sample_quality: 0, layout: 0, flags: 0,
            };
            assert!(fills(&desc));
            let texture = host_texture_as(&desc, 0, std::ptr::null(), true, None).expect("production reserved texture").0;
            let tiled = crate::tiles::Tiled::make(device, &texture, LEVELS as u32).expect("production tile description");
            let mut footprints = vec![D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default(); LEVELS];
            let mut rows = vec![0; LEVELS];
            let mut widths = vec![0; LEVELS];
            let mut total = 0;
            // SAFETY: LEVELS output entries and a live texture descriptor.
            unsafe {
                let pc_desc = texture.GetDesc();
                assert_eq!(pc_desc.Layout, D3D12_TEXTURE_LAYOUT_64KB_UNDEFINED_SWIZZLE);
                device.GetCopyableFootprints(&pc_desc, 0, LEVELS as u32, 0,
                    Some(footprints.as_mut_ptr()), Some(rows.as_mut_ptr()), Some(widths.as_mut_ptr()), Some(&raw mut total));
            }
            let (upload, mapped) = host.upload_buffer_own(total).expect("fixture upload");
            let back = host.read_back_buffer(total).expect("fixture readback");
            items.push(Item { texture, tiled, upload, mapped: mapped as usize, back, footprints, rows, widths, total });
        }
    }
    let baseline = host.video_memory().expect("GPU counters")[1];
    let mut usage = Vec::new();
    let mut checked = 0u64;
    for (phase, (held, room)) in [(ALL & !7, false), (ALL & !7, true), (ALL & !1, true), (ALL, true), (ALL & !7, true)].into_iter().enumerate() {
        for (index, item) in items.iter().enumerate() {
            let (_, missing) = item.tiled.uploaded_on(host.queue(), device, &item.texture, held, room);
            assert_eq!(missing, !room);
            assert_eq!(item.tiled.first_shown(), if room { Some(held.trailing_zeros()) } else { None });
            for level in 0..LEVELS {
                let f = item.footprints[level];
                let pitch = f.Footprint.RowPitch as usize;
                for row in 0..item.rows[level] as usize {
                    // SAFETY: the mapped upload covers all returned footprints.
                    // Only its own logical row bytes are used by GPU copies.
                    let dest = unsafe { std::slice::from_raw_parts_mut(
                        (item.mapped as *mut u8).add(f.Offset as usize + row * pitch), item.widths[level] as usize) };
                    for (column, value) in dest.iter_mut().enumerate() {
                        *value = if held & (1 << level) != 0 { byte(index, phase, level, row, column) } else { 0 };
                    }
                }
            }
        }
        let list = host.new_list().expect("fixture list");
        // SAFETY: disjoint resources and in-bounds footprints. Tile mappings
        // were issued on this same host queue before this list. All owners
        // and CPU mappings remain live until host.execute completes its fence.
        unsafe {
            for item in &items {
                list.list.ResourceBarrier(&[crate::host::transition(&item.texture, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST)]);
                for level in 0..LEVELS {
                    list.list.CopyTextureRegion(&sub(&item.texture, level), 0, 0, 0, &placed(&item.upload, item.footprints[level]), None);
                }
                list.list.ResourceBarrier(&[crate::host::transition(&item.texture, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
                for level in 0..LEVELS {
                    list.list.CopyTextureRegion(&placed(&item.back, item.footprints[level]), 0, 0, 0, &sub(&item.texture, level), None);
                }
                list.list.ResourceBarrier(&[crate::host::transition(&item.texture, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON)]);
            }
        }
        list.close();
        host.execute(&[&list]);
        for (index, item) in items.iter().enumerate() {
            // SAFETY: the host queue completed every copy into this sized
            // readback. Padding is excluded; every compressed row byte is checked.
            unsafe {
                let mut data = std::ptr::null_mut();
                item.back.Map(0, None, Some(&mut data)).expect("readback mapping");
                for level in 0..LEVELS {
                    let f = item.footprints[level];
                    for row in 0..item.rows[level] as usize {
                        let at = f.Offset as usize + row * f.Footprint.RowPitch as usize;
                        assert!(at + item.widths[level] as usize <= item.total as usize);
                        let actual = std::slice::from_raw_parts(data.cast::<u8>().add(at), item.widths[level] as usize);
                        for (column, &value) in actual.iter().enumerate() {
                            let expected = if room && held & (1 << level) != 0 { byte(index, phase, level, row, column) } else { 0 };
                            assert_eq!(value, expected, "phase {phase}, item {index}, mip {level}, row {row}, byte {column}");
                        }
                        checked += actual.len() as u64;
                    }
                }
                item.back.Unmap(0, Some(&D3D12_RANGE { Begin: 0, End: 0 }));
            }
        }
        usage.push(host.video_memory().unwrap()[1].saturating_sub(baseline));
        eprintln!("production mip phase {phase}: {checked} bytes checked, tiles_bytes={}, local_delta={}", crate::tiles::given_total(), usage[phase]);
    }
    assert!(usage[1] < usage[3], "partial residency must consume less VRAM than all loaded mips");
    eprintln!("production reserved mip GPU oracle executed: 128 textures, BC1/BC3/BC5/BC7, five arrivals/pressure/shrink phases, {checked} bytes checked, partial_local={} full_local={}", usage[1], usage[3]);
}
