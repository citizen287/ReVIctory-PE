//! Let existing buffers remain readable while another host buffer is made.
//! Inspired by ReVIctory 3e5cb1d4's allocation outside `BUFFERS.write()`.
//! Keep a read guard during creation: unregister/remap cannot invalidate the
//! source underneath native imports. A miss-only gate prevents duplicate
//! allocations; the registry's epoch rejects unregister/re-register during
//! the read-to-write handoff, including same-key, same-length reuse.

use std::sync::{Mutex, RwLock};
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};

pub(super) enum Probe<K, T> {
    Ready(T),
    Make(K),
    Missing,
}

pub(super) enum Outcome<T> {
    Ready(T),
    Missing,
    Failed,
}

/// Every other registry writer increments `epoch` while holding its write
/// guard. `make` may call the driver; `publish` only installs the result.
/// Abandoned allocations are dropped with no registry guard held.
#[allow(clippy::too_many_arguments)]
pub(super) fn get_or_make<R, K, T>(
    registry: &RwLock<R>, epoch: &AtomicU64, creation: &Mutex<()>, shared: bool,
    probe: impl Fn(&R) -> Probe<K, T>, mut make: impl FnMut(&K) -> Option<T>,
    publish: impl Fn(&mut R, K, T) -> Option<T>,
) -> Outcome<T> {
    get_or_make_with(registry, epoch, creation, shared, probe, &mut make, publish, || {})
}

