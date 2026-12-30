//! Tokyo Night inspired palette, egui style and the few custom widgets of the GUI.

use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CornerRadius, FontId, Rect, Sense, Stroke, StrokeKind, Vec2,
};

/// Window chrome (sidebar, mouse stage, footer).
pub const CRUST: Color32 = Color32::from_rgb(0x16, 0x16, 0x1e);
/// Settings area.
pub const BASE: Color32 = Color32::from_rgb(0x1a, 0x1b, 0x26);
pub const CARD: Color32 = Color32::from_rgb(0x24, 0x28, 0x3b);
/// Rows and controls set into a card.
pub const INSET: Color32 = Color32::from_rgb(0x1f, 0x23, 0x35);
pub const HOVER: Color32 = Color32::from_rgb(0x2f, 0x35, 0x4d);
pub const BORDER: Color32 = Color32::from_rgb(0x3b, 0x42, 0x61);
pub const ACCENT: Color32 = Color32::from_rgb(0x7a, 0xa2, 0xf7);
pub const ACCENT_DIM: Color32 = Color32::from_rgb(0x2e, 0x3c, 0x64);
pub const PURPLE: Color32 = Color32::from_rgb(0xbb, 0x9a, 0xf7);
pub const PURPLE_DIM: Color32 = Color32::from_rgb(0x39, 0x30, 0x57);
pub const TEXT: Color32 = Color32::from_rgb(0xc0, 0xca, 0xf5);
pub const MUTED: Color32 = Color32::from_rgb(0x9a, 0xa5, 0xce);
pub const GREEN: Color32 = Color32::from_rgb(0x9e, 0xce, 0x6a);
pub const GREEN_DIM: Color32 = Color32::from_rgb(0x26, 0x33, 0x2b);
pub const RED: Color32 = Color32::from_rgb(0xf7, 0x76, 0x8e);
pub const YELLOW: Color32 = Color32::from_rgb(0xe0, 0xaf, 0x68);
pub const YELLOW_DIM: Color32 = Color32::from_rgb(0x3b, 0x32, 0x2b);

pub const RADIUS: u8 = 8;
pub const CARD_RADIUS: u8 = 10;

pub fn apply(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BASE;
    v.window_fill = CARD;
    v.window_stroke = Stroke::new(1.0_f32, BORDER);
    v.extreme_bg_color = CRUST;
    v.faint_bg_color = INSET;
    v.selection.bg_fill = ACCENT_DIM;
    v.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    v.slider_trailing_fill = true;

    let states = [
        (&mut v.widgets.noninteractive, CARD, BORDER),
        (&mut v.widgets.inactive, HOVER, BORDER),
        (&mut v.widgets.hovered, HOVER, ACCENT),
        (&mut v.widgets.active, ACCENT_DIM, ACCENT),
        (&mut v.widgets.open, HOVER, BORDER),
    ];
    for (w, fill, stroke) in states {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0_f32, stroke);
        w.fg_stroke = Stroke::new(1.0_f32, TEXT);
        w.corner_radius = CornerRadius::same(RADIUS);
    }
    ctx.set_visuals(v);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(10.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.slider_width = 160.0;
    style.spacing.slider_rail_height = 4.0;
    ctx.set_style(style);
}

/// One row of equal segments; returns the index clicked.
pub fn segmented(ui: &mut egui::Ui, options: &[(String, String)], selected: usize) -> Option<usize> {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    ui.painter().rect(
        rect,
        CornerRadius::same(RADIUS + 1),
        INSET,
        Stroke::new(1.0_f32, BORDER),
        StrokeKind::Inside,
    );
    let width = (rect.width() - 6.0) / options.len().max(1) as f32;
    let mut clicked = None;
    for (i, (label, hint)) in options.iter().enumerate() {
        let seg = Rect::from_min_size(
            pos2(rect.left() + 3.0 + width * i as f32, rect.top() + 3.0),
            vec2(width, rect.height() - 6.0),
        );
        let resp = ui
            .interact(seg, ui.id().with(("segment", i)), Sense::click())
            .on_hover_text(hint);
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::RadioButton, ui.is_enabled(), i == selected, label)
        });
        let p = ui.painter();
        if i == selected {
            p.rect_filled(seg, CornerRadius::same(RADIUS - 2), ACCENT_DIM);
        } else if resp.hovered() {
            p.rect_filled(seg, CornerRadius::same(RADIUS - 2), HOVER);
        }
        p.text(
            seg.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(13.0),
            if i == selected { ACCENT } else { TEXT },
        );
        if resp.clicked() && i != selected {
            clicked = Some(i);
        }
    }
    clicked
}

/// On/off switch with its label.
pub fn switch(ui: &mut egui::Ui, on: &mut bool, label: &str) -> egui::Response {
    ui.horizontal(|ui| {
        // Keep the label next to its switch even in rows that space their items widely.
        ui.spacing_mut().item_spacing.x = 6.0;
        let (rect, mut resp) = ui.allocate_exact_size(vec2(34.0, 18.0), Sense::click());
        if resp.clicked() {
            *on = !*on;
            resp.mark_changed();
        }
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *on, label)
        });
        let t = ui.ctx().animate_bool(resp.id, *on);
        let p = ui.painter();
        p.rect(
            rect,
            CornerRadius::same(9),
            if *on { ACCENT } else { INSET },
            Stroke::new(1.0_f32, if *on { ACCENT } else { BORDER }),
            StrokeKind::Inside,
        );
        let x = egui::lerp((rect.left() + 9.0)..=(rect.right() - 9.0), t);
        p.circle_filled(pos2(x, rect.center().y), 6.0, if *on { CRUST } else { MUTED });
        ui.label(egui::RichText::new(label).color(TEXT));
        resp
    })
    .inner
}

/// Battery glyph, level bar and percentage inside `rect`.
pub fn battery(p: &egui::Painter, rect: Rect, percent: u8, charging: bool) {
    let color = match percent {
        _ if charging => GREEN,
        0..=15 => RED,
        16..=35 => YELLOW,
        _ => GREEN,
    };
    let level = f32::from(percent.min(100)) / 100.0;
    let y = rect.center().y;

    let glyph = Rect::from_min_size(pos2(rect.left(), y - 5.5), vec2(18.0, 11.0));
    p.rect_stroke(glyph, CornerRadius::same(2), Stroke::new(1.0_f32, MUTED), StrokeKind::Inside);
    p.rect_filled(
        Rect::from_min_size(pos2(glyph.right(), y - 2.5), vec2(2.0, 5.0)),
        CornerRadius::same(1),
        MUTED,
    );
    let inner = glyph.shrink(2.0);
    p.rect_filled(
        Rect::from_min_size(inner.min, vec2(inner.width() * level, inner.height())),
        CornerRadius::same(1),
        color,
    );

    let label = if charging {
        format!("⚡ {percent}%")
    } else {
        format!("{percent}%")
    };
    let text = p.text(
        pos2(rect.right(), y),
        Align2::RIGHT_CENTER,
        label,
        FontId::proportional(12.0),
        TEXT,
    );
    let bar = Rect::from_min_max(pos2(rect.left() + 28.0, y - 3.0), pos2(text.left() - 8.0, y + 3.0));
    p.rect_filled(bar, CornerRadius::same(3), BORDER);
    p.rect_filled(
        Rect::from_min_size(bar.min, vec2(bar.width() * level, bar.height())),
        CornerRadius::same(3),
        color,
    );
}
