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
    pub observed_end: bool,
}

impl TurnRecord {
    pub(crate) fn reduce(&mut self, sample: Sample) -> Decision {
        let (state, source) = sample.lifecycle;
        let busy = matches!(state, State::Working | State::Blocked)
            && (source == Source::Reported
                || matches!(sample.observed, State::Working | State::Blocked));
        self.observe_acceptance(busy, sample.live, sample.fresh_stamp);
        let observed_end = (state, source) == (State::Idle, Source::Observed) && self.activity();
        let settled = sample.generation != 0
            && sample.live
            && !busy
            && !sample.blocked
            && (self.settled() || observed_end);
        Decision {
            settled,
            observed_end,
        }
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
        assert!(ready.observed_end && ready.settled);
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
