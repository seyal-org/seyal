//! Why a request for a change to one run of an agent is not sent.

/// Why a request meant for one run of an agent is not sent: the name is now another run's, or
/// nothing.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::app) enum RunMismatch<'a> {
    Another(&'a str),
    NotRunning(&'a str),
}

impl std::fmt::Display for RunMismatch<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Another(agent) => write!(
                f,
                "{agent} is now working on another run. Open that run to ask it for a change."
            ),
            Self::NotRunning(agent) => write!(
                f,
                "{agent} is not running this work now. Start it again to ask it for a change."
            ),
        }
    }
}
