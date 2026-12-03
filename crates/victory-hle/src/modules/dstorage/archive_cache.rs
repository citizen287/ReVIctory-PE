//! Optional HDD layout cache, built from a completed source-read trace.
//!
//! The loading trace contains many small reads scattered across large archives.
//! Read-ahead alone cannot remove those seeks. `scripts/build-archive-cache.py`
//! stores the exact source bytes in first-use order, outside this repository.
//! This index maps contained requests back to that file; it never changes
//! request execution, decompression, destination writes or completion order.
//! Missing/stale sources and uncovered ranges keep using the original archive.
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Identity { pub size: u64, pub modified: u64 }

impl Identity {
    pub fn metadata(metadata: &std::fs::Metadata) -> Option<Self> {
        Some(Self { size: metadata.len(), modified: ticks(metadata.modified().ok()?)? })
    }
}

fn ticks(time: SystemTime) -> Option<u64> {
    let duration = time.duration_since(UNIX_EPOCH).ok()?;
    duration.as_secs().checked_mul(10_000_000)?.checked_add(u64::from(duration.subsec_nanos() / 100))
}

#[derive(Debug)]
struct Range { source: u64, length: u64, packed: u64 }

#[derive(Debug)]
pub(super) struct Archive { pub identity: Identity, ranges: Vec<Range> }
impl Archive {
    /// Only a completely contained range may be redirected. Checked arithmetic
    /// also rejects an overflowing title request before it can become a hit.
    pub fn locate(&self, offset: u64, length: usize) -> Option<u64> {
        if length == 0 { return None; }
        let end = offset.checked_add(u64::try_from(length).ok()?)?;
        let i = self.ranges.partition_point(|r| r.source <= offset).checked_sub(1)?;
        let range = &self.ranges[i];
        if end > range.source.checked_add(range.length)? { return None; }
        range.packed.checked_add(offset - range.source)
    }
}

#[derive(Debug)]
pub(super) struct Index { pub identity: Identity, pub archives: BTreeMap<String, Archive> }

pub(super) fn name(path: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    let (drive, relative) = path.split_once(":/")?;
    if !drive.eq_ignore_ascii_case("g") || relative.is_empty() { return None; }
    // Win32 and PureWindowsPath (the builder) accept harmless current-directory
    // components. The title uses G:\.\data\...; retain traversal rejection.
    let relative = relative.split('/').filter(|p| *p != ".").collect::<Vec<_>>().join("/");
    relative_name(&relative)
}

fn relative_name(path: &str) -> Option<String> {
    if path.split('/').any(|p| p.is_empty() || p == "." || p == ".."
        || p.chars().any(|c| c.is_control() || c == ':' || c == '\\')) { return None; }
    Some(path.to_lowercase())
}

impl Index {
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() > 32 * 1024 * 1024 { return None; }
        let mut lines = text.lines();
        let header: Vec<_> = lines.next()?.split('\t').collect();
        if header.len() != 4 || header[0] != "VICTORY_ARCHIVE_CACHE" || header[1] != "1" { return None; }
        let identity = Identity { size: header[2].parse().ok()?, modified: header[3].parse().ok()? };
        let mut archives: BTreeMap<String, Archive> = BTreeMap::new();
        let mut count = 0;
        for line in lines {
            let p: Vec<_> = line.split('\t').collect();
            match p.first().copied()? {
                "F" if p.len() == 4 => {
                    if archives.len() >= 4096 { return None; }
                    let key = relative_name(p[1])?;
                    let identity = Identity { size: p[2].parse().ok()?, modified: p[3].parse().ok()? };
                    if archives.insert(key, Archive { identity, ranges: Vec::new() }).is_some() { return None; }
                }
                "R" if p.len() == 5 => {
                    count += 1;
                    if count > 1_000_000 { return None; }
                    let archive = archives.get_mut(&relative_name(p[1])?)?;
                    let range = Range { source: p[2].parse().ok()?, length: p[3].parse().ok()?, packed: p[4].parse().ok()? };
                    if range.length == 0 || range.source.checked_add(range.length)? > archive.identity.size
                        || range.packed.checked_add(range.length)? > identity.size { return None; }
                    archive.ranges.push(range);
                }
                _ => return None,
            }
        }
        for archive in archives.values_mut() {
            archive.ranges.sort_unstable_by_key(|r| r.source);
            if archive.ranges.windows(2).any(|r| r[0].source + r[0].length > r[1].source) { return None; }
        }
        Some(Self { identity, archives })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const GOOD: &str = "VICTORY_ARCHIVE_CACHE\t1\t80\t123\nF\tfoo/bar.rpf\t1000\t456\nR\tfoo/bar.rpf\t100\t30\t50\nR\tfoo/bar.rpf\t20\t50\t0\n";

    #[test]
    fn maps_only_fully_contained_requests() {
        let index = Index::parse(GOOD).unwrap();
        assert_eq!(index.identity, Identity { size: 80, modified: 123 });
        let archive = &index.archives["foo/bar.rpf"];
        assert_eq!(archive.identity, Identity { size: 1000, modified: 456 });
        for offset in 0..150 {
            for length in 0..100usize {
                let expected = if length != 0 && offset >= 20 && offset + length as u64 <= 70 {
                    Some(offset - 20)
                } else if length != 0 && offset >= 100 && offset + length as u64 <= 130 {
                    Some(offset - 100 + 50)
                } else { None };
                assert_eq!(archive.locate(offset, length), expected);
            }
        }
        assert_eq!(archive.locate(u64::MAX, 2), None);
    }

    #[test]
    fn rejects_stale_shape_overlaps_overflow_and_unknown_sources() {
        for (from, to) in [("CACHE\t1", "CACHE\t2"), ("\t100\t30\t50", "\t60\t30\t50"),
            ("\t100\t30\t50", "\t100\t30\t60"), ("\t100\t30\t50", "\t999\t30\t50"),
            ("\t100\t30\t50", "\t18446744073709551615\t30\t50"),
            ("R\tfoo/bar.rpf", "R\tmissing.rpf"), ("\t20\t50\t0", "\t20\t0\t0") ] {
            assert!(Index::parse(&GOOD.replace(from, to)).is_none(), "{to}");
        }
        assert!(Index::parse(&(GOOD.to_string() + "F\tFOO/bar.rpf\t1000\t456\n")).is_none());
        for length in 0..GOOD.len() {
            // Every incomplete range record is rejected (a file-only index is valid).
            let text = &GOOD[..length];
            if !text.ends_with('\n') && text.rsplit('\n').next().unwrap_or("").split('\t').count() < 5
                && text.rsplit('\n').next().unwrap_or("").starts_with("R\t") {
                assert!(Index::parse(text).is_none());
            }
        }
    }

    #[test]
    fn names_cannot_escape_the_game_drive() {
        assert_eq!(name("G:\\FOO\\Bar.rpf").as_deref(), Some("foo/bar.rpf"));
        assert_eq!(name("G:\\.\\FOO\\.\\Bar.rpf").as_deref(), Some("foo/bar.rpf"));
        for path in ["C:\\foo", "G:foo", "G:\\..\\foo", "G:\\\\foo", "G:\\foo:bar", "G:\\foo\tbar"] {
            assert!(name(path).is_none(), "{path}");
        }
    }

    #[test]
    fn timestamp_uses_windows_precision_without_unix_epoch_offset() {
        assert_eq!(ticks(UNIX_EPOCH + std::time::Duration::new(12, 345678999)), Some(123456789));
        assert_eq!(ticks(UNIX_EPOCH - std::time::Duration::from_secs(1)), None);
    }
}
