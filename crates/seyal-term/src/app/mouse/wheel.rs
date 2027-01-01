use super::*;

#[derive(Clone, PartialEq, Eq)]
pub(in crate::app) enum WheelDestination {
    Terminal(String),
    Sidebar,
    RightPanel,
}

#[derive(Default)]
pub(in crate::app) struct WheelRemainder {
    destination: Option<(WheelDestination, ModifiersState)>,
    lines: f64,
}

impl WheelRemainder {
    pub(in crate::app) fn accumulate(
        &mut self,
        destination: &WheelDestination,
        modifiers: ModifiersState,
        delta: MouseScrollDelta,
        phase: TouchPhase,
        cell_height: f32,
    ) -> i32 {
        // A new gesture starts from a whole row, so a leftover part of the last one never turns
        // into a surprise row.
        if phase == TouchPhase::Started {
            self.lines = 0.0;
        }
        if !self
            .destination
            .as_ref()
            .is_some_and(|(last, mods)| last == destination && *mods == modifiers)
        {
            self.destination = Some((destination.clone(), modifiers));
            self.lines = 0.0;
        }
        // Winit supplies the system's scroll direction and momentum. Convert from content
        // movement to the viewport direction, and keep the part smaller than one row.
        let delta = match delta {
            MouseScrollDelta::LineDelta(_, y) => f64::from(y),
            MouseScrollDelta::PixelDelta(p) => p.y / f64::from(cell_height),
        };
        if !delta.is_finite() {
            return 0;
        }
        let lines = self.lines - delta;
        self.lines = lines.fract();
        if matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            self.lines = 0.0;
        }
        lines.trunc() as i32
    }
}

