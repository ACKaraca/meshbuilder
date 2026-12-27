//! The timeline: the shown frame, playing, and the keys of the selected objects.

use std::collections::BTreeSet;

use arc_app::shell::{Action, Panel, PanelContext};
use arc_base::ObjectId;
use arc_doc::Snapshot;
use arc_ui::egui::{self, Align2, Rect, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2};
use arc_ui::{Intent, LineAction, resolve};
use meshbuilder_commands::animation::{MOVE_KEYS, SET_INTERPOLATION};
use meshbuilder_commands::scene::SET_SCENE;
use meshbuilder_model::animation::{MAX_FRAME, key_frames};
use meshbuilder_model::material::SceneSettings;
use meshbuilder_model::scene::{self, SceneObject};
use serde_json::{Value, json};

use crate::form::{Number, Unit, label, number};
use crate::live::Live;
use crate::playing::{BACK, FORWARD, KEY, PLAY, REMOVE_KEY, TO_END, TO_START};

struct Message {
    message_id: &'static str,
}

/// The buttons: the text they send, their icon and their name.
const BUTTONS: [(&str, &str, Message); 7] = [
    (
        TO_START,
        "to-start",
        Message {
            message_id: "mb-ui-to-start",
        },
    ),
    (
        BACK,
        "step-back",
        Message {
            message_id: "mb-ui-step-back",
        },
    ),
    (
        PLAY,
        "play",
        Message {
            message_id: "mb-ui-play",
        },
    ),
    (
        FORWARD,
        "step-forward",
        Message {
            message_id: "mb-ui-step-forward",
        },
    ),
    (
        TO_END,
        "to-end",
        Message {
            message_id: "mb-ui-to-end",
        },
    ),
    (
        KEY,
        "key-add",
        Message {
            message_id: "mb-ui-key-add",
        },
    ),
    (
        REMOVE_KEY,
        "key-delete",
        Message {
            message_id: "mb-ui-key-remove",
        },
    ),
];
const PAUSE: Message = Message {
    message_id: "mb-ui-pause",
};
const TRACK: Message = Message {
    message_id: "mb-ui-track",
};

/// The ways from a key to the next one, as the command names them.
const WAYS: [&str; 6] = [
    "smooth",
    "linear",
    "constant",
    "ease_in",
    "ease_out",
    "ease_in_out",
];

/// How near a key the pointer grabs it, in points.
const REACH: f32 = 6.0;

/// The frames of a scene on the width of the panel.
#[derive(Debug, Clone, Copy)]
struct Ruler {
    rect: Rect,
    start: i32,
    end: i32,
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "frames are at most a million, places on the screen are f32"
)]
impl Ruler {
    fn span(&self) -> f32 {
        ((self.end - self.start) as f32).max(1.0)
    }

    fn x(&self, frame: i32) -> f32 {
        self.rect.left() + (frame - self.start) as f32 / self.span() * self.rect.width()
    }

    /// The frame at `x`, inside the scene.
    fn frame(&self, x: f32) -> i32 {
        let part = (x - self.rect.left()) / self.rect.width().max(1.0);
        let frame = self.start + (part.clamp(0.0, 1.0) * self.span()).round() as i32;
        frame.clamp(self.start, self.end)
    }

    /// The round number of frames between two labels.
    fn step(&self) -> i32 {
        let least = self.span() / (self.rect.width() / 56.0).max(1.0);
        let mut step = 1;
        for factor in [5, 2].into_iter().cycle().take(14) {
            if step as f32 >= least {
                break;
            }
            step *= factor;
        }
        step
    }
}

/// The frame shown `seconds` after `from` was, at the speed of the scene and from its start again
/// after its end.
#[allow(clippy::cast_possible_truncation, reason = "a frame of the scene")]
fn played(settings: &SceneSettings, from: i32, seconds: f64) -> i32 {
    let count = f64::from(settings.end - settings.start) + 1.0;
    let passed = (seconds.max(0.0) * f64::from(settings.rate)).floor();
    let at = f64::from(from.clamp(settings.start, settings.end) - settings.start) + passed;
    settings.start + at.rem_euclid(count) as i32
}

/// The panel of the timeline.
#[derive(Debug)]
pub struct TimelinePanel {
    live: Live,
    /// When playing began, and the frame shown then.
    since: Option<(f64, i32)>,
    /// The key being dragged and where it is now.
    dragged: Option<(i32, i32)>,
}

/// The objects whose keys are shown: the selected ones, or all without a selection.
fn shown_objects(snapshot: &Snapshot, selection: &[ObjectId]) -> Vec<ObjectId> {
    if selection.is_empty() {
        let all = scene::objects(snapshot).unwrap_or_default();
        return all.into_keys().collect();
    }
    selection.to_vec()
}

