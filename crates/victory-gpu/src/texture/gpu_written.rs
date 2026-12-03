//! Per-host-copy mip ownership. Adapted from VIctory-xmem dbd059f8
//! (1eac3323), with the whole-from shortcut based on submission order.
//! No title bytes, cache, or resource-pointer ownership table lives here.

use windows::Win32::Graphics::Direct3D12::*;

/// What lists' copies and resolves write of a host copy on the host GPU, a
/// bit for each subresource: title memory never has those bytes (on the
/// console the GPU wrote that memory itself), so an upload from title
/// memory over them puts back whatever the memory held before.
///
/// Lists are recorded concurrently and executed in submission order. A
/// recorded copy identifies the levels it will write, but only a submitted
/// copy suppresses uploads: a draw submitted before a future bake must still
/// see its CPU data. This differs from xmem's recorded-whole shortcut.
///
/// It is kept with the host copy, which the lists that name it hold: no
/// table to lock or to clear, and a texture the title makes where a
/// released one was starts with nothing written. The bits are never taken
/// back, as a texture the host copied into was never uploaded again.
///
/// shortcut: a copy into part of a level counts as the whole level. Of a
/// host copy of more than 64 subresources (long arrays) nothing is told
/// apart: it is left alone whole once a copy into it is recorded, as
/// before, and the existing coarse prelude guards protect older uploads.
pub(crate) struct GpuWritten {
    /// Whether a recorded copy/resolve has supplied ownership information.
    recorded: std::sync::atomic::AtomicBool,
    /// Those of them whose lists were submitted.
    submitted: std::sync::atomic::AtomicU64,
    /// The first level from which on `submitted` has every level of every
    /// layer; `levels`: none. (Asked for every use of the texture by a
    /// draw, so worked out when its list is submitted.)
    whole_from: std::sync::atomic::AtomicU32,
    /// The levels of a layer and the layers (a volume's slices are one):
    /// level `l` of layer `a` is subresource `a * levels + l`.
    levels: u32,
    layers: u32,
}

const _: () = assert!(std::mem::size_of::<GpuWritten>() <= 24);

impl GpuWritten {
    /// Of a host texture described by `d`, with nothing written.
    pub(crate) fn of(d: &D3D12_RESOURCE_DESC) -> GpuWritten {
        let levels = u32::from(d.MipLevels).max(1);
        GpuWritten {
            recorded: Default::default(),
            submitted: Default::default(),
            whole_from: std::sync::atomic::AtomicU32::new(levels),
            levels,
            layers: if d.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D {
                1
            } else {
                u32::from(d.DepthOrArraySize).max(1)
            },
        }
    }

    /// Every subresource; 0 if there are more than 64.
    fn all(&self) -> u64 {
        match self.levels * self.layers {
            count @ ..=64 => low_bits(count as usize),
            _ => 0,
        }
    }

    /// A list records a copy or resolve into subresource `sub` (`None`:
    /// into every one). Returns the bits to [`GpuWritten::submit`] when
    /// that list is submitted; 0 if there is nothing to keep of it.
    pub(crate) fn record(&self, sub: Option<u32>) -> u64 {
        use std::sync::atomic::Ordering::Relaxed;
        let all = self.all();
        let written = match sub {
            None => all,
            Some(sub) if sub < self.levels * self.layers => {
                all & 1u64.checked_shl(sub).unwrap_or(0)
            }
            // Another plane's (a planar format's second): uploads bring
            // plane 0 only.
            Some(_) => 0,
        };
        if written == 0 {
            return 0;
        }
        self.recorded.store(true, Relaxed);
        written
    }

    /// The list that recorded copies or resolves into `written`
    /// ([`GpuWritten::record`]) is submitted.
    pub(crate) fn submit(&self, written: u64) {
        if self.all() == 0 { return; }
        use std::sync::atomic::Ordering::Relaxed;
        let now = self.submitted.fetch_or(written, Relaxed) | written;
        let mut from = self.levels;
        while from > 0 && (0..self.layers).all(|a| now & (1 << (a * self.levels + from - 1)) != 0) {
            from -= 1;
        }
        self.whole_from.fetch_min(from, Relaxed);
    }

    /// Of the `count` subresources from `first` on, those that copies and
    /// resolves of submitted lists wrote: a bit each, the first one's bit 0.
    pub(crate) fn submitted_of(&self, first: u32, count: usize) -> u64 {
        let written = self.submitted.load(std::sync::atomic::Ordering::Relaxed);
        written.checked_shr(first).unwrap_or(0) & low_bits(count)
    }

