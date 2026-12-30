//! The turn reducer is pure. Callers first verify the occupancy, submission and report sequence
//! under the registry lock. All consumers then read the same decision for that live sample.
use super::{Source, State, TurnRecord};

pub(crate) struct Sample {
    pub generation: u64,
    pub live: bool,
    pub blocked: bool,
    pub observed: State,
    pub lifecycle: (State, Source),
    pub fresh_stamp: bool,
}

pub(crate) struct Decision {
    pub settled: bool,
}

impl TurnRecord {
    pub(crate) fn reduce(&mut self, sample: Sample) -> Decision {
        let (state, source) = sample.lifecycle;
        let busy = matches!(state, State::Working | State::Blocked)
            && (source == Source::Reported
                || matches!(sample.observed, State::Working | State::Blocked));
        let terminal = matches!(state, State::Idle | State::Done | State::Failed);
        self.observe_acceptance(
            busy,
            sample.live && terminal && !sample.blocked,
            sample.fresh_stamp,
        );
        let observed_end = (state, source) == (State::Idle, Source::Observed) && self.activity();
        if observed_end {
            self.acceptance = super::Acceptance::Observed;
        }
        // Expiring a status badge does not retract a witnessed end. An unknown
        // screen can never establish an end, and any new work revokes the receipt.
        // A post-turn input barrier can still say "working" while the live prompt
        // is quiet. It keeps the input guard closed without inventing new activity.
        let retained_stamp = self.confirmed_end()
            && source == Source::Observed
            && matches!(state, State::Unknown | State::Working)
            && matches!(sample.observed, State::Unknown | State::Idle);
        let settled = sample.generation != 0
            && sample.live
            && !sample.blocked
            && (retained_stamp || (terminal && (self.settled() || observed_end)));
        Decision { settled }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(state: State) -> Sample {
        Sample {
            generation: 11,
            live: true,
            blocked: false,
            observed: state,
            lifecycle: (state, Source::Observed),
            fresh_stamp: false,
        }
    }

    #[test]
    fn an_unknown_screen_does_not_publish_a_pending_or_previous_end() {
        let mut turn = TurnRecord::default();
        turn.note_stamped(State::Done);
        assert!(!turn.reduce(sample(State::Unknown)).settled);
        assert!(turn.reduce(sample(State::Idle)).settled);
        assert!(!turn.reduce(sample(State::Unknown)).settled);
        assert!(!turn.reduce(sample(State::Blocked)).settled);
    }

    #[test]
    fn an_observed_completion_receipt_survives_viewport_unknown_but_not_new_work() {
        let mut turn = TurnRecord::default();
        turn.note_stamped(State::Working);
        assert!(turn.reduce(sample(State::Idle)).settled);
        assert!(turn.reduce(sample(State::Unknown)).settled);
        assert!(!turn.reduce(sample(State::Working)).settled);
        assert!(!turn.reduce(sample(State::Unknown)).settled);
    }

    #[test]
    fn a_witnessed_stamp_survives_display_expiry_but_not_later_work() {
        let mut turn = TurnRecord::default();
        turn.note_stamped(State::Idle);
        let end = Sample {
            lifecycle: (State::Idle, Source::Reported),
            fresh_stamp: true,
            ..sample(State::Unknown)
        };
        assert!(turn.reduce(end).settled);
        assert!(turn.reduce(sample(State::Unknown)).settled);
        assert!(
            turn.reduce(Sample {
                lifecycle: (State::Working, Source::Observed),
                ..sample(State::Idle)
            })
            .settled
        );
        assert!(!turn.reduce(sample(State::Working)).settled);
        assert!(!turn.reduce(sample(State::Unknown)).settled);
        assert!(!turn.reduce(sample(State::Idle)).settled);
    }

    #[test]
    fn settlement_needs_a_current_turn_and_fresh_evidence_and_is_withdrawn_on_continuation() {
        let mut turn = TurnRecord::default();
        assert!(!turn.reduce(sample(State::Idle)).settled);
        turn.note_stamped(State::Done);
        assert!(
            !turn
                .reduce(Sample {
                    live: false,
                    ..sample(State::Idle)
                })
                .settled
        );
        assert!(
            !turn
                .reduce(Sample {
                    blocked: true,
                    ..sample(State::Idle)
                })
                .settled
        );
        assert!(turn.reduce(sample(State::Idle)).settled);
        assert!(!turn.reduce(sample(State::Working)).settled);
        assert!(!turn.reduce(sample(State::Unknown)).settled);
        assert!(!turn.reduce(sample(State::Idle)).settled);
        turn.note_stamped(State::Working);
        let ready = turn.reduce(sample(State::Idle));
        assert!(ready.settled);
        assert!(
            !turn
                .reduce(Sample {
                    generation: 0,
                    ..sample(State::Idle)
                })
                .settled
        );
    }
}
