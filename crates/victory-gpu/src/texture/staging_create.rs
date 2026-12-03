//! Serialize staging misses without locking out hits during driver calls.
//! Creation used to hold the registry mutex through layout work, allocation
//! and mapping. A separate creation gate retains the previous single-maker
//! limit (and invalidation ordering) while existing textures stay accessible.
//! Recheck after taking the gate: two misses must not allocate two copies.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

type Registry<T> = Mutex<Option<HashMap<usize, Arc<T>>>>;

pub(super) fn get_or_make<T>(
    registry: &Registry<T>, creation: &Mutex<()>, key: usize,
    accepts: impl Fn(&T) -> bool, make: impl FnOnce() -> Option<Arc<T>>,
) -> Option<Arc<T>> {
    let lookup = || {
        let map = registry.lock().unwrap_or_else(|e| e.into_inner());
        map.as_ref()?.get(&key).filter(|value| accepts(value)).cloned()
    };
    if let Some(value) = lookup() { return Some(value); }
    let creating = creation.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(value) = lookup() { return Some(value); }
    let value = make()?;
    let replaced = {
        let mut map = registry.lock().unwrap_or_else(|e| e.into_inner());
        map.get_or_insert_with(HashMap::new).insert(key, value.clone())
    };
    drop(creating);
    drop(replaced);
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Barrier, mpsc};
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use std::time::Duration;

    #[test]
    fn existing_texture_is_available_while_another_allocation_is_blocked() {
        let existing = Arc::new(7u64);
        let registry = Arc::new(Mutex::new(Some(HashMap::from([(7, existing.clone())]))));
        let creation = Arc::new(Mutex::new(()));
        let (started, allocating) = mpsc::channel();
        let (finish, finished) = mpsc::channel();
        let worker = {
            let (registry, creation) = (registry.clone(), creation.clone());
            std::thread::spawn(move || get_or_make(&registry, &creation, 8, |_| true, || {
                started.send(()).unwrap();
                finished.recv().unwrap();
                Some(Arc::new(8))
            }).unwrap())
        };
        allocating.recv_timeout(Duration::from_secs(2)).unwrap();
        let (send, receive) = mpsc::channel();
        let reader = {
            let (registry, creation) = (registry.clone(), creation.clone());
            std::thread::spawn(move || {
                send.send(get_or_make(&registry, &creation, 7, |_| true, || panic!("hit must not allocate")).unwrap()).unwrap();
            })
        };
        let result = receive.recv_timeout(Duration::from_secs(2));
        finish.send(()).unwrap();
        assert_eq!(*worker.join().unwrap(), 8);
        reader.join().unwrap();
        assert!(Arc::ptr_eq(&result.expect("hit was blocked by unrelated allocation"), &existing));
    }

    #[test]
    fn concurrent_misses_make_one_staging_and_recheck_after_waiting() {
        let registry: Registry<u64> = Mutex::new(None);
        let creation = Mutex::new(());
        let start = Barrier::new(16);
        let allocations = AtomicUsize::new(0);
        std::thread::scope(|threads| {
            let workers: Vec<_> = (0..16).map(|_| threads.spawn(|| {
                start.wait();
                get_or_make(&registry, &creation, 9, |_| true, || {
                    allocations.fetch_add(1, Relaxed);
                    Some(Arc::new(9))
                }).unwrap()
            })).collect();
            let values: Vec<_> = workers.into_iter().map(|w| w.join().unwrap()).collect();
            assert!(values.iter().all(|v| Arc::ptr_eq(v, &values[0])));
        });
        assert_eq!(allocations.load(Relaxed), 1);
    }

    #[derive(Debug)]
    struct Version { serial: u64, first: u32 }

    #[test]
    fn failed_creation_keeps_old_entry_and_replacement_honours_serial_and_mips() {
        let old = Arc::new(Version { serial: 1, first: 3 });
        let registry = Mutex::new(Some(HashMap::from([(1, old.clone())])));
        let creation = Mutex::new(());
        let get = |serial, first, succeeds: bool| get_or_make(&registry, &creation, 1,
            |s| s.serial == serial && s.first <= first,
            || succeeds.then(|| Arc::new(Version { serial, first })));
        assert!(get(1, 0, false).is_none());
        assert!(Arc::ptr_eq(&get(1, 4, false).unwrap(), &old));
        let larger = get(1, 0, true).unwrap();
        assert!(!Arc::ptr_eq(&larger, &old));
        assert!(Arc::ptr_eq(&get(1, 2, false).unwrap(), &larger));
        let new = get(2, 0, true).unwrap();
        assert_eq!(new.serial, 2);
        assert!(!Arc::ptr_eq(&new, &larger));
        assert_eq!(old.first, 3, "existing lists still hold their original staging");
    }

    #[test]
    fn real_upload_bytes_survive_cache_hits_and_replacement() {
        let Some(host) = crate::host::host() else { return; };
        let registry = Mutex::new(None);
        let creation = Mutex::new(());
        let allocations = AtomicUsize::new(0);
        let create = |version: u8| {
            let (buffer, data) = host.upload_buffer(65536)?;
            let bytes: Vec<u8> = (0..65536usize).map(|i| (i.wrapping_mul(17) ^ (i >> 8)) as u8 ^ version).collect();
            // SAFETY: a fresh, mapped upload buffer held by the returned resource.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len()) };
            allocations.fetch_add(1, Relaxed);
            Some(Arc::new((version, buffer)))
        };
        let old = get_or_make(&registry, &creation, 1, |s: &(u8, windows::Win32::Graphics::Direct3D12::ID3D12Resource)| s.0 == 7, || create(7)).unwrap();
        for _ in 0..16 {
            let hit = get_or_make(&registry, &creation, 1, |s| s.0 == 7, || panic!("same resource must reuse staging")).unwrap();
            assert!(Arc::ptr_eq(&old, &hit));
        }
        let new = get_or_make(&registry, &creation, 1, |s| s.0 == 11, || create(11)).unwrap();
        assert_eq!(allocations.load(Relaxed), 2);
        for value in [&old, &new] {
            let expected: Vec<u8> = (0..65536usize).map(|i| (i.wrapping_mul(17) ^ (i >> 8)) as u8 ^ value.0).collect();
            assert_eq!(host.read_buffer_for_test(&value.1, 0, 65536), expected);
        }
        eprintln!("real staging-cache path executed: old and replacement upload payloads read back intact");
    }
}
