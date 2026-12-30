//! Vector artwork of each supported mouse, drawn with egui's `Painter`.
//!
//! Usage from the GUI (per frame): [`layout`] → hit-test the returned [`Hotspot`]s →
//! [`paint_body`] → [`paint_button`] for every hotspot → optional [`paint_dpi_indicator`].

use super::led_sim::{lerp_color, scale_color, LedFrame, DARK, N};
use crate::ui::theme;
use eframe::egui::{
    epaint::{Mesh, Shadow}, pos2, vec2, Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect,
    Shape, Stroke, StrokeKind,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseModel {
    LogitechG203,
    FantechVx6,
    AttackSharkX11,
}

/// A clickable physical button on the drawing. `idx` is the driver button index (B1 = 0).
#[derive(Debug, Clone, Copy)]
pub struct Hotspot {
    pub idx: usize,
    pub rect: Rect,
    /// Where the callout pill is anchored (canvas corner) and on which side of the mouse.
    pub anchor: Pos2,
    pub left: bool,
}

#[derive(Debug, Clone)]
pub struct ArtLayout {
    pub model: MouseModel,
    pub canvas: Rect,
    pub body: Rect,
    pub hotspots: Vec<Hotspot>,
    pub dpi_button: Rect,
    /// Click targets for the three G203 LED zones (empty for the VX6).
    pub zone_spots: [Pos2; 3],
}

pub const BODY_W: f32 = 176.0;
pub const BODY_H: f32 = 296.0;

fn rim_color() -> Color32 {
    Color32::from_rgb(56, 68, 92)
}

/// Compute all geometry for `model` inside `canvas`.
pub fn layout(model: MouseModel, canvas: Rect) -> ArtLayout {
    let cx = canvas.center().x;
    let cy = canvas.center().y - 4.0;
    let body = Rect::from_center_size(pos2(cx, cy), vec2(BODY_W, BODY_H));
    let top = body.top();
    let l = canvas.left() + 8.0;
    let r = canvas.right() - 8.0;
    let hot = |idx, rect, anchor, left| Hotspot { idx, rect, anchor, left };

    match model {
        MouseModel::LogitechG203 => ArtLayout {
            model,
            canvas,
            body,
            hotspots: vec![
                hot(
                    0,
                    Rect::from_min_max(pos2(cx - 62.0, top + 14.0), pos2(cx - 3.0, top + 112.0)),
                    pos2(l, canvas.top() + 18.0),
                    true,
                ),
                hot(
                    1,
                    Rect::from_min_max(pos2(cx + 3.0, top + 14.0), pos2(cx + 62.0, top + 112.0)),
                    pos2(r, canvas.top() + 18.0),
                    false,
                ),
                hot(
                    2,
                    Rect::from_center_size(pos2(cx, top + 52.0), vec2(20.0, 46.0)),
                    pos2(r, canvas.top() + 72.0),
                    false,
                ),
                hot(
                    3,
                    Rect::from_center_size(pos2(cx - 70.0, top + 176.0), vec2(15.0, 38.0)),
                    pos2(l, canvas.top() + 216.0),
                    true,
                ),
                hot(
                    4,
                    Rect::from_center_size(pos2(cx - 71.0, top + 130.0), vec2(15.0, 38.0)),
                    pos2(l, canvas.top() + 150.0),
                    true,
                ),
                hot(
                    5,
                    Rect::from_center_size(pos2(cx, top + 96.0), vec2(18.0, 22.0)),
                    pos2(r, canvas.top() + 132.0),
                    false,
                ),
            ],
            dpi_button: Rect::from_center_size(pos2(cx, top + 96.0), vec2(18.0, 22.0)),
            zone_spots: [
                pos2(cx - 56.0, body.bottom() - 36.0),
                pos2(cx, body.bottom() - 14.0),
                pos2(cx + 56.0, body.bottom() - 36.0),
            ],
        },
        MouseModel::FantechVx6 => ArtLayout {
            model,
            canvas,
            body,
            hotspots: vec![
                hot(
                    0,
                    Rect::from_min_max(pos2(cx - 62.0, top + 12.0), pos2(cx - 3.0, top + 112.0)),
                    pos2(l, canvas.top() + 18.0),
                    true,
                ),
                hot(
                    1,
                    Rect::from_min_max(pos2(cx + 3.0, top + 12.0), pos2(cx + 62.0, top + 112.0)),
                    pos2(r, canvas.top() + 18.0),
                    false,
                ),
                hot(
                    2,
                    Rect::from_center_size(pos2(cx, top + 46.0), vec2(20.0, 46.0)),
                    pos2(r, canvas.top() + 72.0),
                    false,
                ),
                hot(
                    3,
                    Rect::from_center_size(pos2(cx - 66.0, top + 172.0), vec2(15.0, 38.0)),
                    pos2(l, canvas.top() + 216.0),
                    true,
                ),
                hot(
                    4,
                    Rect::from_center_size(pos2(cx - 67.0, top + 128.0), vec2(15.0, 38.0)),
                    pos2(l, canvas.top() + 150.0),
                    true,
                ),
            ],
            dpi_button: Rect::from_center_size(pos2(cx, top + 92.0), vec2(18.0, 22.0)),
            zone_spots: [Pos2::ZERO; 3],
        },
        MouseModel::AttackSharkX11 => {
            let dpi = Rect::from_center_size(pos2(cx, top + 100.0), vec2(18.0, 22.0));
            let side = |y| Rect::from_center_size(pos2(cx - 64.0, top + y), vec2(14.0, 38.0));
            ArtLayout {
                model,
                canvas,
                body,
                hotspots: vec![
                    hot(
                        0,
                        Rect::from_min_max(pos2(cx - 58.0, top + 16.0), pos2(cx - 3.0, top + 112.0)),
                        pos2(l, canvas.top() + 18.0),
                        true,
                    ),
                    hot(
                        1,
                        Rect::from_min_max(pos2(cx + 3.0, top + 16.0), pos2(cx + 58.0, top + 112.0)),
                        pos2(r, canvas.top() + 18.0),
                        false,
                    ),
                    hot(
                        2,
                        Rect::from_center_size(pos2(cx, top + 52.0), vec2(20.0, 46.0)),
                        pos2(r, canvas.top() + 72.0),
                        false,
                    ),
                    hot(3, side(174.0), pos2(l, canvas.top() + 216.0), true),
                    hot(4, side(130.0), pos2(l, canvas.top() + 150.0), true),
                    hot(5, dpi, pos2(r, canvas.top() + 132.0), false),
                ],
                dpi_button: dpi,
                zone_spots: [Pos2::ZERO; 3],
            }
        }
    }
}

// ---- geometry helpers --------------------------------------------------------------------------

/// Closed Catmull-Rom spline through `pts`, `sub` samples per segment.
fn closed_spline(pts: &[Pos2], sub: usize) -> Vec<Pos2> {
    let n = pts.len();
    let mut out = Vec::with_capacity(n * sub);
    for i in 0..n {
        let p0 = pts[(i + n - 1) % n];
        let p1 = pts[i];
        let p2 = pts[(i + 1) % n];
        let p3 = pts[(i + 2) % n];
        for s in 0..sub {
            let t = s as f32 / sub as f32;
            let (t2, t3) = (t * t, t * t * t);
            let f = |a: f32, b: f32, c: f32, d: f32| {
                0.5 * (2.0 * b + (-a + c) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2 + (-a + 3.0 * b - 3.0 * c + d) * t3)
            };
            out.push(pos2(f(p0.x, p1.x, p2.x, p3.x), f(p0.y, p1.y, p2.y, p3.y)));
        }
    }
    out
}

/// Open Catmull-Rom spline (end points duplicated).
fn open_spline(pts: &[Pos2], sub: usize) -> Vec<Pos2> {
    let n = pts.len();
    let mut out = Vec::new();
    for i in 0..n - 1 {
        let p0 = pts[i.saturating_sub(1)];
        let p1 = pts[i];
        let p2 = pts[i + 1];
        let p3 = pts[(i + 2).min(n - 1)];
        for s in 0..sub {
            let t = s as f32 / sub as f32;
            let (t2, t3) = (t * t, t * t * t);
            let f = |a: f32, b: f32, c: f32, d: f32| {
                0.5 * (2.0 * b + (-a + c) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2 + (-a + 3.0 * b - 3.0 * c + d) * t3)
            };
            out.push(pos2(f(p0.x, p1.x, p2.x, p3.x), f(p0.y, p1.y, p2.y, p3.y)));
        }
    }
    out.push(pts[n - 1]);
    out
}

fn at(origin: Pos2, pts: &[(f32, f32)]) -> Vec<Pos2> {
    pts.iter().map(|&(x, y)| pos2(origin.x + x, origin.y + y)).collect()
}

/// Fill a star-shaped polygon (a mouse silhouette is star-shaped around its centre) with a radial
/// gradient, using a triangle fan so concave side cut-outs render correctly.
fn fill_fan(p: &Painter, centre: Pos2, ring: &[Pos2], inner: Color32, outer: Color32) {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(centre, inner);
    for &v in ring {
        mesh.colored_vertex(v, outer);
    }
    let n = ring.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    p.add(Shape::mesh(mesh));
}

fn outline_g203(body: Rect) -> Vec<Pos2> {
    let o = pos2(body.center().x, body.top());
    let pts = [
        (0.0, 0.0), (38.0, 3.0), (62.0, 16.0), (74.0, 44.0), (80.0, 88.0), (82.0, 140.0),
        (84.0, 192.0), (80.0, 234.0), (64.0, 265.0), (36.0, 285.0), (0.0, 292.0),
        (-36.0, 285.0), (-64.0, 265.0), (-80.0, 234.0), (-84.0, 192.0), (-82.0, 140.0),
        (-80.0, 88.0), (-74.0, 44.0), (-62.0, 16.0), (-38.0, 3.0),
    ];
    closed_spline(&at(o, &pts), 8)
}

fn outline_vx6(body: Rect) -> Vec<Pos2> {
    let o = pos2(body.center().x, body.top());
    // right side: shoulder, aggressive waist cut-out, flared heel; left side: thumb wing.
    let pts = [
        (0.0, 0.0), (36.0, 3.0), (60.0, 15.0), (72.0, 42.0), (70.0, 84.0), (62.0, 116.0),
        (58.0, 146.0), (64.0, 176.0), (80.0, 212.0), (82.0, 244.0), (66.0, 272.0),
        (36.0, 290.0), (0.0, 294.0), (-36.0, 290.0), (-66.0, 272.0), (-86.0, 246.0),
        (-92.0, 214.0), (-80.0, 190.0), (-66.0, 168.0), (-64.0, 134.0), (-70.0, 100.0),
        (-74.0, 66.0), (-70.0, 38.0), (-58.0, 15.0), (-36.0, 3.0),
    ];
    closed_spline(&at(o, &pts), 8)
}

fn outline_x11(body: Rect) -> Vec<Pos2> {
    let (cx, top) = (body.center().x, body.top());
    let half = [
        (0.0, 2.0),
        (46.0, 8.0),
        (66.0, 46.0),
        (62.0, 122.0),
        (60.0, 170.0),
        (72.0, 228.0),
        (58.0, 278.0),
        (0.0, 294.0),
    ];
    let mut pts: Vec<Pos2> = half.iter().map(|&(x, y)| pos2(cx + x, top + y)).collect();
    pts.extend(
        half.iter()
            .rev()
            .filter(|&&(x, _)| x > 0.0)
            .map(|&(x, y)| pos2(cx - x, top + y)),
    );
    closed_spline(&pts, 16)
}

fn paint_x11_details(p: &Painter, lay: &ArtLayout, led: &LedFrame) {
    let (cx, top) = (lay.body.center().x, lay.body.top());
    for idx in 0..2 {
        let ring = x11_plate(lay.body, idx);
        let c = centroid(&ring);
        for (dy, alpha) in [(4.0, 45), (2.0, 80)] {
            let under: Vec<Pos2> = ring.iter().map(|q| *q + vec2(0.0, dy)).collect();
            let black = Color32::from_black_alpha(alpha);
            fill_fan(p, c + vec2(0.0, dy), &under, black, black);
        }
        fill_fan(p, c, &ring, Color32::from_rgb(45, 55, 75), Color32::from_rgb(35, 43, 59));
        p.add(Shape::closed_line(ring, Stroke::new(1.0_f32, Color32::from_rgb(62, 76, 102))));
    }
    drop_shadow(p, Rect::from_center_size(pos2(cx, top + 52.0), vec2(14.0, 42.0)), 6);
    drop_shadow(p, lay.dpi_button, 6);
    for hs in lay.hotspots.iter().filter(|h| h.idx == 3 || h.idx == 4) {
        drop_shadow(p, hs.rect, 6);
    }
    wheel(p, Rect::from_center_size(pos2(cx, top + 52.0), vec2(14.0, 42.0)), led);
    dpi_button(p, lay.dpi_button);
    for hs in lay.hotspots.iter().filter(|h| h.idx == 3 || h.idx == 4) {
        side_button(p, hs.rect);
    }
    // Never darker than an unlit logo, so it stays readable at the bottom of a breath.
    let lit = led.zones()[1];
    let color = if led.on {
        Color32::from_rgb(
            lit.r().max(DARK.r() * 2),
            lit.g().max(DARK.g() * 2),
            lit.b().max(DARK.b() * 2),
        )
    } else {
        DARK
    };
    p.text(
        pos2(cx, top + 222.0),
        Align2::CENTER_CENTER,
        "X11",
        FontId::proportional(26.0),
        color,
    );
}

/// Soft light under the X11. It swells with the colour's intensity (breathing) and sways a
/// little (neon); additive, so a dim colour fades out instead of darkening the stage.
fn x11_aura(p: &Painter, lay: &ArtLayout, color: Color32, t: f32) {
    const RINGS: u32 = 10;
    const SIDES: u32 = 40;
    let strength = f32::from(color.r().max(color.g()).max(color.b())) / 255.0;
    let centre = pos2(
        lay.body.center().x + (t * 0.7).sin() * 10.0,
        lay.body.top() + 205.0 + (t * 0.5).cos() * 6.0,
    );
    let radius = vec2(132.0, 156.0) * (0.82 + 0.18 * strength);
    let mut mesh = Mesh::default();
    for ring in 0..=RINGS {
        let d = ring as f32 / RINGS as f32;
        let a = (1.0 - d) * (1.0 - d) * 0.42;
        let c = Color32::from_rgb_additive(
            (f32::from(color.r()) * a) as u8,
            (f32::from(color.g()) * a) as u8,
            (f32::from(color.b()) * a) as u8,
        );
        for side in 0..SIDES {
            let angle = side as f32 / SIDES as f32 * std::f32::consts::TAU;
            mesh.colored_vertex(centre + vec2(angle.cos(), angle.sin()) * radius * d, c);
        }
    }
    for ring in 0..RINGS {
        for side in 0..SIDES {
            let (a, b) = (ring * SIDES + side, ring * SIDES + (side + 1) % SIDES);
            mesh.add_triangle(a, a + SIDES, b + SIDES);
            mesh.add_triangle(a, b + SIDES, b);
        }
    }
    p.with_clip_rect(lay.canvas.shrink(1.0)).add(Shape::mesh(mesh));
}

/// The shaped left (`idx` 0) or right main button of the X11.
fn x11_plate(body: Rect, idx: usize) -> Vec<Pos2> {
    let side = if idx == 0 { -1.0 } else { 1.0 };
    let o = pos2(body.center().x, body.top());
    let mirror = |pts: &[(f32, f32)]| {
        at(o, &pts.iter().map(|&(x, y)| (x * side, y)).collect::<Vec<_>>())
    };
    let mut ring = open_spline(
        &mirror(&[(3.0, 10.0), (41.0, 15.0), (59.0, 45.0), (57.5, 80.0), (55.5, 111.0)]),
        8,
    );
    ring.extend(mirror(&[(3.0, 121.0)]));
    ring
}

fn centroid(ring: &[Pos2]) -> Pos2 {
    let sum = ring.iter().fold(vec2(0.0, 0.0), |acc, q| acc + q.to_vec2());
    (sum / ring.len() as f32).to_pos2()
}

fn drop_shadow(p: &Painter, rect: Rect, radius: u8) {
    let shadow = Shadow {
        offset: [0, 3],
        blur: 7,
        spread: 1,
        color: Color32::from_black_alpha(110),
    };
    p.add(shadow.as_shape(rect, CornerRadius::same(radius)));
}

fn led_polyline(p: &Painter, pts: &[Pos2], width: f32, frame: &LedFrame, glow: bool) {
    let n = pts.len();
    for i in 0..n - 1 {
        let u = (i as f32 + 0.5) / (n - 1) as f32;
        let c = frame.sample(u);
        if glow && frame.on {
            p.line_segment([pts[i], pts[i + 1]], Stroke::new(width + 9.0, c.gamma_multiply(0.10)));
        }
        p.line_segment([pts[i], pts[i + 1]], Stroke::new(width, c));
        // round joints: without them dense spline segments show as dashes
        p.circle_filled(pts[i + 1], width * 0.5, c);
    }
}

// ---- body -------------------------------------------------------------------------------------

/// Paint cable, silhouette, plates, LEDs and logo. `t` only drives the drift of the X11 aura.
pub fn paint_body(p: &Painter, lay: &ArtLayout, led: &LedFrame, t: f32) {
    let body = lay.body;
    let cx = body.center().x;
    let top = body.top();
    let canvas = lay.canvas;

    // backdrop
    p.rect(
        canvas,
        CornerRadius::same(14),
        theme::CRUST,
        Stroke::new(1.0_f32, theme::BORDER),
        StrokeKind::Inside,
    );
    let [z0, z1, z2] = led.zones();
    if led.on {
        match lay.model {
            MouseModel::LogitechG203 => {
                let gy = body.bottom() - 46.0;
                for (dx, c, big) in [(-50.0, z0, 76.0), (0.0, z1, 86.0), (50.0, z2, 76.0)] {
                    p.circle_filled(pos2(cx + dx, gy), big, c.gamma_multiply(0.08));
                    p.circle_filled(pos2(cx + dx * 0.85, gy), big * 0.58, c.gamma_multiply(0.13));
                }
            }
            MouseModel::FantechVx6 => {
                let gy = top + 190.0;
                p.circle_filled(pos2(cx - 84.0, gy), 84.0, z0.gamma_multiply(0.09));
                p.circle_filled(pos2(cx + 84.0, gy), 84.0, z2.gamma_multiply(0.09));
                p.circle_filled(pos2(cx, top + 214.0), 70.0, z1.gamma_multiply(0.10));
            }
            MouseModel::AttackSharkX11 => x11_aura(p, lay, z1, t),
        }
    }

    // cable
    p.line_segment(
        [pos2(cx, canvas.top() + 8.0), pos2(cx, top + 2.0)],
        Stroke::new(4.0_f32, Color32::from_rgb(30, 36, 48)),
    );

    let ring = match lay.model {
        MouseModel::LogitechG203 => outline_g203(body),
        MouseModel::FantechVx6 => outline_vx6(body),
        MouseModel::AttackSharkX11 => outline_x11(body),
    };
    let centre = pos2(cx, top + 150.0);
    // shadow + rim + gradient body
    let shadow: Vec<Pos2> = ring.iter().map(|q| centre + (*q - centre) * 1.035).collect();
    fill_fan(p, centre, &shadow, Color32::from_rgb(20, 26, 38), Color32::from_rgb(20, 26, 38));
    fill_fan(p, centre, &ring, Color32::from_rgb(40, 49, 68), Color32::from_rgb(25, 31, 44));
    let rim = if led.on { lerp_color(rim_color(), z1, 0.30) } else { rim_color() };
    p.add(Shape::closed_line(ring.clone(), Stroke::new(1.8_f32, rim)));

    match lay.model {
        MouseModel::LogitechG203 => paint_g203_details(p, lay, led),
        MouseModel::FantechVx6 => paint_vx6_details(p, lay, led),
        MouseModel::AttackSharkX11 => paint_x11_details(p, lay, led),
    }
}

fn plate(p: &Painter, rect: Rect, radius: CornerRadius, active: bool, tint: Color32) {
    p.rect(
        rect,
        radius,
        Color32::from_rgb(36, 44, 60),
        Stroke::new(1.0_f32, if active { tint } else { Color32::from_rgb(62, 76, 102) }),
        StrokeKind::Inside,
    );
    // soft top highlight
    let hl = Rect::from_min_max(rect.min + vec2(3.0, 2.0), pos2(rect.max.x - 3.0, rect.min.y + rect.height() * 0.28));
    p.rect_filled(hl, CornerRadius::same(6), Color32::from_white_alpha(8));
}

fn wheel(p: &Painter, rect: Rect, led: &LedFrame) {
    let lit = led.on;
    p.rect(
        rect.expand(2.5),
        CornerRadius::same(8),
        if lit { led.wheel.gamma_multiply(0.22) } else { Color32::TRANSPARENT },
        Stroke::NONE,
        StrokeKind::Inside,
    );
    p.rect(
        rect,
        CornerRadius::same(6),
        Color32::from_rgb(18, 22, 31),
        Stroke::new(1.4_f32, if lit { led.wheel } else { Color32::from_rgb(60, 74, 98) }),
        StrokeKind::Inside,
    );
    for k in -2..=2 {
        let y = rect.center().y + k as f32 * 6.0;
        p.line_segment(
            [pos2(rect.left() + 4.0, y), pos2(rect.right() - 4.0, y)],
            Stroke::new(1.0_f32, if lit { scale_color(led.wheel, 0.7) } else { Color32::from_rgb(56, 68, 90) }),
        );
    }
}

fn dpi_button(p: &Painter, rect: Rect) {
    p.rect(
        rect,
        CornerRadius::same(6),
        Color32::from_rgb(42, 52, 70),
        Stroke::new(1.0_f32, Color32::from_rgb(76, 92, 118)),
        StrokeKind::Inside,
    );
    // two tiny chevrons ("DPI cycling")
    let c = rect.center();
    for dy in [-4.0_f32, 4.0] {
        p.line_segment([pos2(c.x - 3.5, c.y + dy + 1.5), pos2(c.x, c.y + dy - 1.5)], Stroke::new(1.2_f32, Color32::from_rgb(150, 166, 190)));
        p.line_segment([pos2(c.x, c.y + dy - 1.5), pos2(c.x + 3.5, c.y + dy + 1.5)], Stroke::new(1.2_f32, Color32::from_rgb(150, 166, 190)));
    }
}

fn side_button(p: &Painter, rect: Rect) {
    p.rect(
        rect,
        CornerRadius { nw: 8, sw: 8, ne: 3, se: 3 },
        Color32::from_rgb(36, 44, 60),
        Stroke::new(1.0_f32, Color32::from_rgb(62, 76, 102)),
        StrokeKind::Inside,
    );
}

fn paint_g203_details(p: &Painter, lay: &ArtLayout, led: &LedFrame) {
    let body = lay.body;
    let cx = body.center().x;
    let top = body.top();
    let h = &lay.hotspots;

    // palm sculpt highlight
    p.rect_filled(
        Rect::from_center_size(pos2(cx, top + 196.0), vec2(124.0, 140.0)),
        CornerRadius::same(56),
        Color32::from_white_alpha(6),
    );

    // left / right main buttons with separate plates
    plate(p, h[0].rect, CornerRadius { nw: 44, ne: 4, sw: 10, se: 4 }, false, Color32::WHITE);
    plate(p, h[1].rect, CornerRadius { nw: 4, ne: 44, sw: 4, se: 10 }, false, Color32::WHITE);
    p.line_segment(
        [pos2(cx - 62.0, top + 118.0), pos2(cx + 62.0, top + 118.0)],
        Stroke::new(1.5_f32, Color32::from_rgb(44, 54, 74)),
    );
    wheel(p, h[2].rect, led);
    dpi_button(p, h[5].rect);
    side_button(p, h[3].rect);
    side_button(p, h[4].rect);

    // G logo (zone 2)
    let logo = pos2(cx, body.bottom() - 98.0);
    if led.on {
        p.circle_filled(logo, 26.0, led.logo.gamma_multiply(0.18));
    }
    p.text(logo, Align2::CENTER_CENTER, "G", FontId::proportional(30.0), if led.on { led.logo } else { DARK });

    // LIGHTSYNC "U" strip, split into three zones by thin separators
    let centre = pos2(cx, body.bottom() - 76.0);
    let radius = 66.0;
    let (start, end) = (14.0_f32, 166.0_f32);
    let seg = 36usize;
    let at_deg = |d: f32, r: f32| {
        let a = d.to_radians();
        pos2(centre.x - a.cos() * r, centre.y + a.sin() * r)
    };
    let mut pts = Vec::with_capacity(seg + 1);
    for s in 0..=seg {
        pts.push(at_deg(start + (end - start) * s as f32 / seg as f32, radius));
    }
    led_polyline(p, &pts, 7.0, led, true);
    if !led.on {
        p.add(Shape::line(pts.clone(), Stroke::new(7.0_f32, Color32::from_rgb(22, 28, 40))));
    }
    for k in [1.0_f32 / 3.0, 2.0 / 3.0] {
        let d = start + (end - start) * k;
        p.line_segment([at_deg(d, radius - 6.0), at_deg(d, radius + 6.0)], Stroke::new(2.2_f32, Color32::from_rgb(20, 26, 38)));
    }
}

fn paint_vx6_details(p: &Painter, lay: &ArtLayout, led: &LedFrame) {
    let body = lay.body;
    let cx = body.center().x;
    let top = body.top();
    let h = &lay.hotspots;

    // palm sculpt + aggressive facet lines
    p.rect_filled(
        Rect::from_center_size(pos2(cx + 4.0, top + 200.0), vec2(112.0, 132.0)),
        CornerRadius::same(50),
        Color32::from_white_alpha(6),
    );
    let facet = Stroke::new(1.2_f32, Color32::from_rgb(46, 57, 79));
    p.line_segment([pos2(cx - 60.0, top + 124.0), pos2(cx - 40.0, top + 150.0)], facet);
    p.line_segment([pos2(cx + 58.0, top + 124.0), pos2(cx + 40.0, top + 150.0)], facet);

    plate(p, h[0].rect, CornerRadius { nw: 40, ne: 4, sw: 12, se: 4 }, false, Color32::WHITE);
    plate(p, h[1].rect, CornerRadius { nw: 4, ne: 40, sw: 4, se: 12 }, false, Color32::WHITE);
    p.line_segment(
        [pos2(cx - 62.0, top + 118.0), pos2(cx + 62.0, top + 118.0)],
        Stroke::new(1.5_f32, Color32::from_rgb(44, 54, 74)),
    );
    wheel(p, h[2].rect, led);
    dpi_button(p, lay.dpi_button);
    side_button(p, h[3].rect);
    side_button(p, h[4].rect);

    // RGB side strips (front -> back), following the cut-outs
    let right = open_spline(
        &at(pos2(cx, top), &[(55.0, 126.0), (52.0, 148.0), (57.0, 174.0), (68.0, 204.0), (69.0, 234.0)]),
        6,
    );
    let left = open_spline(
        &at(pos2(cx, top), &[(-58.0, 134.0), (-56.0, 160.0), (-64.0, 184.0), (-76.0, 208.0), (-76.0, 236.0)]),
        6,
    );
    for strip in [&left, &right] {
        p.add(Shape::line(strip.clone(), Stroke::new(6.0_f32, Color32::from_rgb(22, 28, 40))));
        led_polyline(p, strip, 4.5, led, true);
    }

    // Fantech emblem: hexagon + stylised "F"
    let c = pos2(cx, top + 216.0);
    let col = if led.on { led.logo } else { Color32::from_rgb(52, 64, 88) };
    if led.on {
        p.circle_filled(c, 28.0, led.logo.gamma_multiply(0.16));
    }
    let hex: Vec<Pos2> = (0..6)
        .map(|i| {
            let a = (60.0 * i as f32 - 90.0).to_radians();
            pos2(c.x + a.cos() * 22.0, c.y + a.sin() * 22.0)
        })
        .collect();
    p.add(Shape::closed_line(hex, Stroke::new(1.8_f32, col)));
    let s = Stroke::new(3.0_f32, col);
    p.line_segment([pos2(c.x - 7.0, c.y + 11.0), pos2(c.x - 7.0, c.y - 11.0)], s);
    p.line_segment([pos2(c.x - 7.0, c.y - 11.0), pos2(c.x + 10.0, c.y - 11.0)], s);
    p.line_segment([pos2(c.x - 7.0, c.y - 1.0), pos2(c.x + 6.0, c.y - 1.0)], s);
    p.line_segment([pos2(c.x + 2.0, c.y + 11.0), pos2(c.x + 10.0, c.y + 3.0)], Stroke::new(2.2_f32, col));
}

// ---- interaction overlays ---------------------------------------------------------------------

pub struct ButtonPaint<'a> {
    pub selected: bool,
    pub hovered: bool,
    /// Strength of the hover highlight, 0..=1.
    pub hover: f32,
    pub show_callout: bool,
    pub accent: Color32,
    pub accent_dim: Color32,
    pub label: &'a str,
    pub action: &'a str,
    pub time: f32,
}

