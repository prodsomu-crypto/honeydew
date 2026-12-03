//! Radiant's original JUCE effect editor, rendered as an image surface in the rack.
//! Honeydew supplies only the card bounds and pointer forwarding; all plugin controls,
//! meters, graphs, preset UI and editor layout come from Radiant's JUCE components.

use std::time::Duration;

use eframe::egui::{
    self, Color32, ColorImage, Id, Pos2, Rect, Sense, TextureHandle, TextureOptions, Ui, Vec2,
    pos2, vec2,
};
use honeydew_audio::radiant::NativeRadiantEditor;

use crate::song::ModuleInstance;

const FRAME_INTERVAL: f64 = 1.0 / 24.0;
const DOUBLE_TAP_S: f64 = 0.4;
const DOUBLE_TAP_PT: f32 = 12.0;
const LONG_PRESS_S: f64 = 0.48;

#[derive(Default)]
pub(crate) struct RadiantCard {
    editor: Option<NativeRadiantEditor>,
    texture: Option<TextureHandle>,
    size: (usize, usize),
    last_painted: f64,
    pressed: bool,
    last_pointer: Option<Pos2>,
    last_click: Option<(f64, Pos2)>,
    press_started: f64,
    press_origin: Option<Pos2>,
    long_press_sent: bool,
    right_pressed: bool,
}

impl std::fmt::Debug for RadiantCard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RadiantCard")
            .field("size", &self.size)
            .field("has_editor", &self.editor.is_some())
            .finish()
    }
}

pub(crate) fn size(card: Option<&RadiantCard>, module: &ModuleInstance) -> (usize, usize) {
    card.map(|card| card.size)
        .filter(|&(w, h)| w > 0 && h > 0)
        .unwrap_or_else(|| {
            let _ = module;
            (900, 620)
        })
}

pub(crate) fn body_height(size: (usize, usize), width: f32) -> f32 {
    width * size.1 as f32 / size.0.max(1) as f32
}

pub(crate) fn fit(area: Rect, size: (usize, usize)) -> Rect {
    let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let scale = (area.width() / w).min(area.height() / h);
    Rect::from_center_size(area.center(), vec2(w, h) * scale)
}

