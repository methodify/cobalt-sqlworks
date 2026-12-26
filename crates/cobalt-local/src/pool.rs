//! DataFusion's `FairSpillPool` with a limit that can change: the memory budget in Settings applies
//! without a restart.

use std::sync::atomic::{AtomicUsize, Ordering};

use datafusion::common::{resources_datafusion_err, Result};
use datafusion::execution::memory_pool::{MemoryConsumer, MemoryLimit, MemoryPool, MemoryReservation};
use parking_lot::Mutex;

#[derive(Debug, Default)]
struct Held {
    /// Consumers that can spill
    spillers: usize,
    spillable: usize,
    unspillable: usize,
}

/// Every consumer that can spill gets an equal share of what the others leave.
#[derive(Debug)]
pub struct ResizablePool {
    limit: AtomicUsize,
    held: Mutex<Held>,
}

impl ResizablePool {
    pub fn new(limit: usize) -> Self {
        Self { limit: AtomicUsize::new(limit), held: Mutex::default() }
    }
    /// A smaller limit takes nothing back: it holds for the next requests.
    pub fn set_limit(&self, limit: usize) {
        self.limit.store(limit, Ordering::Relaxed);
    }
}

impl MemoryPool for ResizablePool {
    fn register(&self, consumer: &MemoryConsumer) {
        if consumer.can_spill() {
            self.held.lock().spillers += 1;
        }
    }

    fn unregister(&self, consumer: &MemoryConsumer) {
        if consumer.can_spill() {
            let mut held = self.held.lock();
            held.spillers = held.spillers.saturating_sub(1);
        }
    }

    fn grow(&self, reservation: &MemoryReservation, additional: usize) {
        let mut held = self.held.lock();
        if reservation.consumer().can_spill() {
            held.spillable += additional;
        } else {
            held.unspillable += additional;
        }
    }

    fn shrink(&self, reservation: &MemoryReservation, shrink: usize) {
        let mut held = self.held.lock();
        if reservation.consumer().can_spill() {
            held.spillable -= shrink;
        } else {
            held.unspillable -= shrink;
        }
    }

    fn try_grow(&self, reservation: &MemoryReservation, additional: usize) -> Result<()> {
        let mut held = self.held.lock();
        let limit = self.limit.load(Ordering::Relaxed);
        let spills = reservation.consumer().can_spill();
        let (wanted, available) = if spills {
            let shared = limit.saturating_sub(held.unspillable);
            (reservation.size() + additional, shared / held.spillers.max(1))
        } else {
            (additional, limit.saturating_sub(held.unspillable + held.spillable))
        };
        if wanted > available {
            return Err(resources_datafusion_err!("{} needs {} more bytes, and {} are available", reservation.consumer().name(), additional, available));
        }
        if spills {
            held.spillable += additional;
        } else {
            held.unspillable += additional;
        }
        Ok(())
    }

    fn reserved(&self) -> usize {
        let held = self.held.lock();
        held.spillable + held.unspillable
    }

    fn memory_limit(&self) -> MemoryLimit {
        MemoryLimit::Finite(self.limit.load(Ordering::Relaxed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn the_limit_can_change() {
        let own = Arc::new(ResizablePool::new(100));
        let pool: Arc<dyn MemoryPool> = own.clone();
        let hash = MemoryConsumer::new("hash").register(&pool);
        hash.try_grow(80).unwrap();
        assert!(hash.try_grow(40).is_err());
        own.set_limit(200);
        hash.try_grow(40).unwrap();
        // two that spill share the 80 that are left
        let (a, b) = (MemoryConsumer::new("a").with_can_spill(true).register(&pool), MemoryConsumer::new("b").with_can_spill(true).register(&pool));
        a.try_grow(40).unwrap();
        assert!(a.try_grow(1).is_err());
        b.try_grow(40).unwrap();
        own.set_limit(50);
        assert!(b.try_grow(1).is_err());
        drop((a, b, hash));
        assert_eq!(pool.reserved(), 0);
    }
}