/// Callout pill rectangle of a button (used both for painting and hit-testing).
pub fn pill_rect(lay: &ArtLayout, hs: &Hotspot) -> Rect {
    let pill_w = ((lay.canvas.width() - BODY_W) * 0.5 - 6.0).clamp(72.0, 104.0);
    if hs.left {
        Rect::from_min_size(hs.anchor, vec2(pill_w, 38.0))
    } else {
        Rect::from_min_size(pos2(hs.anchor.x - pill_w, hs.anchor.y), vec2(pill_w, 38.0))
    }
}

/// Highlight a button on the drawing and (optionally) draw its callout pill with the action.
pub fn paint_button(p: &Painter, lay: &ArtLayout, hs: &Hotspot, bp: &ButtonPaint) {
    let rect = hs.rect;
    let radius = if hs.idx == 2 { 6 } else if hs.rect.width() > 30.0 { 14 } else { 8 };
    let glow = if bp.selected { 1.0 } else { bp.hover };
    if glow > 0.0 && lay.model == MouseModel::AttackSharkX11 && hs.idx < 2 {
        // Follow the shape of the button instead of its click rectangle.
        let ring = x11_plate(lay.body, hs.idx);
        let fill = bp.accent.gamma_multiply(if bp.selected { 0.34 } else { 0.22 * glow });
        fill_fan(p, centroid(&ring), &ring, fill, fill);
        let width = if bp.selected { 2.0_f32 } else { 1.5_f32 };
        p.add(Shape::closed_line(ring, Stroke::new(width, bp.accent.gamma_multiply(glow))));
    } else if glow > 0.0 {
        let pulse = if bp.selected { 0.5 + 0.5 * (bp.time * 4.0).sin() } else { 0.5 };
        p.rect(
            rect.expand(3.0 + pulse * 1.5),
            CornerRadius::same(radius + 3),
            bp.accent.gamma_multiply((0.10 + 0.08 * pulse) * glow),
            Stroke::new(1.0_f32, bp.accent.gamma_multiply(0.45 * glow)),
            StrokeKind::Outside,
        );
        p.rect(
            rect,
            CornerRadius::same(radius),
            bp.accent.gamma_multiply(if bp.selected { 0.34 } else { 0.18 * glow }),
            Stroke::new(if bp.selected { 2.0_f32 } else { 1.4_f32 }, bp.accent.gamma_multiply(glow)),
            StrokeKind::Inside,
        );
    }
    if bp.show_callout || bp.hovered {
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            format!("{}", hs.idx + 1),
            FontId::proportional(11.0),
            if bp.selected { Color32::WHITE } else { Color32::from_rgb(226, 232, 240) },
        );
    }
    if !bp.show_callout {
        return;
    }

    let pill = pill_rect(lay, hs);
    let start = if hs.left { pos2(rect.left(), rect.center().y) } else { pos2(rect.right(), rect.center().y) };
    let end = if hs.left { pos2(pill.right(), pill.center().y) } else { pos2(pill.left(), pill.center().y) };
    let active = bp.selected || bp.hovered;
    let border = theme::BORDER;
    p.line_segment([start, end], Stroke::new(if active { 1.6_f32 } else { 1.0_f32 }, if active { bp.accent } else { border }));
    p.rect(
        pill,
        CornerRadius::same(7),
        if bp.selected { bp.accent_dim } else { theme::CARD },
        Stroke::new(if active { 1.5_f32 } else { 1.0_f32 }, if active { bp.accent } else { border }),
        StrokeKind::Inside,
    );
    let clip = p.with_clip_rect(pill.shrink(2.0));
    clip.text(
        pill.left_top() + vec2(6.0, 4.0),
        Align2::LEFT_TOP,
        bp.label,
        FontId::proportional(9.5),
        if active { bp.accent } else { theme::MUTED },
    );
    clip.text(
        pill.left_top() + vec2(6.0, 18.0),
        Align2::LEFT_TOP,
        bp.action,
        FontId::proportional(10.0),
        theme::TEXT,
    );
}