/// Draws the editor at the supplied rect and returns the JUCE parameter indices changed by the editor.
/// Honeydew's ordinary module-change path then stores those values in the project and audio graph.
pub(crate) fn show(
    ui: &mut Ui,
    rect: Rect,
    module: &mut ModuleInstance,
    card: &mut RadiantCard,
) -> Vec<i32> {
    if card.editor.is_none() {
        card.editor = NativeRadiantEditor::new(module.type_id);
        if let Some(editor) = card.editor.as_ref() {
            card.size = editor.size();
        }
    }
    let Some(editor) = card.editor.as_mut() else {
        ui.painter()
            .rect_filled(rect, 0.0, Color32::from_rgb(20, 20, 24));
        return Vec::new();
    };

    let image_rect = Rect::from_min_size(
        rect.min,
        vec2(rect.width(), body_height(card.size, rect.width())),
    );
    let response = ui.interact(
        image_rect,
        Id::new(("radiant JUCE editor", module.instance_id)),
        Sense::click_and_drag(),
    );

    // Bring project/automation values into the JUCE editor before taking input.
    if module.params.len() > 1 {
        editor.set_parameters(&module.params[1..]);
    }

    let ctx = ui.ctx().clone();
    let pixels_per_point = ctx.pixels_per_point();
    let (position, pressed, down, released, secondary_pressed, secondary_released, scroll, now) =
        ctx.input(|input| {
            (
                input.pointer.interact_pos(),
                input.pointer.button_pressed(egui::PointerButton::Primary),
                input.pointer.button_down(egui::PointerButton::Primary),
                input.pointer.button_released(egui::PointerButton::Primary),
                input.pointer.button_pressed(egui::PointerButton::Secondary),
                input
                    .pointer
                    .button_released(egui::PointerButton::Secondary),
                input.raw_scroll_delta,
                input.time,
            )
        });

    let inside = response.hovered();
    let pointer = position.or(card.last_pointer);
    let mut interacted = false;
    if let Some(point) = pointer {
        let x = (point.x - image_rect.left()) * card.size.0 as f32 / image_rect.width().max(1.0);
        let y = (point.y - image_rect.top()) * card.size.1 as f32 / image_rect.height().max(1.0);

        if (pressed || secondary_pressed) {
            if inside {
                let clicks = card.last_click.map_or(1, |(time, last)| {
                    if now - time <= DOUBLE_TAP_S && last.distance(point) <= DOUBLE_TAP_PT {
                        2
                    } else {
                        1
                    }
                });
                card.last_click = Some((now, point));
                card.pressed = true;
                card.press_started = now;
                card.press_origin = Some(point);
                card.long_press_sent = false;
                card.right_pressed = secondary_pressed;
                editor.pointer(
                    x, y, point.x * pixels_per_point, point.y * pixels_per_point,
                    1, i32::from(secondary_pressed), clicks,
                );
            } else {
                // JUCE popup windows can extend beyond the painted editor surface.
                // Forward those presses to the active popup router; it ignores them
                // unless the pointer is over one of this editor's menu components.
                editor.pointer(
                    x, y, point.x * pixels_per_point, point.y * pixels_per_point,
                    4, i32::from(secondary_pressed), 1,
                );
                card.pressed = true;
                card.press_started = now;
                card.press_origin = Some(point);
                card.long_press_sent = false;
                card.right_pressed = secondary_pressed;
            }
            interacted = true;
        } else if (released || secondary_released) && card.pressed {
            editor.pointer(
                x,
                y,
                point.x * pixels_per_point,
                point.y * pixels_per_point,
                2,
                i32::from(card.right_pressed || secondary_released),
                1,
            );
            card.pressed = false;
            card.press_origin = None;
            card.long_press_sent = false;
            card.right_pressed = false;
            interacted = true;
        } else if down && card.pressed {
            let long_press = !card.long_press_sent
                && !card.right_pressed
                && now - card.press_started >= LONG_PRESS_S
                && card
                    .press_origin
                    .is_some_and(|origin| origin.distance(point) <= DOUBLE_TAP_PT);
            if long_press {
                if let Some(origin) = card.press_origin {
                    let ox = (origin.x - image_rect.left()) * card.size.0 as f32
                        / image_rect.width().max(1.0);
                    let oy = (origin.y - image_rect.top()) * card.size.1 as f32
                        / image_rect.height().max(1.0);
                    // A touchscreen long press is the JUCE editor's right-click gesture.
                    editor.pointer(
                        ox, oy, origin.x * pixels_per_point, origin.y * pixels_per_point,
                        2, 0, 1,
                    );
                    editor.pointer(
                        ox, oy, origin.x * pixels_per_point, origin.y * pixels_per_point,
                        1, 1, 1,
                    );
                    card.long_press_sent = true;
                    card.right_pressed = true;
                }
            } else {
                editor.pointer(
                    x, y, point.x * pixels_per_point, point.y * pixels_per_point,
                    3, i32::from(card.right_pressed), 1,
                );
            }
            interacted = true;
        } else if inside {
            editor.pointer(
                x, y, point.x * pixels_per_point, point.y * pixels_per_point,
                0, 0, 1,
            );
        }
        card.last_pointer = Some(point);

        // Send wheel input even when it lands in a JUCE popup outside the image.
        // The native bridge routes it only to the currently active popup/editor.
        if scroll != Vec2::ZERO {
            editor.wheel(
                x, y, point.x * pixels_per_point, point.y * pixels_per_point,
                scroll.x / 120.0, scroll.y / 120.0,
            );
            if inside {
                interacted = true;
            }
        }
    }

    // Repaint at 24 Hz for live meters/graphs without pushing a full-resolution texture every app frame.
    if interacted || now - card.last_painted >= FRAME_INTERVAL || card.texture.is_none() {
        if let Some(rgba) = editor.render() {
            let image = ColorImage::from_rgba_unmultiplied([card.size.0, card.size.1], &rgba);
            match card.texture.as_mut() {
                Some(texture) => texture.set(image, TextureOptions::LINEAR),
                None => {
                    card.texture = Some(ctx.load_texture(
                        format!("radiant-juce-{}", module.instance_id),
                        image,
                        TextureOptions::LINEAR,
                    ));
                }
            }
            card.last_painted = now;
        }
    }
    ctx.request_repaint_after(Duration::from_millis(42));

    if let Some(texture) = card.texture.as_ref() {
        ui.painter().image(
            texture.id(),
            image_rect,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }

    let before = module.params.clone();
    let values = editor.parameters();
    let mut changed = Vec::new();
    for (index, value) in values.into_iter().enumerate() {
        let module_index = index + 1; // parameter zero is Honeydew's Enable switch
        if let Some(parameter) = module.params.get_mut(module_index) {
            if (*parameter - value).abs() > 0.000_001 {
                *parameter = value;
                changed.push(module_index as i32);
            }
        }
    }
    if changed.is_empty() {
        // The editor may have corrected an out-of-range value while initialising.
        let _ = before;
    }
    changed
}
