//! BC7 index packing: sixteen independent four-bit lanes,
//! followed by one extraction that removes the anchor bits. The decoder's
//! signed index values are masked exactly as in its scalar bit writer.

#[cfg(test)]
thread_local! { pub(super) static FORCE_SCALAR: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

#[cfg(target_arch = "x86_64")]
pub(super) fn available() -> bool {
    #[cfg(test)]
    if FORCE_SCALAR.get() { return false; }
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        // Restrict this dispatch to the CPU vendor measured here until the
        // extraction path has also been measured on other vendors.
        let vendor = std::arch::x86_64::__cpuid(0);
        vendor.ebx == u32::from_le_bytes(*b"Genu") && vendor.edx == u32::from_le_bytes(*b"ineI")
            && vendor.ecx == u32::from_le_bytes(*b"ntel")
            && is_x86_feature_detected!("ssse3") && is_x86_feature_detected!("bmi2")
    })
}

#[cfg(all(test, not(target_arch = "x86_64")))]
pub(super) fn available() -> bool { false }

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3,bmi2")]
pub(super) unsafe fn packed(ix: &[i16; 16], bits: u32, anchors: u16) -> u64 {
    use std::arch::x86_64::*;
    // SAFETY: both unaligned loads cover eight elements of the input; the
    // caller checks SSSE3/BMI2 and bits is in 2..=4. Mask before saturating
    // packs so negative indices retain their low four bits.
    unsafe {
        let nibble = _mm_set1_epi16(15);
        let low = _mm_and_si128(_mm_loadu_si128(ix.as_ptr().cast()), nibble);
        let high = _mm_and_si128(_mm_loadu_si128(ix.as_ptr().add(8).cast()), nibble);
        let bytes = _mm_packus_epi16(low, high);
        let pairs = _mm_maddubs_epi16(bytes, _mm_set1_epi16(0x1001));
        let nibbles = _mm_cvtsi128_si64(_mm_packus_epi16(pairs, _mm_setzero_si128())) as u64;
        let full = match bits { 2 => 0x3333_3333_3333_3333, 3 => 0x7777_7777_7777_7777, _ => u64::MAX };
        let removed = _pdep_u64(u64::from(anchors), 0x1111_1111_1111_1111) << (bits - 1);
        _pext_u64(nibbles, full & !removed)
    }
}

#[cfg(all(test, target_arch = "x86_64"))]
mod tests {
    use super::packed;
    use crate::bcpack::{Bits, bc7_pack_indices_scalar};

    fn supported() -> bool { is_x86_feature_detected!("ssse3") && is_x86_feature_detected!("bmi2") }

    fn reference(ix: &[i16; 16], bits: u32, anchors: u16) -> (u64, u32) {
        let (mut value, mut shift) = (0u64, 0u32);
        for (i, index) in ix.iter().enumerate() {
            let n = bits - u32::from((anchors >> i) & 1);
            value |= (u64::from(*index as u16) & ((1 << n) - 1)) << shift;
            shift += n;
        }
        (value, shift)
    }

    #[test]
    fn every_anchor_mask_and_bit_width_matches_scalar_packing() {
        if !supported() { return; }
        let mut random = 0x517a_19b3_d42cu64;
        for bits in 2..=4 {
            for anchors in 0..=u16::MAX {
                let ix = std::array::from_fn(|_| {
                    random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
                    (random >> 32) as i16
                });
                // SAFETY: CPU features checked and every tested width is valid.
                assert_eq!(unsafe { packed(&ix, bits, anchors) }, reference(&ix, bits, anchors).0);
            }
        }
    }

    #[test]
    fn packed_write_preserves_both_words_across_the_64_bit_boundary() {
        if !supported() { return; }
        for bits in 2..=4 {
            for anchors in [1, 3, 0x8001, 0x1235, 0xffff] {
                for sign in [0, -1, i16::MIN, i16::MAX] {
                    let ix = std::array::from_fn(|i| sign ^ (i * 7919) as i16);
                    let (value, count) = reference(&ix, bits, anchors);
                    for at in 0..=128 - count {
                        let mut old = Bits { lo: 0x1234_5678_9876_5432, hi: 0xa5a5_3141_5926_5358, at };
                        let mut new = Bits { lo: old.lo, hi: old.hi, at };
                        bc7_pack_indices_scalar(&mut old, &ix, bits, anchors);
                        // SAFETY: CPU features and input widths checked above.
                        let candidate = unsafe { packed(&ix, bits, anchors) };
                        assert_eq!(candidate, value);
                        new.put_unmasked(candidate, count);
                        assert_eq!((new.lo, new.hi, new.at), (old.lo, old.hi, old.at));
                    }
                }
            }
        }
    }

    #[test]
    #[ignore = "BC7 packing CPU measurement, no game or GPU needed"]
    fn measure_scalar_and_packed_indices() {
        if !supported() { return; }
        let input: Vec<_> = (0..1024usize).map(|i| {
            let bits = 2 + (i % 3) as u32;
            let anchors = 1 | (1u16 << (i % 16));
            let ix = std::array::from_fn(|p| (i.wrapping_mul(7919) ^ (p * 3571)) as i16);
            (ix, bits, anchors)
        }).collect();
        let mut samples = [Vec::new(), Vec::new()];
        for round in 0..9 {
            for offset in 0..2 {
                let variant = (round + offset) % 2;
                let start = std::time::Instant::now();
                let mut checksum = 0u64;
                for _ in 0..256 {
                    for (ix, bits, anchors) in std::hint::black_box(&input) {
                        let mut w = Bits { lo: 0, hi: 0, at: 64 };
                        if variant == 0 { bc7_pack_indices_scalar(&mut w, ix, *bits, *anchors); }
                        else {
                            // SAFETY: CPU features checked and input widths are 2..=4.
                            let value = unsafe { packed(ix, *bits, *anchors) };
                            w.put_unmasked(value, 16 * bits - anchors.count_ones());
                        }
                        checksum ^= std::hint::black_box(w.hi);
                    }
                }
                std::hint::black_box(checksum);
                samples[variant].push(start.elapsed().as_secs_f64() * 1000.0);
            }
        }
        for sample in &mut samples { sample.sort_by(f64::total_cmp); }
        println!("BC7 index packing 262144 sets: scalar_ms={:.3} packed_ms={:.3}", samples[0][4], samples[1][4]);
    }
}