/// Ring around the DPI button plus a badge with the stage and its DPI under the mouse.
pub fn paint_dpi_indicator(p: &Painter, lay: &ArtLayout, text: &str, color: Color32, time: f32) {
    let r = lay.dpi_button;
    let pulse = 0.5 + 0.5 * (time * 3.0).sin();
    p.rect(
        r.expand(4.0 + pulse * 2.0),
        CornerRadius::same(10),
        color.gamma_multiply(0.10),
        Stroke::new(1.6_f32, color.gamma_multiply(0.65 + 0.35 * pulse)),
        StrokeKind::Outside,
    );
    p.line_segment(
        [pos2(r.center().x, r.bottom() + 8.0), pos2(r.center().x, r.bottom() + 12.0)],
        Stroke::new(1.0_f32, color),
    );
    let galley = p.layout_no_wrap(text.to_string(), FontId::proportional(12.0), Color32::WHITE);
    let size = galley.size() + vec2(20.0, 8.0);
    let badge = Rect::from_center_size(pos2(lay.canvas.center().x, lay.canvas.bottom() - 18.0), size);
    p.rect(
        badge,
        CornerRadius::same(9),
        theme::CARD,
        Stroke::new(1.5_f32, color),
        StrokeKind::Inside,
    );
    p.galley(badge.center() - galley.size() * 0.5, galley, Color32::WHITE);
}