impl TimelinePanel {
    /// The timeline of the frame in `live`.
    #[must_use]
    pub fn new(live: Live) -> Self {
        Self {
            live,
            since: None,
            dragged: None,
        }
    }

    /// Goes on with playing.
    fn play(&mut self, ui: &Ui, settings: &SceneSettings, time: f64) {
        if !self.live.playing() {
            self.since = None;
            return;
        }
        let (began, from) = *self.since.get_or_insert((time, self.live.frame()));
        self.live.set_frame(played(settings, from, time - began));
        ui.ctx().request_repaint();
    }

    /// The buttons and the numbers of the scene.
    fn controls(&mut self, ui: &mut Ui, cx: &mut PanelContext<'_>, settings: &SceneSettings) {
        let localize = cx.localize;
        let playing = self.live.playing();
        ui.horizontal(|ui| {
            for (text, icon, message) in &BUTTONS {
                let (icon, message) = if *text == PLAY && playing {
                    ("pause", &PAUSE)
                } else {
                    (*icon, message)
                };
                let name = resolve(localize, message.message_id, &[]);
                let size = Vec2::splat(ui.spacing().interact_size.y * 0.8);
                let color = ui.visuals().text_color();
                let button = match cx.icons.and_then(|i| i.image(icon, size, color)) {
                    Some(image) => egui::Button::image(image),
                    None => egui::Button::new(name.clone()),
                };
                let response = ui.add(button.frame(false));
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, true, name.clone())
                });
                if response.on_hover_text(&name).clicked() {
                    let line = LineAction::Submit((*text).to_owned());
                    cx.actions.push(Action::Line(line));
                }
            }
            ui.separator();
            let separator = arc_ui::decimal_separator(cx.language);
            let far = f64::from(MAX_FRAME);
            let field = |ui: &mut Ui, name: &str, value: f64, least: f64, most: f64| {
                let kind = Number {
                    whole: true,
                    min: least,
                    max: most,
                    width: Some(52.0),
                    ..Number::of(Unit::Plain)
                };
                let text = label(localize, name);
                ui.label(&text);
                number(ui, &text, value, kind, separator, false)
            };
            let frame = f64::from(self.live.frame());
            if let Some(frame) = field(ui, "frame", frame, -far, far) {
                #[allow(clippy::cast_possible_truncation, reason = "the range of the field")]
                self.live.set_frame(frame as i32);
            }
            let (start, end) = (f64::from(settings.start), f64::from(settings.end));
            let limits = [
                ("start", start, -far, end),
                ("end", end, start, far),
                ("rate", f64::from(settings.rate), 1.0, 240.0),
            ];
            for (name, value, least, most) in limits {
                if let Some(new) = field(ui, name, value, least, most) {
                    #[allow(clippy::cast_possible_truncation, reason = "the range of the field")]
                    let changed = json!({name: new as i32});
                    let intent = Intent::new(SET_SCENE).with("settings", changed);
                    cx.actions.push(Action::Line(LineAction::Invoke(intent)));
                }
            }
        });
    }

    /// The ruler with the keys and the shown frame.
    fn track(
        &mut self,
        ui: &mut Ui,
        cx: &mut PanelContext<'_>,
        settings: &SceneSettings,
        (objects, keys): (&[ObjectId], &BTreeSet<i32>),
    ) {
        let height = ui.available_height().clamp(28.0, 64.0);
        let size = vec2(ui.available_width(), height);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let name = resolve(cx.localize, TRACK.message_id, &[]);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, &name));
        let ruler = Ruler {
            rect: rect.shrink2(vec2(14.0, 0.0)),
            start: settings.start,
            end: settings.end,
        };
        let near = |x: f32| {
            let away = |frame: &i32| (ruler.x(*frame) - x).abs();
            let first = keys.iter().min_by(|a, b| away(a).total_cmp(&away(b)));
            first.copied().filter(|frame| away(frame) <= REACH)
        };
        let row = rect.bottom() - 12.0;
        if let Some(at) = response.interact_pointer_pos() {
            if response.drag_started() || response.is_pointer_button_down_on() {
                // The upper half always moves the shown frame, so a key never blocks it.
                let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(at);
                if response.drag_started() && origin.y > row - 10.0 {
                    self.dragged = near(origin.x).map(|key| (key, key));
                }
            }
            let frame = ruler.frame(at.x);
            match &mut self.dragged {
                Some((_, to)) => *to = frame,
                None if response.is_pointer_button_down_on() || response.clicked() => {
                    self.live.set_playing(false);
                    self.live.set_frame(frame);
                }
                None => {}
            }
        }
        if response.drag_stopped()
            && let Some((from, to)) = self.dragged.take()
            && from != to
        {
            let ids: Vec<String> = objects.iter().map(ToString::to_string).collect();
            let intent = Intent::new(MOVE_KEYS)
                .with("objects", ids)
                .with("frames", vec![from])
                .with("by", to - from);
            cx.actions.push(Action::Line(LineAction::Invoke(intent)));
        }
        self.ways(cx, &response, objects, keys);
        let painter = ui.painter_at(rect);
        let visuals = ui.visuals();
        painter.rect_filled(rect, 3.0, visuals.extreme_bg_color);
        let faint = Stroke::new(1.0, visuals.weak_text_color());
        let step = ruler.step();
        let mut frame = settings.start + (-settings.start).rem_euclid(step);
        while frame <= settings.end {
            let x = ruler.x(frame);
            painter.line_segment([pos2(x, rect.top() + 14.0), pos2(x, row)], faint);
            painter.text(
                pos2(x, rect.top() + 1.0),
                Align2::CENTER_TOP,
                frame,
                egui::FontId::proportional(10.0),
                visuals.weak_text_color(),
            );
            frame += step;
        }
        let shown = self.live.frame();
        let accent = visuals.selection.bg_fill;
        let x = ruler.x(shown);
        painter.line_segment(
            [pos2(x, rect.top()), pos2(x, rect.bottom())],
            Stroke::new(2.0, accent),
        );
        for key in keys {
            let at = match self.dragged {
                Some((from, to)) if from == *key => to,
                _ => *key,
            };
            let color = if at == shown {
                accent
            } else {
                cx.colors.warning
            };
            let (x, r) = (ruler.x(at), 5.0);
            let points = vec![
                pos2(x - r, row),
                pos2(x, row - r),
                pos2(x + r, row),
                pos2(x, row + r),
            ];
            painter.add(Shape::convex_polygon(points, color, Stroke::NONE));
        }
    }

    /// The menu that chooses the way from the key at the shown frame, or from all keys.
    fn ways(
        &self,
        cx: &mut PanelContext<'_>,
        response: &egui::Response,
        objects: &[ObjectId],
        keys: &BTreeSet<i32>,
    ) {
        if keys.is_empty() {
            return;
        }
        let frame = self.live.frame();
        response.context_menu(|ui| {
            let mut change = None;
            for way in WAYS {
                if ui.button(label(cx.localize, way)).clicked() {
                    change = Some(("interpolation", way));
                }
            }
            ui.separator();
            for after in ["hold", "repeat"] {
                if ui.button(label(cx.localize, after)).clicked() {
                    change = Some(("extrapolation", after));
                }
            }
            if let Some((name, value)) = change {
                let ids: Vec<String> = objects.iter().map(ToString::to_string).collect();
                let mut intent = Intent::new(SET_INTERPOLATION)
                    .with("objects", ids)
                    .with(name, value);
                if name == "interpolation" && keys.contains(&frame) {
                    intent = intent.with("frames", Value::from(vec![frame]));
                }
                cx.actions.push(Action::Line(LineAction::Invoke(intent)));
                ui.close();
            }
        });
    }
}

