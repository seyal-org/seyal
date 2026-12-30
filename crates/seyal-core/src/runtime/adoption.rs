use super::Runtime;
use crate::proto::ErrorBody;
use std::sync::Arc;

impl Runtime {
    /// A runtime that takes the state-directory claim before a cold start.
    pub fn try_with_state(
        state_file: Option<std::path::PathBuf>,
    ) -> Result<Arc<Runtime>, ErrorBody> {
        Self::try_with_state_mode(state_file, false)
    }

    /// A tentative live-handoff successor must not prune shared credentials or report paths
    /// before the predecessor commits the socket takeover.
    pub fn try_with_state_for_adoption(
        state_file: Option<std::path::PathBuf>,
    ) -> Result<Arc<Runtime>, ErrorBody> {
        Self::try_with_state_mode(state_file, true)
    }

    fn try_with_state_mode(
        state_file: Option<std::path::PathBuf>,
        defer_handoff_cleanup: bool,
    ) -> Result<Arc<Runtime>, ErrorBody> {
        crate::userconfig::check_configured_channel()?;
        let claim = state_file
            .as_ref()
            .and_then(|file| file.parent())
            .map(crate::statelock::acquire)
            .transpose()?;
        let adoption_tokens = defer_handoff_cleanup
            .then(|| {
                crate::security::token::Tokens::load_tentative(
                    state_file
                        .as_ref()
                        .and_then(|file| file.parent())
                        .map(|dir| dir.join("ext").join("tokens.json")),
                )
            })
            .transpose()?;
        Ok(Self::build_with_state(
            state_file,
            claim,
            crate::device_policy::PolicySources::system(),
            defer_handoff_cleanup,
            adoption_tokens,
        ))
    }
}