/// Z1/Z2/Z3 chips under the G203 strip (clickable from the GUI).
pub fn zone_chip(p: &Painter, center: Pos2, label: &str, color: Color32, selected: bool) -> Rect {
    let rect = Rect::from_center_size(center, vec2(28.0, 22.0));
    p.rect(
        rect,
        CornerRadius::same(6),
        Color32::from_black_alpha(if selected { 210 } else { 150 }),
        Stroke::new(if selected { 2.0_f32 } else { 1.0_f32 }, color),
        StrokeKind::Inside,
    );
    p.text(rect.center(), Align2::CENTER_CENTER, label, FontId::proportional(10.5), Color32::WHITE);
    rect
}

#[allow(dead_code)]
pub const STRIP_SAMPLES: usize = N;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_have_the_right_buttons_inside_canvas() {
        let canvas = Rect::from_min_size(pos2(0.0, 0.0), vec2(330.0, 420.0));
        let g = layout(MouseModel::LogitechG203, canvas);
        let v = layout(MouseModel::FantechVx6, canvas);
        assert_eq!(g.hotspots.len(), 6);
        assert_eq!(v.hotspots.len(), 5);
        let x = layout(MouseModel::AttackSharkX11, canvas);
        assert_eq!(x.hotspots.len(), 6);
        for l in [&g, &v, &x] {
            for h in &l.hotspots {
                assert!(canvas.contains_rect(h.rect), "button {} outside canvas", h.idx);
            }
            assert!(canvas.contains_rect(l.body));
        }
    }

    #[test]
    fn splines_are_closed_smooth_loops() {
        let body = Rect::from_center_size(pos2(100.0, 150.0), vec2(BODY_W, BODY_H));
        for ring in [outline_g203(body), outline_vx6(body)] {
            assert!(ring.len() > 100);
            assert!(ring.iter().all(|p| body.expand(14.0).contains(*p)));
        }
    }
}