    /// A copy's levels not yet owned by submitted GPU work still need an
    /// upload, even if a later list has already recorded a write to them.
    pub(crate) fn title_left(&self, first: u32) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        self.recorded.load(Relaxed) && self.whole_from.load(Relaxed) > first.min(self.levels - 1)
    }

    /// Whether this host copy has per-subresource ownership information.
    pub(crate) fn tracked(&self) -> bool {
        self.recorded.load(std::sync::atomic::Ordering::Relaxed)
    }

}

/// The lowest `count` bits (all 64 from there on).
pub(super) fn low_bits(count: usize) -> u64 {
    if count >= 64 {
        u64::MAX
    } else {
        (1 << count) - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(levels: u16, layers: u16) -> GpuWritten {
        GpuWritten::of(&D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Width: 256, Height: 256, MipLevels: levels, DepthOrArraySize: layers,
            ..Default::default()
        })
    }

    #[test]
    fn a_future_bake_does_not_own_levels_until_submission() {
        let w = image(9, 1);
        let mut pending = 0;
        for level in 0..9 { pending |= w.record(Some(level)); }
        assert!(w.title_left(0));
        assert_eq!(w.submitted_of(0, 9), 0);
        w.submit(pending);
        assert!(!w.title_left(0));
        assert_eq!(w.submitted_of(0, 9), 0x1ff);
    }

    #[test]
    fn copying_small_levels_leaves_the_large_levels_uploadable() {
        let w = image(12, 1);
        for level in (3..12).rev() { w.submit(w.record(Some(level))); }
        assert!(w.title_left(0));
        assert!(w.title_left(2));
        assert!(!w.title_left(3));
        assert_eq!(w.submitted_of(0, 12), 0xff8);
        assert_eq!(w.submitted_of(2, 10), 0x3fe);
    }

    #[test]
    fn every_array_layer_must_own_a_level_before_its_upload_can_stop() {
        let w = image(3, 6);
        for layer in 0..5 { w.submit(w.record(Some(layer * 3 + 2))); }
        assert!(w.title_left(2));
        w.submit(w.record(Some(17)));
        assert!(!w.title_left(2));
        assert!(w.title_left(1));
        assert_eq!(w.record(Some(18)), 0, "another plane is not plane zero");
        w.submit(w.record(None));
        assert!(!w.title_left(0));
        assert_eq!(w.submitted_of(0, 18), low_bits(18));
    }

    #[test]
    fn masks_cover_bit_63_and_long_arrays_keep_the_legacy_guard() {
        let w = image(8, 8);
        let last = w.record(Some(63));
        assert_eq!(last, 1 << 63);
        w.submit(last);
        assert_eq!(w.submitted_of(63, 1), 1);
        assert_eq!(w.submitted_of(64, 1), 0);
        w.submit(w.record(None));
        assert_eq!(w.submitted_of(0, 64), u64::MAX);
        assert!(!w.title_left(0));
        let long = image(9, 8);
        assert_eq!(long.record(Some(3)), 0);
        assert_eq!(long.record(Some(70)), 0);
        assert_eq!(long.record(None), 0);
        long.submit(0);
        assert!(!long.tracked());
        assert_eq!(long.submitted_of(0, 72), 0);
    }

    #[test]
    fn a_volume_has_one_layer_and_a_new_host_copy_has_no_old_ownership() {
        let w = GpuWritten::of(&D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE3D,
            Width: 32, Height: 32, DepthOrArraySize: 64, MipLevels: 6,
            ..Default::default()
        });
        assert_eq!(w.record(None), 0x3f);
        w.submit(0x3f);
        assert!(!w.title_left(0));
        let replacement = image(6, 1);
        assert!(!replacement.tracked());
        assert_eq!(replacement.submitted_of(0, 6), 0);
    }

    #[test]
    fn concurrent_recorders_and_submitters_do_not_lose_level_bits() {
        let w = image(8, 8);
        std::thread::scope(|scope| {
            for sub in 0..64 {
                let w = &w;
                scope.spawn(move || w.submit(w.record(Some(sub))));
            }
        });
        assert_eq!(w.submitted_of(0, 64), u64::MAX);
        assert!(!w.title_left(0));
    }
}