#[allow(clippy::too_many_arguments)]
fn get_or_make_with<R, K, T>(
    registry: &RwLock<R>, epoch: &AtomicU64, creation: &Mutex<()>, shared: bool,
    probe: impl Fn(&R) -> Probe<K, T>, mut make: impl FnMut(&K) -> Option<T>,
    publish: impl Fn(&mut R, K, T) -> Option<T>, mut handoff: impl FnMut(),
) -> Outcome<T> {
    {
        let map = registry.read().unwrap_or_else(|e| e.into_inner());
        match probe(&map) {
            Probe::Ready(value) => return Outcome::Ready(value),
            Probe::Missing => return Outcome::Missing,
            Probe::Make(_) => {}
        }
    }
    let _creating = creation.lock().unwrap_or_else(|e| e.into_inner());
    // Usually one try. Bound retries if unrelated registry writers keep
    // winning the handoff; the old exclusive path guarantees progress.
    for retry in 0..=3 {
        if !shared || retry == 3 {
            let mut map = registry.write().unwrap_or_else(|e| e.into_inner());
            epoch.fetch_add(1, SeqCst);
            return match probe(&map) {
                Probe::Ready(value) => Outcome::Ready(value),
                Probe::Missing => Outcome::Missing,
                Probe::Make(key) => match make(&key) {
                    Some(value) => publish(&mut map, key, value).map_or(Outcome::Failed, Outcome::Ready),
                    None => Outcome::Failed,
                },
            };
        }
        let map = registry.read().unwrap_or_else(|e| e.into_inner());
        let key = match probe(&map) {
            Probe::Ready(value) => return Outcome::Ready(value),
            Probe::Missing => return Outcome::Missing,
            Probe::Make(key) => key,
        };
        let Some(value) = make(&key) else { return Outcome::Failed; };
        let before = epoch.load(SeqCst);
        drop(map);
        handoff();
        let mut map = registry.write().unwrap_or_else(|e| e.into_inner());
        let observed = epoch.fetch_add(1, SeqCst);
        if observed != before {
            drop(map);
            drop(value);
            continue;
        }
        return publish(&mut map, key, value).map_or(Outcome::Failed, Outcome::Ready);
    }
    unreachable!("exclusive fallback returns")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::{Arc, Barrier, mpsc};
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use std::time::Duration;

    #[derive(Default)]
    struct Entry { serial: u64, value: Option<Arc<u64>> }
    #[derive(Default)]
    struct Registry {
        map: RwLock<BTreeMap<u64, Entry>>,
        epoch: AtomicU64,
        creating: Mutex<()>,
    }

    impl Registry {
        fn note(&self, serial: u64) {
            let mut map = self.map.write().unwrap();
            self.epoch.fetch_add(1, SeqCst);
            map.insert(1, Entry { serial, value: None });
        }

        fn probe(map: &BTreeMap<u64, Entry>) -> Probe<u64, Arc<u64>> {
            match map.get(&1) {
                Some(Entry { value: Some(value), .. }) => Probe::Ready(value.clone()),
                Some(entry) => Probe::Make(entry.serial),
                None => Probe::Missing,
            }
        }

        fn publish(map: &mut BTreeMap<u64, Entry>, serial: u64, value: Arc<u64>) -> Option<Arc<u64>> {
            let entry = map.get_mut(&1)?;
            assert_eq!(entry.serial, serial, "must never publish across lifetime reuse");
            entry.value = Some(value.clone());
            Some(value)
        }

        fn get(&self, make: impl FnMut(&u64) -> Option<Arc<u64>>) -> Outcome<Arc<u64>> {
            get_or_make(&self.map, &self.epoch, &self.creating, true, Self::probe, make, Self::publish)
        }
    }

    #[test]
    fn ready_readers_pass_while_an_unrelated_driver_allocation_is_blocked() {
        let r = Arc::new(Registry::default());
        r.note(7);
        r.map.write().unwrap().insert(2, Entry { serial: 8, value: Some(Arc::new(8)) });
        let (begun, started) = mpsc::channel();
        let (finish, finished) = mpsc::channel();
        let worker = {
            let r = r.clone();
            std::thread::spawn(move || r.get(|serial| {
                assert!(r.map.try_write().is_err(), "backing must stay protected during creation");
                begun.send(()).unwrap();
                finished.recv().unwrap();
                Some(Arc::new(*serial))
            }))
        };
        started.recv_timeout(Duration::from_secs(2)).unwrap();
        let (sent, received) = mpsc::channel();
        let reader = {
            let r = r.clone();
            std::thread::spawn(move || {
                let answer = get_or_make(&r.map, &r.epoch, &r.creating, true,
                    |map| Probe::<u64, _>::Ready(map[&2].value.clone().unwrap()),
                    |_| panic!("an existing buffer must not allocate"),
                    |_, _, _| panic!("an existing buffer must not publish"));
                sent.send(matches!(answer, Outcome::Ready(value) if *value == 8)).unwrap();
            })
        };
        let answer = received.recv_timeout(Duration::from_secs(2));
        finish.send(()).unwrap();
        assert!(matches!(worker.join().unwrap(), Outcome::Ready(value) if *value == 7));
        reader.join().unwrap();
        assert!(answer.expect("reader blocked behind an unrelated driver allocation"));
    }

    #[test]
    fn concurrent_misses_make_one_buffer_and_return_one_identity() {
        let r = Registry::default();
        r.note(17);
        let ready = Barrier::new(16);
        let count = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            let workers: Vec<_> = (0..16).map(|_| scope.spawn(|| {
                ready.wait();
                match r.get(|serial| {
                    count.fetch_add(1, Relaxed);
                    Some(Arc::new(*serial))
                }) {
                    Outcome::Ready(value) => value,
                    _ => panic!("registered buffer was not made"),
                }
            })).collect();
            let values: Vec<_> = workers.into_iter().map(|w| w.join().unwrap()).collect();
            assert!(values.iter().all(|v| Arc::ptr_eq(v, &values[0])));
        });
        assert_eq!(count.load(Relaxed), 1);
    }

    #[test]
    fn same_key_same_size_lifetime_reuse_discards_the_old_allocation() {
        let r = Registry::default();
        r.note(1);
        let mut made = Vec::new();
        let mut changed = false;
        let answer = get_or_make_with(&r.map, &r.epoch, &r.creating, true, Registry::probe,
            |serial| { let v = Arc::new(*serial); made.push(Arc::downgrade(&v)); Some(v) },
            Registry::publish, || {
                if !changed { r.note(2); changed = true; }
            });
        assert!(matches!(answer, Outcome::Ready(value) if *value == 2));
        assert_eq!(made.len(), 2);
        assert!(made[0].upgrade().is_none(), "old allocation must not be retained");
        assert_eq!(**r.map.read().unwrap()[&1].value.as_ref().unwrap(), 2);
    }

    #[test]
    fn unregister_during_handoff_does_not_resurrect_the_registration() {
        let r = Registry::default();
        r.note(3);
        let mut made = std::sync::Weak::new();
        let answer = get_or_make_with(&r.map, &r.epoch, &r.creating, true, Registry::probe,
            |serial| { let v = Arc::new(*serial); made = Arc::downgrade(&v); Some(v) },
            Registry::publish, || {
                let mut map = r.map.write().unwrap();
                r.epoch.fetch_add(1, SeqCst);
                map.remove(&1);
            });
        assert!(matches!(answer, Outcome::Missing));
        assert!(made.upgrade().is_none());
        assert!(r.map.read().unwrap().is_empty());
    }

    #[test]
    fn unrelated_writers_cannot_force_unbounded_allocation_retries() {
        let r = Registry::default();
        r.note(4);
        let mut tries = 0;
        let mut handoffs = 0;
        let answer = get_or_make_with(&r.map, &r.epoch, &r.creating, true, Registry::probe,
            |serial| {
                tries += 1;
                assert_eq!(r.map.try_read().is_ok(), tries <= 3);
                Some(Arc::new(*serial))
            }, Registry::publish, || {
                handoffs += 1;
                let _map = r.map.write().unwrap();
                r.epoch.fetch_add(1, SeqCst);
            });
        assert!(matches!(answer, Outcome::Ready(value) if *value == 4));
        assert_eq!((tries, handoffs), (4, 3));
    }

    #[test]
    fn failed_creation_leaves_the_registration_and_gate_usable() {
        let r = Registry::default();
        assert!(matches!(r.get(|_| panic!("missing registration")), Outcome::Missing));
        r.note(5);
        assert!(matches!(r.get(|_| None), Outcome::Failed));
        assert!(r.map.read().unwrap()[&1].value.is_none());
        assert!(matches!(r.get(|serial| Some(Arc::new(*serial))), Outcome::Ready(value) if *value == 5));
    }
}
