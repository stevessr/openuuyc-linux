//! Stylus forwarding state machine.
//!
//! A pen is a single tool, not a contact set: entering range and leaving it are
//! explicit edges while hover and tip contact travel as state snapshots the
//! host diffs against its injected device. Only OpenUUYC hosts that advertise
//! `openuuyc_stylus` receive it; everyone else keeps the touch fallback.
use crate::features::host::input::wire::{
    PEN_BUTTON_BARREL, PEN_BUTTON_SECONDARY, PEN_TOOL_ERASER, PEN_TOOL_PEN, PenState,
};

use super::touch::{Phase, Spot};

/// A normalized pen report from the platform.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Report {
    pub in_range: bool,
    pub contact: bool,
    pub tool: u8,
    pub pressure: f64,
    pub tilt_x: f64,
    pub tilt_y: f64,
    pub rotation: f64,
    pub buttons: u8,
}

impl Report {
    pub(crate) fn sanitized(mut self) -> Self {
        self.tool = if self.tool == PEN_TOOL_ERASER {
            PEN_TOOL_ERASER
        } else {
            PEN_TOOL_PEN
        };
        self.pressure = finite(self.pressure).clamp(0.0, 1.0);
        self.tilt_x = finite(self.tilt_x).clamp(-90.0, 90.0);
        self.tilt_y = finite(self.tilt_y).clamp(-90.0, 90.0);
        self.rotation = finite(self.rotation).clamp(0.0, 360.0);
        self.buttons &= PEN_BUTTON_BARREL | PEN_BUTTON_SECONDARY;
        self
    }
}

