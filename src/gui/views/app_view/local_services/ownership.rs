use super::*;
use rustman_application::simulator::SimulatorId;

/// Dialogs target an instance, never the currently selected protocol or profile.
pub(super) fn current_instance(
    owner: &WeakEntity<RustmanAppView>,
    kind: SimulatorKind,
    id: &SimulatorId,
    cx: &App,
) -> bool {
    owner.upgrade().is_some_and(|owner| {
        let owner = owner.read(cx);
        !owner.workspaces.frozen
            && !owner.shutdown_pending
            && !owner.local_services.pending.contains(&kind)
            && owner.local_services.instances.get(&kind).is_some_and(|instance| {
                &instance.id == id && instance.state == SimulatorState::Ready
            })
    })
}
