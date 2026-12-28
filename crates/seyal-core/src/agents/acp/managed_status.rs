//! ACP lifecycle projection used by managed runs and their permission bridge.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    Idle,
    Working,
    Blocked,
    Settled,
    CancelRequested,
    TakingOver,
    Cancelled,
    Refused,
    AdapterError,
}

impl Status {
    pub(crate) fn terminal(self) -> bool {
        matches!(
            self,
            Self::Settled | Self::Cancelled | Self::Refused | Self::AdapterError
        )
    }

    pub(crate) fn submission_settled(self) -> bool {
        matches!(self, Self::Settled | Self::Cancelled | Self::Refused)
    }

    pub(crate) fn can_prompt(self) -> bool {
        matches!(
            self,
            Self::Idle | Self::Settled | Self::Cancelled | Self::Refused
        )
    }

    pub(crate) fn projected(self) -> &'static str {
        match self {
            Self::Working | Self::CancelRequested | Self::TakingOver => "working",
            Self::Idle | Self::Settled | Self::Cancelled => "idle",
            Self::Blocked => "blocked",
            Self::Refused | Self::AdapterError => "failed",
        }
    }
}
