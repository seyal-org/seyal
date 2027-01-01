//! Bounded command reads on the session's observation path. Tick wakes the owner of the VT.

use std::sync::{Mutex, mpsc};

use crate::engine::vt::command_results::{Query, Reply};
use crate::sync::LockExt;

use super::super::{ENGINE_REPLY_TIMEOUT, EngineTimeout, Msg, Session};

#[derive(Default)]
pub(in crate::session) struct Commands {
    pending: Mutex<Option<(Query, mpsc::Sender<Reply>)>>,
}

impl Commands {
    pub(in crate::session) fn take(&self) -> Option<(Query, mpsc::Sender<Reply>)> {
        self.pending.locked().take()
    }
}

impl Session {
    pub(crate) fn command_results(&self, query: Query) -> Result<Reply, EngineTimeout> {
        let (send, recv) = mpsc::channel();
        {
            let mut pending = self.interest.commands.pending.locked();
            if pending.is_some() {
                return Err(EngineTimeout);
            }
            let wake = self.tx.try_send(Msg::Tick);
            match wake {
                Ok(()) => *pending = Some((query, send)),
                Err(mpsc::TrySendError::Disconnected(_)) => return Ok(Reply::Unavailable),
                Err(mpsc::TrySendError::Full(_)) => return Err(EngineTimeout),
            }
        }
        recv.recv_timeout(ENGINE_REPLY_TIMEOUT)
            .map_err(|_| EngineTimeout)
    }
}
