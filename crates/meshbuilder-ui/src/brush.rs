//! The brush of the window: taking it up, leading it over the selected object and laying it down.

use arc_app::shell::InteractionContext;
use arc_base::{Error, Result};
use arc_ui::egui::PointerButton;
use arc_ui::{OptionControl, PointerEvent, PointerKind};
use meshbuilder_commands::sculpt::SCULPT;
use meshbuilder_commands::tools::setting_label;
use meshbuilder_model::sculpt::{Brush, BrushKind};

use crate::error::codes;
use crate::focus::users;
use crate::interaction::MeshInteraction;
use crate::pick::{Mode, Pointer};
use crate::sculpt::{Held, Sculpting};

struct Message {
    message_id: &'static str,
}

/// The brushes: the text that takes one up, its key and the name of its label.
const BRUSHES: [(BrushKind, &str, char, &str); 9] = [
    (BrushKind::Draw, "sculpt.draw", '1', "draw"),
    (BrushKind::Clay, "sculpt.clay", '2', "clay"),
    (BrushKind::Smooth, "sculpt.smooth", '3', "smooth"),
    (BrushKind::Grab, "sculpt.grab", '4', "grab"),
    (BrushKind::Inflate, "sculpt.inflate", '5', "inflate"),
    (BrushKind::Flatten, "sculpt.flatten", '6', "flatten"),
    (BrushKind::Pinch, "sculpt.pinch", '7', "pinch"),
    (BrushKind::Crease, "sculpt.crease", '8', "crease"),
    (BrushKind::Scrape, "sculpt.scrape", '9', "scrape"),
];

/// The option that lays the brush down.
pub(crate) const DONE: (&str, char) = ("sculpt.done", 'q');
const DONE_LABEL: Message = Message {
    message_id: "mb-ui-sculpt-done",
};

/// The brush that `text` takes up.
pub(crate) fn brush_of(text: &str) -> Option<BrushKind> {
    let found = BRUSHES.iter().find(|(_, id, ..)| *id == text);
    found.map(|(kind, ..)| *kind)
}

/// The strip while a brush is taken up.
pub(crate) fn options(sculpting: &Sculpting) -> Vec<OptionControl> {
    let current = sculpting.brush().brush;
    let brushes = BRUSHES.iter().map(|(kind, id, key, name)| OptionControl {
        id: (*id).into(),
        label: setting_label(name).unwrap_or(name).into(),
        shortcut: Some(*key),
        tooltip: None,
        selected: *kind == current,
    });
    let done = OptionControl {
        id: DONE.0.into(),
        label: DONE_LABEL.message_id.into(),
        shortcut: Some(DONE.1),
        tooltip: None,
        selected: false,
    };
    brushes.chain([done]).collect()
}

impl MeshInteraction {
    /// Takes `kind` up for the selected object, with the other settings as they were.
    pub(crate) fn take_up(&mut self, cx: &InteractionContext<'_>, kind: BrushKind) -> Result<()> {
        if let Some(sculpting) = &mut self.sculpting {
            let brush = Brush {
                brush: kind,
                ..*sculpting.brush()
            };
            return sculpting.set_brush(brush);
        }
        let object = match (self.object, cx.selection()) {
            (Some(object), _) if self.mode != Mode::Object => object,
            (_, [one]) => *one,
            _ => return Err(Error::new(codes::NO_OBJECT)),
        };
        self.set_mode(cx, Mode::Object);
        let brush = Brush {
            brush: kind,
            ..self.brush
        };
        self.last = None;
        self.sculpting = Some(Sculpting::new(
            &cx.document()?.snapshot(),
            object,
            brush,
            self.live.frame(),
        )?);
        Ok(())
    }

    /// Lays the brush down; its settings stay for the next time.
    pub(crate) fn lay_down(&mut self, cx: &InteractionContext<'_>) {
        self.stop_stroke(cx);
        if let Some(sculpting) = self.sculpting.take() {
            self.brush = *sculpting.brush();
        }
    }

    /// Escape ends a running stroke, and between strokes lays the brush down.
    pub(crate) fn stop_brush(&mut self, cx: &InteractionContext<'_>) {
        if self.sculpting.as_ref().is_some_and(Sculpting::is_running) {
            self.stop_stroke(cx);
        } else {
            self.lay_down(cx);
        }
    }

