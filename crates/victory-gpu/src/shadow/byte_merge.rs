//! Three-way GPU readback merge, adapted from eikkapine/jaxe a60ac138.
//! The unchanged scalar implementation is the oracle and non-AVX2 fallback.
//! A 32-byte compare skips unchanged GPU chunks without reading or storing
//! title memory. Changed bytes update the reference and title; CPU-only
//! writes survive. The immutable GPU snapshot is never written.

pub(super) fn merge(now: &[u8], held: &mut [u8], title: &mut [u8]) -> bool {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: runtime feature check confirmed AVX2 support.
        return unsafe { merge_avx2(now, held, title) };
    }
    scalar(now, held, title)
}

pub(super) fn scalar(now: &[u8], held: &mut [u8], title: &mut [u8]) -> bool {
    let mut differs = 0u8;
    for ((n, h), t) in now.iter().zip(held.iter_mut()).zip(title.iter_mut()) {
        let wrote = if *n != *h { 0xffu8 } else { 0 };
        let merged = (*t & !wrote) | (*n & wrote);
        differs |= merged ^ *t;
        *t = merged;
        *h = (*h & !wrote) | (*n & wrote);
    }
    differs != 0
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn merge_avx2(now: &[u8], held: &mut [u8], title: &mut [u8]) -> bool {
    use std::arch::x86_64::*;

    let n = now.len().min(held.len()).min(title.len());
    let mut i = 0usize;
    let mut differences = _mm256_setzero_si256();
    let np = now.as_ptr();
    let hp = held.as_mut_ptr();
    let tp = title.as_mut_ptr();
    // Large, fully GPU-changed streams measured faster with the compiler's
    // branchless scalar loop on this CPU. Sample a bounded prefix before
    // choosing it; either path has exactly the same byte merge semantics.
    if n >= 4096 && [0, (n / 2) & !31, n - 32].into_iter().all(|at| {
        // SAFETY: the branch has at least 4 KiB in every slice. Samples
        // at its start, middle and last 32 bytes are all in bounds.
        unsafe {
            let a = _mm256_loadu_si256(np.add(at).cast::<__m256i>());
            let b = _mm256_loadu_si256(hp.add(at).cast::<__m256i>());
            _mm256_movemask_epi8(_mm256_cmpeq_epi8(a, b)) == 0
        }
    }) {
        return scalar(now, held, title);
    }

    while i + 32 <= n {
        // SAFETY: `i + 32 <= n` keeps all unaligned 32-byte loads/stores in bounds.
        unsafe {
            let v_n = _mm256_loadu_si256(np.add(i).cast::<__m256i>());
            let v_h = _mm256_loadu_si256(hp.add(i).cast::<__m256i>());
            let eq = _mm256_cmpeq_epi8(v_n, v_h);
            if _mm256_movemask_epi8(eq) == -1 {
                i += 32;
                continue;
            }
            let v_t = _mm256_loadu_si256(tp.add(i).cast::<__m256i>());
            let merged = _mm256_blendv_epi8(v_n, v_t, eq);
            // Reduce differences once after the loop instead of a second
            // movemask and data-dependent store branch for every vector.
            differences = _mm256_or_si256(differences, _mm256_xor_si256(merged, v_t));
            _mm256_storeu_si256(tp.add(i).cast::<__m256i>(), merged);
            _mm256_storeu_si256(hp.add(i).cast::<__m256i>(), v_n);
        }
        i += 32;
    }
    let mut any_diff = _mm256_testz_si256(differences, differences) == 0;
    if i < n {
        any_diff |= scalar(&now[i..n], &mut held[i..n], &mut title[i..n]);
    }
    any_diff
}

#[cfg(test)]
mod tests {
    use super::*;
    // Independent byte oracle: only GPU changes replace the CPU's value.
    fn oracle(now: &[u8], held: &mut [u8], title: &mut [u8]) -> bool {
        let mut changed = false;
        for i in 0..now.len().min(held.len()).min(title.len()) {
            if now[i] != held[i] {
                changed |= title[i] != now[i];
                title[i] = now[i];
                held[i] = now[i];
            }
        }
        changed
    }
    fn check(now: &[u8], held: &mut [u8], title: &mut [u8]) {
        let saved = now.to_vec();
        let (mut h, mut t) = (held.to_vec(), title.to_vec());
        let expected = oracle(now, &mut h, &mut t);
        assert_eq!(merge(now, held, title), expected);
        assert_eq!(held, h); assert_eq!(title, t); assert_eq!(now, saved);
    }
    #[test]
    fn vector_merge_matches_byte_oracle_at_every_alignment_and_tail() {
        for len in (0usize..100).chain([127, 128, 129, 255, 256, 257, 4095, 4096, 4097, 65536]) {
            for skew in 0..32 {
                let n: Vec<u8> = (0..len + 96).map(|i| (i.wrapping_mul(73) >> 3) as u8).collect();
                let mut h = n.clone(); let mut t = n.clone();
                for i in 0..h.len() { if i % 5 == 0 { h[i] ^= 0x81; } if i % 7 == 0 { t[i] ^= 0x42; } }
                let (mut eh, mut et) = (h.clone(), t.clone());
                let hs = 31 - skew; let ts = (skew * 7) % 32;
                let expected = oracle(&n[skew..skew + len], &mut eh[hs..hs + len], &mut et[ts..ts + len]);
                assert_eq!(merge(&n[skew..skew + len], &mut h[hs..hs + len], &mut t[ts..ts + len]), expected);
                assert_eq!((h, t), (eh, et), "len={len}, skew={skew}");
            }
        }
    }
    #[test]
    fn unequal_slices_keep_all_bytes_outside_the_common_prefix() {
        for sizes in [[0,64,65], [65,0,64], [64,65,0], [95,33,80], [129,130,128], [67,65,66]] {
            let n = vec![0x61; sizes[0]]; let mut h = vec![0x31; sizes[1]]; let mut t = vec![0x21; sizes[2]];
            check(&n, &mut h, &mut t);
        }
    }
    #[test]
    fn gpu_and_cpu_changes_remain_distinct_across_repeated_merges() {
        let mut now = vec![0; 1024]; let mut held = now.clone(); let mut title = now.clone();
        for round in 0..256 {
            for i in 0..now.len() { if i % 3 == 0 { now[i] = round as u8; } else { title[i] = round as u8 ^ 0x87; } }
            check(&now, &mut held, &mut title);
            assert!(!merge(&now, &mut held, &mut title));
            for i in 0..now.len() { assert_eq!(title[i], if i % 3 == 0 { now[i] } else { round as u8 ^ 0x87 }); }
        }
    }
    #[test]
    fn every_byte_value_and_change_mask_preserves_cpu_only_bytes() {
        for value in 0..=255u8 {
            for mask in 0..=255u8 {
                let n = [value; 64]; let mut h = n; let mut t = [value ^ 0xaa; 64];
                for i in 0..h.len() { if mask & (1 << (i % 8)) != 0 { h[i] ^= 0xff; } }
                check(&n, &mut h, &mut t);
            }
        }
    }
    #[test]
    fn dense_probe_edges_and_unsampled_holes_preserve_every_byte() {
        for len in [4096usize, 65536, 1048579] {
            let n = vec![0x61; len];
            for mask in 0..8 {
                let mut h = vec![0x31; len]; let mut t = vec![0x21; len];
                for (bit, at) in [0, (len / 2) & !31, len - 32].into_iter().enumerate() {
                    if mask & (1 << bit) != 0 { h[at + 15] = n[at + 15]; }
                }
                h[129] = n[129]; t[129] = 0xe7; // CPU-only write outside the probes.
                check(&n, &mut h, &mut t);
                assert_eq!(t[129], 0xe7);
            }
        }
    }

}
