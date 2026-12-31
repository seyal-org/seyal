//! Stillness of a profile-verified empty rendered composer.
use std::time::{Duration, Instant};

use crate::agents::manifest::ActiveMarker;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ComposerProof {
    pub(crate) fingerprint: u64,
    pub(crate) manifest: usize,
    pub(crate) screen_epoch: u64,
    first_seen: Instant,
}

#[derive(Clone, Default)]
pub(crate) struct ComposerIdle {
    latest: Option<(u64, Instant)>,
    block: Option<(ActiveMarker, ComposerProof)>,
}

impl ComposerIdle {
    pub(crate) fn contains(&self, proof: ComposerProof) -> bool {
        self.block
            .as_ref()
            .is_some_and(|(_, block)| *block == proof)
    }

    /// The caller fences the occupant and report identities. A new submission replaces this
    /// record; a report clears it. An older snapshot cannot replace newer observations.
    pub(crate) fn observe(
        &mut self,
        publication: u64,
        now: Instant,
        sample: Option<(ActiveMarker, u64, u64)>,
        window: Duration,
    ) -> Result<(Option<ComposerProof>, Option<Instant>), ()> {
        if self
            .latest
            .is_some_and(|latest| latest > (publication, now))
        {
            return Err(());
        }
        self.latest = Some((publication, now));
        let Some((marker, fingerprint, screen_epoch)) = sample else {
            self.block = None;
            return Ok((None, None));
        };
        if let Some((old_marker, proof)) = &self.block
            && *old_marker == marker
            && proof.fingerprint == fingerprint
            && proof.screen_epoch == screen_epoch
        {
            let deadline = proof.first_seen + window;
            return Ok(if now >= deadline {
                (Some(*proof), None)
            } else {
                (None, Some(deadline))
            });
        }
        self.block = Some((
            marker.clone(),
            ComposerProof {
                fingerprint,
                manifest: marker.identity(),
                screen_epoch,
                first_seen: now,
            },
        ));
        // The first sample never settles, even with a zero window.
        Ok((None, Some(now + window)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animated_composer_receipt_requires_two_samples_and_resets_after_work() {
        let start = Instant::now();
        let window = Duration::from_millis(300);
        let marker = ActiveMarker::fresh();
        let mut idle = ComposerIdle::default();
        let mut sample = |generation, offset_ms, fingerprint: Option<u64>| {
            idle.observe(
                generation,
                start + Duration::from_millis(offset_ms),
                fingerprint.map(|block| (marker.clone(), block, 1)),
                window,
            )
        };

        assert_eq!(sample(1, 0, Some(7)).unwrap().1, Some(start + window));
        assert!(sample(7, 299, Some(7)).unwrap().0.is_none());
        let receipt = sample(8, 300, Some(7)).unwrap().0.unwrap();
        assert!(sample(9, 350, None).unwrap().0.is_none());
        assert!(sample(8, 360, Some(7)).is_err(), "stale idle publication");
        assert!(sample(10, 400, Some(7)).unwrap().0.is_none());
        assert!(
            sample(11, 701, Some(8)).unwrap().0.is_none(),
            "status changed"
        );
        let new = sample(17, 1001, Some(8)).unwrap().0.unwrap();
        assert!(!idle.contains(receipt));
        assert!(idle.contains(new));
        idle = ComposerIdle::default();
        assert!(!idle.contains(new), "report or submission reset");
    }
}
