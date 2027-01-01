/// Who awaits what, for the deadlock refusal. Approval grants, routes and decisions (AGT-069)
/// are core's (`Inner.approvals`), not here.
#[derive(Default)]
pub(crate) struct OrchState {
    /// (await id, optional agent waiter, which tasks). Owner waits are recorded too so eviction
    /// cannot remove a task while its rows are being assembled.
    pub awaiting: Vec<(u64, Option<String>, Vec<String>)>,
    pub next_await: u64,
}