fn finite(value: f64) -> f64 {
    if value.is_finite() { value } else { 0.0 }
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Step {
    /// Not a remote pen event; leave it to the local UI.
    Local,
    /// Consumed without a wire frame (hover while the remote has no pen in
    /// range, or a stale tail after a flush).
    Held,
    Frame(PenState),
}

#[derive(Clone, Default)]
pub(crate) struct Forwarder {
    active: bool,
    screen: Option<i32>,
    tool: u8,
    buttons: u8,
    x: f64,
    y: f64,
}

impl Forwarder {
    #[cfg(test)]
    pub(crate) fn is_active(&self) -> bool {
        self.active
    }

    pub(crate) fn step(
        &mut self,
        phase: Phase,
        report: Report,
        spot: Option<Spot>,
        native: bool,
    ) -> Step {
        let report = report.sanitized();
        if !self.active {
            if !native {
                return Step::Local;
            }
            let Some((screen, x, y)) = spot else {
                return Step::Local;
            };
            // Hover alone never opens the remote tool: the platform does not
            // always report leaving range, so a hovered pen would otherwise
            // stay in proximity until the session ended.
            if !report.in_range || !report.contact || phase == Phase::Cancel {
                return Step::Held;
            }
            self.active = true;
            self.screen = Some(screen);
            self.tool = report.tool;
            self.buttons = report.buttons;
            self.x = x;
            self.y = y;
            return Step::Frame(PenState {
                kind: 1,
                tool: report.tool,
                contact: true,
                x,
                y,
                pressure: report.pressure,
                tilt_x: report.tilt_x,
                tilt_y: report.tilt_y,
                rotation: report.rotation,
                buttons: report.buttons,
            });
        }
        if phase == Phase::Cancel || !report.in_range {
            let kind = if phase == Phase::Cancel { 4 } else { 3 };
            self.active = false;
            self.screen = None;
            self.buttons = 0;
            return Step::Frame(PenState {
                kind,
                tool: self.tool,
                contact: false,
                x: 0.0,
                y: 0.0,
                pressure: 0.0,
                tilt_x: 0.0,
                tilt_y: 0.0,
                rotation: 0.0,
                buttons: 0,
            });
        }
        // A pen lifted while still hovering ends contact, not the tool. It
        // stays in range so the next stroke does not need a new enter edge.
        let Some((screen, x, y)) = spot else {
            // Off the video the pen lifts at its last position; a contact that
            // returns to the picture continues from where it landed.
            let (last_x, last_y) = (self.x, self.y);
            return Step::Frame(PenState {
                kind: 2,
                tool: self.tool,
                contact: false,
                x: last_x,
                y: last_y,
                pressure: 0.0,
                tilt_x: report.tilt_x,
                tilt_y: report.tilt_y,
                rotation: report.rotation,
                buttons: report.buttons,
            });
        };
        if self.screen != Some(screen) {
            self.active = false;
            self.screen = None;
            self.buttons = 0;
            return Step::Frame(PenState {
                kind: 3,
                tool: self.tool,
                contact: false,
                x: 0.0,
                y: 0.0,
                pressure: 0.0,
                tilt_x: 0.0,
                tilt_y: 0.0,
                rotation: 0.0,
                buttons: 0,
            });
        }
        self.tool = report.tool;
        self.buttons = report.buttons;
        self.x = x;
        self.y = y;
        Step::Frame(PenState {
            kind: 2,
            tool: report.tool,
            contact: report.contact,
            x,
            y,
            pressure: if report.contact { report.pressure } else { 0.0 },
            tilt_x: report.tilt_x,
            tilt_y: report.tilt_y,
            rotation: report.rotation,
            buttons: report.buttons,
        })
    }

    /// Releases the remote pen, for ownership boundaries and transport loss.
    pub(crate) fn clear(&mut self) -> Option<PenState> {
        self.buttons = 0;
        if !self.active {
            return None;
        }
        self.active = false;
        self.screen = None;
        Some(PenState {
            kind: 3,
            tool: self.tool,
            contact: false,
            x: 0.0,
            y: 0.0,
            pressure: 0.0,
            tilt_x: 0.0,
            tilt_y: 0.0,
            rotation: 0.0,
            buttons: 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(contact: bool) -> Report {
        Report {
            in_range: true,
            contact,
            tool: PEN_TOOL_PEN,
            pressure: if contact { 0.5 } else { 0.0 },
            tilt_x: -30.0,
            tilt_y: 45.0,
            rotation: 270.0,
            buttons: PEN_BUTTON_BARREL,
        }
    }

    #[test]
    fn hover_is_held_and_contact_opens_the_pen() {
        let mut f = Forwarder::default();
        assert_eq!(
            f.step(Phase::Move, report(false), Some((0, 0.25, 0.75)), true),
            Step::Held
        );
        let Step::Frame(state) = f.step(Phase::Start, report(true), Some((0, 0.25, 0.75)), true)
        else {
            panic!("expected enter");
        };
        assert_eq!(
            (state.kind, state.contact, state.tool),
            (1, true, PEN_TOOL_PEN)
        );
        assert!((state.x - 0.25).abs() < 1e-9);
        assert!(f.is_active());
        let Step::Frame(state) = f.step(Phase::End, report(false), Some((0, 0.25, 0.75)), true)
        else {
            panic!("expected hover");
        };
        assert_eq!((state.kind, state.contact), (2, false));
        let Step::Frame(state) = f.step(
            Phase::Move,
            Report {
                in_range: false,
                ..report(false)
            },
            Some((0, 0.25, 0.75)),
            true,
        ) else {
            panic!("expected leave");
        };
        assert_eq!(state.kind, 3);
        assert!(!f.is_active());
    }

    #[test]
    fn non_native_pen_is_local_and_clear_lifts_active_pen() {
        let mut f = Forwarder::default();
        assert_eq!(
            f.step(Phase::Start, report(true), Some((0, 0.5, 0.5)), false),
            Step::Local
        );
        assert!(matches!(
            f.step(Phase::Start, report(true), Some((0, 0.5, 0.5)), true),
            Step::Frame(_)
        ));
        let lift = f.clear().expect("active pen lifts");
        assert_eq!(lift.kind, 3);
        assert!(f.clear().is_none());
        assert_eq!(
            f.step(Phase::Move, report(false), Some((0, 0.5, 0.5)), true),
            Step::Held
        );
    }

    #[test]
    fn changing_screen_lifts_the_pen_and_bad_values_are_sanitized() {
        let mut f = Forwarder::default();
        let mut bad = report(true);
        bad.tool = 9;
        bad.pressure = f64::NAN;
        bad.tilt_x = 200.0;
        bad.buttons = 0xff;
        let Step::Frame(state) = f.step(Phase::Start, bad, Some((0, 0.5, 0.5)), true) else {
            panic!("expected enter");
        };
        assert_eq!(state.tool, PEN_TOOL_PEN);
        assert_eq!(state.pressure, 0.0);
        assert_eq!(state.tilt_x, 90.0);
        assert_eq!(state.buttons, PEN_BUTTON_BARREL | PEN_BUTTON_SECONDARY);
        let Step::Frame(state) = f.step(Phase::Move, report(true), Some((1, 0.5, 0.5)), true)
        else {
            panic!("expected lift");
        };
        assert_eq!(state.kind, 3);
        assert!(!f.is_active());
    }
}
