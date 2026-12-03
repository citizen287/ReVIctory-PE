// Adapted from VIctory-xmem dbd059f8 (1eac3323): live GPU ordering regression.
    /// What the host GPU copied into a texture stays, level by level, when
    /// a list that asked for the texture's upload earlier is submitted
    /// after the copy's (`crate::texture::GpuWritten`). Two 8x8 textures of
    /// two levels the title fills, their memory one byte value all over,
    /// and a buffer of another value that the copies read.
    ///
    /// The baked one: a list reads it (which asks for its upload), a list
    /// recorded after that copies the buffer into both of its levels and
    /// is submitted first; the title memory changes; the first list is
    /// submitted. The texture holds what the copies wrote, not the memory.
    ///
    /// The streamed one: the same with a copy into the small level only.
    /// The small level holds what the copy wrote and the large one what
    /// the memory held when the first list was submitted; and a list
    /// recorded after the copy still brings the large level up to date.
    #[cfg(windows)]
    #[test]
    fn what_the_host_copied_in_is_kept_from_an_upload_asked_for_earlier() {
        use windows::Win32::Graphics::Direct3D12::*;
        let Some(host) = crate::host::host() else {
            return; // no host GPU here
        };
        if !crate::texture::prelude_uploads() { return; } // Opt-in GPU path; runners require the hardware marker.
        let null = std::ptr::null();
        let iid = &RESOURCE_IIDS[0];
        const COPY_DEST: u32 = 0x400;
        const RGBA8: u32 = 28;
        const COPIED: u8 = 0xaa;
        let committed = |desc: &ResourceDesc| {
            let mut made = null;
            assert_eq!(
                create_committed(
                    null,
                    &PROPERTIES,
                    0,
                    desc,
                    COPY_DEST,
                    null.cast(),
                    iid,
                    &mut made
                ),
                S_OK
            );
            made
        };
        let (baked, streamed, read_into) = (
            committed(&texture(8, 8, RGBA8, 2)),
            committed(&texture(8, 8, RGBA8, 2)),
            committed(&texture(8, 8, RGBA8, 1)),
        );
        let source = committed(&buffer(2048));
        let (data, _) = buffer_bytes(source).unwrap();
        // SAFETY: the buffer holds 2048 bytes.
        unsafe { data.write_bytes(COPIED, 2048) };
        // The title writes a texture's memory: every byte `value` (every
        // texel of every level then, however the layout places them).
        let fill = |image: This, value: u8| {
            let (memory, desc) = texture_memory(image).unwrap();
            let size = footprint(&desc).unwrap().size as usize;
            // SAFETY: the texture's own committed memory.
            unsafe { memory.cast_mut().write_bytes(value, size) };
        };

        let queue_iid = guid(
            0x0ec870a6,
            0x5d7e,
            0x4c22,
            [0x8c, 0xfc, 0x5b, 0xaa, 0xe0, 0x76, 0x16, 0xed],
        );
        let allocator_iid = guid(
            0x6102dee4,
            0xaf59,
            0x4b09,
            [0xb9, 0x99, 0xb4, 0x4d, 0x73, 0xf0, 0x9b, 0x24],
        );
        let list_iid = guid(
            0x5b160d0f,
            0xac1b,
            0x4185,
            [0x8b, 0xa8, 0xb3, 0xae, 0x42, 0xa5, 0xa4, 0x55],
        );
        let mut queue = null;
        let queue_desc = [0u32; 4];
        assert_eq!(
            crate::queue::create(null, queue_desc.as_ptr().cast(), &queue_iid, &mut queue),
            S_OK
        );
        let new_list = || {
            let (mut allocator, mut list) = (null, null);
            assert_eq!(
                crate::list::create_allocator(null, 0, &allocator_iid, &mut allocator),
                S_OK
            );
            assert_eq!(
                crate::list::create_list(null, 0, 0, allocator, null, &list_iid, &mut list),
                S_OK
            );
            list
        };
        #[repr(C)]
        struct Location {
            resource: This,
            kind: u32,
            footprint: PlacedFootprint,
        }
        let rows = |side: u32| PlacedFootprint {
            offset: 0,
            format: RGBA8,
            width: side,
            height: side,
            depth: 1,
            row_pitch: 256,
        };
        let level = |resource: This, level: u64| Location {
            resource,
            kind: 0,
            footprint: PlacedFootprint {
                offset: level,
                ..rows(0)
            },
        };
        type Copy =
            extern "system" fn(This, *const Location, u32, u32, u32, *const Location, *const u8);
        let copy = |list: This, to: &Location, from: &Location| {
            slot::<Copy>(list, 0x80)(list, to, 0, 0, 0, from, null.cast());
        };
        // Closes a list once its calls so far are translated: the order
        // the lists are recorded in here is the order our threads work
        // them out in (`crate::list::thin`).
        let close = |list: This| {
            assert_eq!(slot::<extern "system" fn(This) -> HRESULT>(list, 0x48)(list), S_OK);
            for recording in crate::list::thin::submitted(&[list]).iter() {
                recording.wait();
            }
        };
        // A list that reads `image`'s level 0 (into another texture): as a
        // copy's source it is brought up to date first, as for a draw.
        let reads = |image: This| {
            let list = new_list();
            copy(list, &level(read_into, 0), &level(image, 0));
            close(list);
            list
        };
        // A list that copies the buffer into `levels` of `image`.
        let copies = |image: This, levels: &[u64]| {
            let list = new_list();
            for &l in levels {
                let from = Location {
                    resource: source,
                    kind: 1,
                    footprint: rows(8 >> l),
                };
                copy(list, &level(image, l), &from);
            }
            close(list);
            list
        };
        // Submits a list and waits until it is on its way to the card:
        // what the title memory holds then is what its uploads read.
        let submit = |list: This| {
            slot::<extern "system" fn(This, u32, *const This)>(queue, 0x50)(queue, 1, &list);
            crate::queue::before_sync();
        };
        // The byte every texel of `image`'s level `l` holds on the host.
        let held = |image: This, l: u32| -> u8 {
            use windows::core::Interface;
            let side = 8usize >> l;
            let bytes = 256 * (side - 1) + 4 * side;
            let readback = host.read_back_buffer(bytes as u64).unwrap();
            let host_image = host_resource(image).unwrap();
            let back = host.new_list().unwrap();
            let out_to = Location {
                resource: readback.as_raw().cast_const().cast(),
                kind: 1,
                footprint: rows(side as u32),
            };
            let out_from = level(host_image.as_raw().cast_const().cast(), u64::from(l));
            // SAFETY: an open list, live resources, locations in the host
            // layout; the copy has run when the buffer is read (`execute`
            // waits), and the buffer holds `bytes` bytes.
            unsafe {
                if let Some((_, before)) = host_transition(image, 0x800) {
                    back.list.ResourceBarrier(&[crate::host::transition(
                        host_image,
                        D3D12_RESOURCE_STATES(before as i32),
                        D3D12_RESOURCE_STATE_COPY_SOURCE,
                    )]);
                }
                back.list.CopyTextureRegion(
                    (&raw const out_to).cast(),
                    0,
                    0,
                    0,
                    (&raw const out_from).cast(),
                    None,
                );
                back.close();
                host.execute(&[&back]);
                let mut mapped = std::ptr::null_mut();
                readback.Map(0, None, Some(&mut mapped)).unwrap();
                let read = std::slice::from_raw_parts(mapped.cast::<u8>(), bytes);
                let first = read[0];
                for row in 0..side {
                    assert!(
                        read[row * 256..][..4 * side].iter().all(|&b| b == first),
                        "level {l}, row {row}: one value"
                    );
                }
                readback.Unmap(0, None);
                first
            }
        };

        fill(baked, 0x11);
        let draws = reads(baked);
        let bake = copies(baked, &[0, 1]);
        submit(bake);
        fill(baked, 0x22);
        submit(draws);
        assert_eq!(
            (held(baked, 0), held(baked, 1)),
            (COPIED, COPIED),
            "the upload asked for before the bake landed over it"
        );

        fill(streamed, 0x11);
        let draws = reads(streamed);
        let small = copies(streamed, &[1]);
        submit(small);
        fill(streamed, 0x22);
        submit(draws);
        assert_eq!((held(streamed, 0), held(streamed, 1)), (0x22, COPIED));
        fill(streamed, 0x33);
        submit(reads(streamed));
        assert_eq!((held(streamed, 0), held(streamed, 1)), (0x33, COPIED));

        // A whole bake recorded in advance but submitted after a draw must
        // not suppress the draw's CPU upload. Recording is not ownership.
        let future = committed(&texture(8, 8, RGBA8, 2));
        fill(future, 0x44);
        let earlier_draw = reads(future);
        let future_bake = copies(future, &[0, 1]);
        submit(earlier_draw);
        assert_eq!((held(future, 0), held(future, 1)), (0x44, 0x44));
        submit(future_bake);
        assert_eq!((held(future, 0), held(future, 1)), (COPIED, COPIED));

        // Both lists in one queue call: each prelude belongs immediately
        // before its own title list, rather than before the whole batch.
        let combined = committed(&texture(8, 8, RGBA8, 2));
        fill(combined, 0x55);
        let draw = reads(combined);
        let small = copies(combined, &[1]);
        fill(combined, 0x66);
        let lists = [small, draw];
        slot::<extern "system" fn(This, u32, *const This)>(queue, 0x50)(queue, 2, lists.as_ptr());
        crate::queue::before_sync();
        assert_eq!((held(combined, 0), held(combined, 1)), (0x66, COPIED));
        if crate::asked_for!("VICTORY_BAKE_MIXED_MIPS") {
            // The synchronous character-material bake uses BAKING rather than
            // the ordinary draw path. Its mixed source must refresh CPU-owned
            // large mips while keeping the copied small mip unchanged.
            let bake_source = committed(&texture(8, 8, RGBA8, 2));
            fill(bake_source, 0x11);
            submit(copies(bake_source, &[1]));
            fill(bake_source, 0x77);
            assert!(crate::texture::bake_needs_cpu_levels(bake_source, 0));
            assert!(!crate::texture::bake_needs_cpu_levels(bake_source, 1));
            let bake_upload = host.new_list().unwrap();
            let was_baking = crate::texture::BAKING.replace(true);
            crate::texture::upload_from(&bake_upload, bake_source, 0);
            crate::texture::BAKING.set(was_baking);
            bake_upload.close();
            host.execute_sync_internal(&bake_upload);
            assert_eq!((held(bake_source, 0), held(bake_source, 1)), (0x77, COPIED),
                "a synchronous material bake skipped the CPU-owned large mip");
            // A later CPU update, after recording, must reach the very next
            // synchronous bake rather than waiting one draw behind it.
            fill(bake_source, 0x88);
            let later_upload = host.new_list().unwrap();
            let was_baking = crate::texture::BAKING.replace(true);
            crate::texture::upload_from(&later_upload, bake_source, 0);
            crate::texture::BAKING.set(was_baking);
            fill(bake_source, 0x99);
            later_upload.close();
            host.execute_sync_internal(&later_upload);
            assert_eq!((held(bake_source, 0), held(bake_source, 1)), (0x99, COPIED));
            assert!(!crate::texture::bake_needs_cpu_levels(baked, 0));
            eprintln!("GPU synchronous bake mip path executed: refreshed the CPU large mip and preserved the GPU small mip");
        }
        eprintln!("GPU mip ordering path executed: late bake kept both levels; streamed texture refreshed the large level and preserved the copied small level");
    }
