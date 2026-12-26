//! Process-wide admission bound for stdio plugins.

use std::sync::atomic::{AtomicUsize, Ordering};

/// With 1 MiB lines and 16 queued responses, this caps worst-case buffered
/// plugin output to approximately 272 MiB across the process.
const MAX_ACTIVE_PLUGINS: usize = 16;

pub(super) static PROCESS_SLOTS: PluginSlots = PluginSlots::new(MAX_ACTIVE_PLUGINS);

pub(super) struct PluginSlots {
    active: AtomicUsize,
    maximum: usize,
}

impl PluginSlots {
    const fn new(maximum: usize) -> Self {
        Self {
            active: AtomicUsize::new(0),
            maximum,
        }
    }

    pub(super) fn acquire(&self) -> Option<PluginPermit<'_>> {
        let mut active = self.active.load(Ordering::Acquire);
        loop {
            if active >= self.maximum {
                return None;
            }
            match self.active.compare_exchange_weak(
                active,
                active + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some(PluginPermit { slots: self }),
                Err(current) => active = current,
            }
        }
    }
}

pub(super) struct PluginPermit<'a> {
    slots: &'a PluginSlots,
}

impl Drop for PluginPermit<'_> {
    fn drop(&mut self) {
        self.slots.active.fetch_sub(1, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::PluginSlots;

    #[test]
    fn admission_is_bounded_and_released_after_drop() {
        let slots = PluginSlots::new(2);
        let first = slots.acquire();
        let second = slots.acquire();
        assert!(first.is_some());
        assert!(second.is_some());
        assert!(slots.acquire().is_none());

        drop(first);
        assert!(slots.acquire().is_some());
    }
}
