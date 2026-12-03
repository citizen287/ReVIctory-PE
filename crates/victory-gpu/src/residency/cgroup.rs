//! Linux launch limits apply to RAM, driver charges and shared physical
//! pages together. Wine's machine-wide memory status does not expose that
//! headroom. Read the launcher's explicit finite group paths, including
//! ancestors whose usage includes siblings, at most four times a second.
//! These are virtual files: no periodic disk writes or helper process.

use std::path::{Path, PathBuf};
use super::*;

fn number(path: &Path) -> Option<u64> {
    let text = std::fs::read_to_string(path).ok()?;
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) { return None; }
    text.parse().ok()
}

fn sample(groups: &[PathBuf]) -> Option<u64> {
    groups.iter().filter_map(|group| {
        let limit = ["memory.high", "memory.max"].iter()
            .filter_map(|name| number(&group.join(name))).filter(|&n| n != 0).min()?;
        let used = number(&group.join("memory.current"))?;
        Some(limit.saturating_sub(used))
    }).min()
}

fn usable(value: u64, sampled: u64, now: u64) -> Option<u64> {
    (value != u64::MAX && now.saturating_sub(sampled) <= 2_000).then_some(value)
}

pub(super) fn headroom() -> Option<u64> {
    static GROUPS: OnceLock<Vec<PathBuf>> = OnceLock::new();
    let groups = GROUPS.get_or_init(|| std::env::var_os("VICTORY_HOST_MEMORY_GROUPS")
        .map(|s| std::env::split_paths(&s).filter(|p| p.is_absolute()).collect())
        .unwrap_or_default());
    if groups.is_empty() { return None; }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    static VALUE: AtomicU64 = AtomicU64::new(u64::MAX);
    static SAMPLED: AtomicU64 = AtomicU64::new(0);
    static BUSY: AtomicBool = AtomicBool::new(false);
    let now = crate::host::coarse_ms();
    let next = NEXT.load(Ordering::Relaxed);
    if now >= next && NEXT.compare_exchange(next, now.saturating_add(250), Ordering::Relaxed, Ordering::Relaxed).is_ok()
        && !BUSY.swap(true, Ordering::Acquire)
    {
        struct Reading;
        impl Drop for Reading {
            fn drop(&mut self) { BUSY.store(false, Ordering::Release); }
        }
        let _reading = Reading;
        if let Some(room) = sample(groups) {
            SAMPLED.store(now, Ordering::Relaxed);
            VALUE.store(room, Ordering::Release);
        }
    }
    usable(VALUE.load(Ordering::Acquire), SAMPLED.load(Ordering::Relaxed), now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finite_group_headroom_counts_ancestors_and_siblings_without_inventing_room() {
        let dir = std::env::temp_dir().join(format!("victory-cgroup-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }
        let _cleanup = Cleanup(dir.clone());
        let leaf = dir.join("leaf"); let parent = dir.join("parent");
        let write = |path: &Path, used: &str, high: &str, max: &str| {
            std::fs::create_dir_all(path).unwrap();
            for (name, value) in [("memory.current", used), ("memory.high", high), ("memory.max", max)] {
                std::fs::write(path.join(name), value).unwrap();
            }
        };
        let groups = [leaf.clone(), parent.clone()];
        write(&leaf, "8589934592\n", "17716740096\n", "18253611008\n");
        write(&parent, "20401094656\n", "max\n", "21474836480\n");
        assert_eq!(sample(&groups), Some(GIB), "parent siblings consume shared headroom");
        write(&parent, "22000000000", "max", "21474836480");
        assert_eq!(sample(&groups), Some(0), "over limit saturates instead of wrapping");
        write(&parent, "0", "max", "max");
        assert_eq!(sample(&groups), Some(17716740096 - 8589934592));
        for bad in ["", "-1", "+12", "18446744073709551616", "１２", "garbage"] {
            write(&leaf, bad, "100", "200");
            assert_eq!(sample(&groups), None, "invalid usage {bad:?} must not become zero");
        }
        write(&leaf, "0", "0", "max");
        assert_eq!(sample(&groups), None, "no finite limit");
        std::fs::remove_dir_all(&parent).unwrap();
        assert_eq!(sample(&groups), None, "missing group falls back to system status");
        assert_eq!(usable(9, 100, 2100), Some(9));
        assert_eq!(usable(9, 100, 2101), None, "failed samples expire rather than pinning pressure forever");
        assert_eq!(usable(u64::MAX, 0, 0), None);
    }

    #[test]
    fn explicitly_configured_linux_group_files_are_readable_through_wine() {
        let Some(paths) = std::env::var_os("VICTORY_TEST_MEMORY_GROUPS") else { return; };
        let groups: Vec<_> = std::env::split_paths(&paths).collect();
        assert!(!groups.is_empty());
        let room = sample(&groups).expect("Wine must read real memory.current/high/max virtual files");
        if std::env::var_os("VICTORY_HOST_MEMORY_GROUPS").is_some() {
            let ceiling = groups.iter().flat_map(|g| [g.join("memory.high"), g.join("memory.max")])
                .filter_map(|p| number(&p)).filter(|&n| n != 0).min().unwrap();
            let status = memory_status().expect("system memory status");
            assert!(headroom().is_some(), "runtime sampler initialized");
            assert!(status.ullAvailPhys <= ceiling, "physical room bounded by group rather than whole PC");
            assert!(available_commit(&status) <= ceiling, "pagefile growth cannot escape group limit");
            assert!(crate::host::available_physical_ram().unwrap() <= ceiling, "idle caches use the same bound");
        }
        eprintln!("cgroup Wine virtual-file path executed: {} groups, {room} bytes headroom", groups.len());
    }
}