    /// Ends the running stroke without a result.
    fn stop_stroke(&mut self, cx: &InteractionContext<'_>) {
        if let Some(sculpting) = &mut self.sculpting
            && sculpting.is_running()
        {
            // The brush was checked when the stroke began.
            let _ = sculpting.cancel();
            self.show_stroke(cx, true);
        }
    }

    /// Shows the mesh under the brush, or with `document` the one of the document again.
    fn show_stroke(&mut self, cx: &InteractionContext<'_>, document: bool) {
        let Some(sculpting) = &mut self.sculpting else {
            return;
        };
        let mesh = sculpting.mesh();
        if document {
            self.live.set_mesh(mesh, None);
        } else if let Some((mesh, shown)) = sculpting.preview() {
            self.live.set_mesh(mesh, Some(shown));
        } else {
            return;
        }
        if let Ok(document) = cx.document() {
            cx.ask_extraction(&users(&document.snapshot(), mesh));
        }
    }

    /// Brings the brush up to the document and shows the running stroke.
    pub(crate) fn brush_frame(&mut self, cx: &InteractionContext<'_>) {
        let (Some(sculpting), Ok(document)) = (&mut self.sculpting, cx.document()) else {
            return;
        };
        let other = cx.selection() != [sculpting.object()];
        if other || sculpting.refresh(&document.snapshot()).is_err() {
            self.lay_down(cx);
            return;
        }
        self.show_stroke(cx, false);
    }

    /// Leads the brush: whether `event` belongs to it.
    pub(crate) fn brush_pointer(
        &mut self,
        cx: &InteractionContext<'_>,
        pointer: &Pointer,
        event: &PointerEvent,
    ) -> bool {
        let Some(sculpting) = &mut self.sculpting else {
            return false;
        };
        let primary = event.button == Some(PointerButton::Primary);
        match event.kind {
            PointerKind::Move if sculpting.is_running() => sculpting.drag(pointer),
            PointerKind::Move => {
                sculpting.hover(pointer);
                return false;
            }
            PointerKind::Press if primary && !cx.read_only() => {
                let held = Held {
                    invert: event.modifiers.command,
                    smooth: event.modifiers.shift,
                };
                // The brush was checked when it was set.
                let _ = sculpting.press(pointer, held);
            }
            PointerKind::Release if primary && sculpting.is_running() => {
                sculpting.drag(pointer);
                self.stroke = sculpting.release();
            }
            _ => {}
        }
        // Clicks beside the surface leave the selection alone, so the brush stays.
        primary
    }

    /// Runs the command of the stroke that ended: whether there was one.
    pub(crate) fn take_stroke(&mut self, cx: &InteractionContext<'_>) -> Result<bool> {
        let Some(params) = self.stroke.take() else {
            return Ok(false);
        };
        let result = self.run(cx, SCULPT, params);
        if result.is_err()
            && let Some(sculpting) = &mut self.sculpting
        {
            let _ = sculpting.cancel();
        }
        self.show_stroke(cx, true);
        result.map(|_| true)
    }

    /// The keys of the brush: whether `letter` is one.
    pub(crate) fn brush_key(&mut self, letter: char) -> bool {
        let Some(sculpting) = &mut self.sculpting else {
            return false;
        };
        match letter {
            '[' | 'a' => sculpting.scale_radius(1.0 / 1.15),
            ']' | 's' => sculpting.scale_radius(1.15),
            '{' | 'A' => sculpting.change_strength(-0.05),
            '}' | 'S' => sculpting.change_strength(0.05),
            key if key == DONE.1 => {
                self.brush = *sculpting.brush();
                self.sculpting = None;
            }
            key => {
                let Some((kind, ..)) = BRUSHES.iter().find(|(_, _, k, _)| *k == key) else {
                    return false;
                };
                let brush = Brush {
                    brush: *kind,
                    ..*sculpting.brush()
                };
                // Only the kind changes, which every setting goes with.
                let _ = sculpting.set_brush(brush);
            }
        }
        true
    }
}