impl Panel for TimelinePanel {
    fn show(&mut self, ui: &mut Ui, cx: &mut PanelContext<'_>) {
        let (Some(view), Some(tab)) = (cx.view.as_deref(), cx.tab) else {
            return;
        };
        let Ok(tab) = cx.app.tab(tab) else {
            return;
        };
        let snapshot = tab.document().snapshot();
        let Ok((_, settings)) = SceneSettings::of(&snapshot) else {
            return;
        };
        self.play(ui, &settings, cx.time);
        let mut keyed = Vec::new();
        let mut keys = BTreeSet::new();
        for id in shown_objects(&snapshot, view.selection()) {
            let object = SceneObject::of(&snapshot, id);
            let frames = object.and_then(|o| key_frames(&o)).unwrap_or_default();
            if !frames.is_empty() {
                keyed.push(id);
                keys.extend(frames);
            }
        }
        self.controls(ui, cx, &settings);
        self.track(ui, cx, &settings, (&keyed, &keys));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playing_starts_again_after_the_last_frame() {
        let settings = SceneSettings {
            start: 10,
            end: 19,
            rate: 10,
            ..SceneSettings::default()
        };
        assert_eq!(played(&settings, 12, 0.0), 12);
        assert_eq!(played(&settings, 12, 0.35), 15);
        assert_eq!(played(&settings, 12, 0.8), 10);
        assert_eq!(played(&settings, 500, 1.0), 19);
    }

    #[test]
    fn a_place_on_the_ruler_leads_to_its_frame() {
        let ruler = Ruler {
            rect: Rect::from_min_size(pos2(20.0, 0.0), vec2(495.0, 40.0)),
            start: 1,
            end: 100,
        };
        for frame in [1, 37, 100] {
            assert_eq!(ruler.frame(ruler.x(frame)), frame);
        }
        assert_eq!([ruler.frame(-50.0), ruler.frame(9000.0)], [1, 100]);
        assert_eq!(ruler.step(), 50);
    }
}
