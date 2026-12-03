//! Detach idle staging under its registry lock, release it afterwards.
//! A staging destructor can return a pool piece or release a driver buffer;
//! neither should hold up unrelated texture lookups. Eligibility is still
//! checked under the same lock that hands out strong references, so a list
//! holding staging protects it exactly as before. This does not change the
//! idle policy, texture levels, or allocation/creation ordering.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

type Registry<T> = Mutex<Option<HashMap<usize, Arc<T>>>>;

pub(super) fn remove<T>(registry: &Registry<T>, key: usize) -> Option<Arc<T>> {
    let mut map = registry.lock().unwrap_or_else(|e| e.into_inner());
    map.as_mut()?.remove(&key)
}

pub(super) fn unused<T>(registry: &Registry<T>, mut idle: impl FnMut(&T) -> bool) -> Vec<Arc<T>> {
    let mut map = registry.lock().unwrap_or_else(|e| e.into_inner());
    let Some(map) = map.as_mut() else { return Vec::new(); };
    map.extract_if(|_, value| Arc::strong_count(value) == 1 && idle(value))
        .map(|(_, value)| value).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn idle_retirement_preserves_live_and_recent_staging() {
        let live = Arc::new(1u64);
        let recent = Arc::new(2u64);
        let registry = Mutex::new(Some(HashMap::from([
            (1, live.clone()), (2, recent), (3, Arc::new(3)), (4, Arc::new(4)),
        ])));
        let gone = unused(&registry, |value| *value != 2);
        assert_eq!(gone.len(), 2);
        let mut values: Vec<_> = gone.iter().map(|v| **v).collect();
        values.sort_unstable();
        assert_eq!(values, [3, 4]);
        assert!(registry.try_lock().is_ok(), "returning retired values must release the lock");
        assert_eq!(unused(&registry, |_| true).iter().map(|v| **v).collect::<Vec<_>>(), [2]);
        assert!(Arc::ptr_eq(&remove(&registry, 1).unwrap(), &live));
        assert!(remove(&registry, 1).is_none());
        assert!(unused(&registry, |_| true).is_empty());
        let absent: Registry<u64> = Mutex::new(None);
        assert!(unused(&absent, |_| true).is_empty());
        assert!(remove(&absent, 0).is_none());
    }

    struct SlowRelease {
        started: mpsc::Sender<()>,
        finish: Mutex<mpsc::Receiver<()>>,
    }

    impl Drop for SlowRelease {
        fn drop(&mut self) {
            self.started.send(()).unwrap();
            self.finish.get_mut().unwrap().recv().unwrap();
        }
    }

    #[test]
    fn blocked_release_does_not_block_other_texture_registry_users() {
        for sweep in [false, true] {
            let (started, release_started) = mpsc::channel();
            let (finish, release_finished) = mpsc::channel();
            let registry = Arc::new(Mutex::new(Some(HashMap::from([
                (7, Arc::new(SlowRelease { started, finish: Mutex::new(release_finished) })),
            ]))));
            let freeing = registry.clone();
            let worker = std::thread::spawn(move || {
                if sweep { drop(unused(&freeing, |_| true)); }
                else { drop(remove(&freeing, 7)); }
            });
            release_started.recv_timeout(Duration::from_secs(2)).unwrap();
            let available = registry.try_lock().map(|guard| guard.as_ref().unwrap().is_empty()).unwrap_or(false);
            // Release the artificial driver stall even if the assertion fails.
            finish.send(()).unwrap();
            worker.join().unwrap();
            assert!(available, "a stalled destructor must not hold the staging registry, sweep={sweep}");
        }
    }
}
