use std::sync::Arc;

use crate::runtime::Runtime;

/// Test seam: runs once, in the unlocked gap where a tick decided something about a route and has
/// not yet stored it, so a test can land another answer exactly there. Keyed by runtime, session
/// and place, so parallel tests never see each other's hooks.
#[cfg(test)]
pub(super) type GapHook = Box<dyn Fn(&Arc<Runtime>) + Send>;
#[cfg(test)]
pub(super) static GAP: std::sync::Mutex<Vec<(usize, String, &'static str, GapHook)>> =
    std::sync::Mutex::new(Vec::new());

#[cfg(test)]
pub(in crate::agents) fn gap_hook(rt: &Arc<Runtime>, session: &str, at: &str) {
    let key = Arc::as_ptr(rt) as usize;
    let hook = {
        let mut g = GAP.lock().unwrap_or_else(|e| e.into_inner());
        g.iter()
            .position(|(k, s, a, _)| *k == key && s == session && *a == at)
            .map(|i| g.remove(i).3)
    };
    if let Some(h) = hook {
        h(rt);
    }
}
#[cfg(not(test))]
pub(in crate::agents) fn gap_hook(_: &Arc<Runtime>, _: &str, _: &str) {}
