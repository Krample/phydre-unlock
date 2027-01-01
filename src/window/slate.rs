//! Slate presentation. The worker and the page decide what is happening.
use super::*;
use egui::{Color32, CornerRadius, FontFamily, FontId, Pos2, Rect, Sense, Shape, Stroke, TextureHandle};

pub(super) const TITLE: &str = "Phydre Unlock";
pub(super) const ACCENT: Color32 = Color32::from_rgb(191, 214, 255);
pub(super) const GOOD: Color32 = Color32::from_rgb(146, 222, 186);
pub(super) const BAD: Color32 = Color32::from_rgb(242, 109, 109);
pub(super) const BAD_TEXT: Color32 = Color32::from_rgb(255, 160, 152);
pub(super) const BAD_BG: Color32 = Color32::from_rgb(48, 30, 32);
pub(super) const WAIT: Color32 = Color32::from_rgb(245, 184, 65);
pub(super) const WAIT_TEXT: Color32 = Color32::from_rgb(255, 211, 122);
pub(super) const WAIT_BG: Color32 = Color32::from_rgb(47, 39, 28);
pub(super) const ALERT: Color32 = Color32::from_rgb(255, 179, 64);
pub(super) const LINE: Color32 = Color32::from_rgb(55, 57, 60);
const BAR: Color32 = Color32::from_rgb(25, 26, 27);
const PAPER: Color32 = Color32::from_rgb(29, 30, 32);
const CARD: Color32 = Color32::from_rgb(34, 35, 38);
const ACTIVE: Color32 = Color32::from_rgb(47, 50, 54);
const TEXT: Color32 = Color32::from_rgb(241, 241, 242);
const MUTED: Color32 = Color32::from_rgb(182, 185, 191);
const OUTLINE: Color32 = Color32::from_rgb(88, 91, 96);
const DISABLED_BG: Color32 = Color32::from_rgb(56, 58, 62);
const DISABLED_TEXT: Color32 = Color32::from_rgb(142, 145, 152);
const DANGER_FILL: Color32 = Color32::from_rgb(196, 52, 52);
const CAUTION_FILL: Color32 = Color32::from_rgb(235, 168, 56);
const STEPS: [&str; 6] = ["Preparation", "Connection", "Recovery check", "Review", "Setup", "Backup"];

pub(super) fn install(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(egui::SystemTheme::Dark));
    let mut fonts = egui::FontDefinitions::default();
    for (name, data, family) in [
        ("Open Sans", &include_bytes!("../../data/slate/OpenSans-Regular.ttf")[..], FontFamily::Proportional),
        ("Semibold", &include_bytes!("../../data/slate/OpenSans-SemiBold.ttf")[..], FontFamily::Name("Semibold".into())),
    ] {
        fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_static(data)));
        let mut fallbacks = fonts.families[&FontFamily::Proportional].clone();
        fallbacks.insert(0, name.into());
        fonts.families.insert(family, fallbacks);
    }
    ctx.set_fonts(fonts);
    ctx.all_styles_mut(look);
}

fn look(s: &mut egui::Style) {
    s.spacing.item_spacing = vec2(10.0, 10.0);
    s.spacing.button_padding = vec2(12.0, 6.0);
    s.spacing.scroll = egui::style::ScrollStyle::solid();
    s.spacing.scroll.bar_width = 10.0;
    s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(15.0));
    s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(15.0));
    let mut v = egui::Visuals::dark();
    v.panel_fill = PAPER;
    v.window_fill = BAR;
    v.faint_bg_color = CARD;
    v.extreme_bg_color = BAR;
    v.weak_text_color = Some(MUTED);
    v.hyperlink_color = ACCENT;
    v.selection.bg_fill = Color32::from_rgb(54, 83, 124);
    v.selection.stroke = Stroke::new(1.5, ACCENT);
    let w = &mut v.widgets;
    for (widget, fill, edge) in [
        (&mut w.noninteractive, PAPER, LINE),
        (&mut w.inactive, CARD, OUTLINE),
        (&mut w.hovered, ACTIVE, ACCENT),
        (&mut w.active, LINE, ACCENT),
        (&mut w.open, ACTIVE, OUTLINE),
    ] {
        widget.fg_stroke.color = TEXT;
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.bg_stroke = Stroke::new(1.0, edge);
        widget.corner_radius = CornerRadius::same(6);
        widget.expansion = 0.0;
    }
    s.visuals = v;
}

pub(super) fn bold(text: &str, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(size, FontFamily::Name("Semibold".into())))
}

fn action_button(ui: &mut Ui, text: &str, enabled: bool, fill: Color32, fg: Color32, min_w: f32, height: f32) -> bool {
    let add = |ui: &mut Ui| {
        ui.spacing_mut().button_padding.x = 16.0;
        let (bg, color, stroke) = if enabled {
            (fill, fg, Stroke::NONE)
        } else {
            (DISABLED_BG, DISABLED_TEXT, Stroke::new(1.0, LINE))
        };
        let b = egui::Button::new(bold(text, 15.0).color(color))
            .fill(bg)
            .stroke(stroke)
            .min_size(vec2(min_w, height))
            .corner_radius(7);
        ui.add_enabled(enabled, b).clicked()
    };
    if ui.layout().is_horizontal() {
        ui.scope(add).inner
    } else {
        ui.horizontal(add).inner
    }
}

pub(super) fn main_button(ui: &mut Ui, text: &str, enabled: bool) -> bool {
    action_button(ui, text, enabled, TEXT, BAR, 125.0, 40.0)
}

/// Amber primary action button for high-impact hardware writes (e.g. applying system changes).
pub(super) fn caution_button(ui: &mut Ui, text: &str, enabled: bool) -> bool {
    action_button(ui, text, enabled, CAUTION_FILL, BAR, 140.0, 40.0)
}

/// Crimson button for irreversible destructive actions (e.g. permanently deleting a backup).
pub(super) fn danger_button(ui: &mut Ui, text: &str, enabled: bool) -> bool {
    action_button(ui, text, enabled, DANGER_FILL, Color32::WHITE, 125.0, 34.0)
}

pub(super) fn card<R>(ui: &mut Ui, edge: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let (fill, line) = match edge {
        BAD => (BAD_BG, BAD.gamma_multiply(0.55)),
        WAIT => (WAIT_BG, WAIT.gamma_multiply(0.5)),
        GOOD => (CARD, GOOD.gamma_multiply(0.55)),
        _ => (CARD, LINE),
    };
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, line))
        .corner_radius(9)
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Badge {
    /// Filled red octagon with `!`: critical stop / incomplete write hazard.
    Stop,
    /// Filled red triangle with `!`: severe permanent risk or destructive confirmation.
    Risk,
    /// Filled yellow/amber triangle with `!`: caution, permission, or side effect.
    Warning,
    /// Filled red circle with `×`: failed operation.
    Error,
}

impl Badge {
    fn palette(self) -> (Color32, Color32, Color32) {
        match self {
            Badge::Stop | Badge::Risk | Badge::Error => (BAD_BG, BAD, BAD_TEXT),
            Badge::Warning => (WAIT_BG, WAIT, WAIT_TEXT),
        }
    }
}

fn paint_badge(ui: &Ui, rect: Rect, badge: Badge) {
    let p = ui.painter();
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.5;
    let (_, accent, _) = badge.palette();
    match badge {
        Badge::Stop => {
            let k = r * 0.4142;
            let pts = vec![
                c + vec2(-k, -r), c + vec2(k, -r), c + vec2(r, -k), c + vec2(r, k),
                c + vec2(k, r), c + vec2(-k, r), c + vec2(-r, k), c + vec2(-r, -k),
            ];
            p.add(Shape::convex_polygon(pts, accent, Stroke::NONE));
            paint_bang(p, c, r, BAR);
        }
        Badge::Risk | Badge::Warning => {
            let top = c + vec2(0.0, -r * 0.92);
            let br = c + vec2(r * 0.98, r * 0.82);
            let bl = c + vec2(-r * 0.98, r * 0.82);
            p.add(Shape::convex_polygon(vec![top, br, bl], accent, Stroke::new(1.5, accent)));
            paint_bang(p, c + vec2(0.0, r * 0.14), r * 0.85, BAR);
        }
        Badge::Error => {
            p.circle_filled(c, r, accent);
            let d = r * 0.42;
            let s = Stroke::new((r * 0.22).max(1.8), BAR);
            p.line_segment([c + vec2(-d, -d), c + vec2(d, d)], s);
            p.line_segment([c + vec2(d, -d), c + vec2(-d, d)], s);
        }
    }
}

fn paint_bang(p: &egui::Painter, c: Pos2, r: f32, color: Color32) {
    let w = (r * 0.22).max(1.8);
    p.line_segment([c + vec2(0.0, -r * 0.46), c + vec2(0.0, r * 0.14)], Stroke::new(w, color));
    p.circle_filled(c + vec2(0.0, r * 0.46), (w * 0.58).max(1.2), color);
}

/// Structured danger / warning / error card: tinted dark surface, 4px left accent strip,
/// semantic shape icon, colored Semibold title, and crisp light body text.
pub(super) fn callout<R>(ui: &mut Ui, badge: Badge, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let (bg, accent, title_color) = badge.palette();
    let res = Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0, accent.gamma_multiply(0.38)))
        .corner_radius(9)
        .inner_margin(Margin { left: 18, right: 14, top: 13, bottom: 13 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                let (icon_rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
                paint_badge(ui, icon_rect.translate(vec2(0.0, 2.0)), badge);
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    ui.label(bold(title, 17.0).color(title_color));
                    add(ui)
                })
                .inner
            })
            .inner
        });
    let r = res.response.rect;
    let strip = Rect::from_min_max(r.left_top() + vec2(1.0, 1.0), Pos2::new(r.left() + 5.0, r.bottom() - 1.0));
    ui.painter().rect_filled(strip, CornerRadius { nw: 8, sw: 8, ne: 0, se: 0 }, accent);
    res.inner
}

/// Compact inline caution or danger strip inside another card (replaces floating colored text).
pub(super) fn inline_note(ui: &mut Ui, badge: Badge, lead: &str, text: &str) {
    let (bg, accent, title_color) = badge.palette();
    let res = Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0, accent.gamma_multiply(0.3)))
        .corner_radius(6)
        .inner_margin(Margin { left: 13, right: 11, top: 9, bottom: 9 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                let (icon_rect, _) = ui.allocate_exact_size(vec2(17.0, 17.0), Sense::hover());
                paint_badge(ui, icon_rect.translate(vec2(0.0, 2.0)), badge);
                let mut job = egui::text::LayoutJob::default();
                if !lead.is_empty() {
                    job.append(lead, 0.0, egui::TextFormat {
                        font_id: FontId::new(14.0, FontFamily::Name("Semibold".into())),
                        color: title_color,
                        ..Default::default()
                    });
                    job.append(" ", 0.0, egui::TextFormat {
                        font_id: FontId::proportional(14.0),
                        color: TEXT,
                        ..Default::default()
                    });
                }
                job.append(text, 0.0, egui::TextFormat {
                    font_id: FontId::proportional(14.0),
                    color: TEXT,
                    ..Default::default()
                });
                ui.add(egui::Label::new(job).wrap());
            });
        });
    let r = res.response.rect;
    let strip = Rect::from_min_max(r.left_top() + vec2(1.0, 1.0), Pos2::new(r.left() + 4.0, r.bottom() - 1.0));
    ui.painter().rect_filled(strip, CornerRadius { nw: 5, sw: 5, ne: 0, se: 0 }, accent);
}

/// Scannable pre-flight requirement pill (e.g. battery, USB-C data cable, keep offline).
pub(super) fn chip(ui: &mut Ui, icon: Glyph, text: &str) {
    Frame::new()
        .fill(Color32::from_rgb(39, 41, 45))
        .stroke(Stroke::new(1.0, Color32::from_rgb(60, 62, 68)))
        .corner_radius(6)
        .inner_margin(Margin::symmetric(9, 5))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                glyph(ui, r.center(), icon);
                ui.label(RichText::new(text).size(13.5).color(TEXT));
            });
        });
}

/// Compact segmented tab bar, meant to sit pinned above a ScrollArea.
pub(super) fn tabs<T: Copy + PartialEq>(ui: &mut Ui, current: &mut T, items: &[(T, &str)]) -> bool {
    let mut changed = false;
    Frame::new()
        .fill(BAR)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(8)
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for &(value, label) in items {
                    let active = *current == value;
                    let fill = if active { ACTIVE } else { Color32::TRANSPARENT };
                    let stroke = if active { Stroke::new(1.0, ACCENT.gamma_multiply(0.55)) } else { Stroke::NONE };
                    let text = if active { bold(label, 14.5).color(TEXT) } else { RichText::new(label).size(14.5).color(MUTED) };
                    let b = egui::Button::new(text).fill(fill).stroke(stroke).corner_radius(6).min_size(vec2(92.0, 30.0));
                    if ui.add(b).clicked() && !active {
                        *current = value;
                        changed = true;
                    }
                }
            });
        });
    changed
}

/// Visual drag-and-drop target for .mpk app files. Returns `true` if Browse was clicked.
pub(super) fn drop_zone(ui: &mut Ui, hovered_label: Option<&str>, enabled: bool) -> bool {
    let hovered = hovered_label.is_some();
    let (fill, border) = if hovered && enabled {
        (Color32::from_rgb(35, 45, 58), Stroke::new(1.5, ACCENT))
    } else if hovered {
        (WAIT_BG, Stroke::new(1.5, WAIT))
    } else {
        (CARD, Stroke::new(1.0, OUTLINE))
    };
    let mut browse = false;
    Frame::new()
        .fill(fill)
        .stroke(border)
        .corner_radius(9)
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                if let Some(name) = hovered_label {
                    if enabled {
                        ui.label(bold(&format!("Drop to install {name}"), 15.5).color(ACCENT));
                    } else {
                        ui.label(bold("Wait for the current action to finish before dropping files", 15.0).color(WAIT_TEXT));
                    }
                } else {
                    if main_button(ui, "Install an app file…", enabled) {
                        browse = true;
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(bold("Drop .mpk files here to install", 15.0));
                        ui.weak("Drag one or more .mpk files anywhere onto this window. Only install apps from trusted sources.");
                    });
                }
            });
        });
    browse
}

/// Middle-truncates long paths so compact (600×500) windows never push buttons off-screen.
pub(super) fn short_path(path: &std::path::Path, max_chars: usize) -> String {
    let s = path.display().to_string();
    let len = s.chars().count();
    if len <= max_chars || max_chars < 12 {
        return s;
    }
    let head = (max_chars - 1) / 3;
    let tail = max_chars - 1 - head;
    let start: String = s.chars().take(head).collect();
    let end: String = s.chars().skip(len - tail).collect();
    format!("{start}…{end}")
}

/// How a click on the button beside it ended. A long reason is cut off, and is there whole under the mouse.
pub(super) fn said(ui: &mut Ui, text: &str) {
    if !text.is_empty() {
        ui.add(egui::Label::new(RichText::new(text).weak()).truncate());
    }
}

/// Compact dark monospace session log shown on demand during active operations.
/// Says whether somebody wants to copy it.
pub(super) fn terminal(ui: &mut Ui, lines: &[String], notice: &str) -> bool {
    let mut copy = false;
    Frame::new()
        .fill(Color32::from_rgb(16, 18, 22))
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(7)
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(bold("Session log", 13.0).color(MUTED));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    copy = ui.small_button("Copy").clicked();
                    said(ui, notice);
                });
            });
            ui.add_space(4.0);
            let h = if ui.ctx().content_rect().height() < 540.0 { 95.0 } else { 145.0 };
            ScrollArea::vertical()
                .id_salt("live-terminal")
                .max_height(h)
                .auto_shrink([false, true])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    if lines.is_empty() {
                        ui.label(RichText::new("Waiting for activity…").monospace().size(12.0).color(MUTED));
                    } else {
                        ui.add(
                            egui::Label::new(
                                RichText::new(lines.join("\n"))
                                    .monospace()
                                    .size(12.0)
                                    .color(Color32::from_rgb(198, 214, 206)),
                            )
                            .selectable(true)
                            .wrap(),
                        );
                    }
                });
        });
    copy
}

/// The one bright box: somebody has to do something, and may be looking elsewhere.
pub(super) fn alert(ui: &mut Ui, title: &str, text: &str) {
    Frame::new().fill(ALERT).corner_radius(9).inner_margin(Margin::same(16)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_top(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 17.0, BAR);
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "!", FontId::new(23.0, FontFamily::Name("Semibold".into())), ALERT);
            ui.vertical(|ui| {
                ui.label(bold(title, 20.0).color(BAR));
                ui.label(RichText::new(text).size(15.5).color(BAR));
            });
        });
    });
}

// Load once per context. The native window and the test renderer use separate contexts.
fn artwork(ui: &mut Ui, label: &'static str, data: &'static [u8], width: f32) {
    let id = egui::Id::unique(label);
    let cached = ui.data(|d| d.get_temp::<TextureHandle>(id));
    let texture = cached.unwrap_or_else(|| {
        let png = eframe::icon_data::from_png_bytes(data).expect("bundled Slate artwork");
        let size = [png.width as usize, png.height as usize];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, &png.rgba);
        let handle = ui.ctx().load_texture(label, image, egui::TextureOptions::LINEAR);
        ui.data_mut(|d| d.insert_temp(id, handle.clone()));
        handle
    });
    let size = texture.resolution_vec2();
    ui.add(egui::Image::new(&texture).fit_to_exact_size(size * (width / size.x)).alt_text(label));
}

pub(super) fn keys(ui: &mut Ui) {
    let cap = if ui.ctx().content_rect().height() < 540.0 { 320.0 } else { 440.0 };
    artwork(
        ui,
        "Lightpack, back and front. Volume Down is the middle side button. Power is below the blue light.",
        include_bytes!("../../data/slate/lightpack.png"),
        ui.available_width().min(cap),
    );
}

/// Unpacked once: the second window asks for it at every picture.
pub(super) fn icon() -> std::sync::Arc<egui::IconData> {
    static ONE: std::sync::OnceLock<std::sync::Arc<egui::IconData>> = std::sync::OnceLock::new();
    ONE.get_or_init(|| eframe::icon_data::from_png_bytes(include_bytes!("../../data/slate/icon-256.png")).expect("bundled Close-up icon").into()).clone()
}

fn bar(x: i8, y: i8) -> Frame {
    Frame::new().fill(BAR).inner_margin(Margin::symmetric(x, y))
}

pub(super) fn header(ui: &mut Ui, s: &Shown) {
    egui::Panel::top("top").frame(bar(20, 11)).show(ui, |ui| {
        ui.horizontal(|ui| {
            artwork(ui, TITLE, include_bytes!("../../data/slate/logo-on-dark.png"), 167.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| status(ui, s));
        });
    });
}

pub(super) fn footer(ui: &mut Ui, log: impl FnOnce(&mut Ui)) {
    egui::Panel::bottom("log").frame(bar(20, 5)).show(ui, log);
}

/// A percentage is for the named phase. Unknown totals never get a fake estimate.
pub(super) fn meter(ui: &mut Ui, fraction: Option<f32>) {
    if let Some(f) = fraction.filter(|f| f.is_finite()) {
        let f = f.clamp(0.0, 1.0);
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 60.0).max(20.0);
            ui.add(egui::ProgressBar::new(f).desired_width(width).desired_height(9.0).fill(ACCENT));
            ui.label(bold(&format!("{}%", (100.0 * f).floor() as u32), 15.0));
        });
    } else {
        ui.spinner();
    }
}

/// The three questions of everybody who waits.
pub(super) fn pace(ui: &mut Ui, p: &crate::words::Pace) {
    ui.columns(3, |c| {
        for (ui, (name, value)) in c.iter_mut().zip([("Copied", &p.amount), ("Speed", &p.speed), ("Time left", &p.left)]) {
            ui.weak(name);
            ui.label(bold(value, 17.0));
        }
    });
}

pub(super) fn progress(ui: &mut Ui, now: usize, stopped: bool) {
    let title = format!("Step {} of {}", now + 1, STEPS.len());
    let accent = if stopped { BAD } else { ACCENT };
    if ui.available_width() < 790.0 || ui.available_height() < 416.0 {
        egui::Panel::top("compact").frame(bar(20, 8)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(bold(&title, 14.0).color(accent));
                ui.label(if now == 5 { "Backup (optional)" } else { STEPS[now] });
                let width = (ui.available_width() / STEPS.len() as f32 - ui.spacing().item_spacing.x).max(4.0);
                for i in 0..STEPS.len() {
                    let (r, _) = ui.allocate_exact_size(vec2(width, 4.0), Sense::hover());
                    ui.painter().rect_filled(r, 2, if i <= now { accent } else { LINE });
                }
            });
        });
        return;
    }
    egui::Panel::left("steps").exact_size(194.0).resizable(false).frame(bar(12, 24)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.label(bold(&title, 15.0));
        });
        let pitch = ((ui.available_height() - 8.0) / STEPS.len() as f32).min(48.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        for (i, step) in STEPS.iter().enumerate() {
            let active = i == now;
            let done = i < now;
            let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), pitch), Sense::hover());
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{} {step}", i + 1)));
            let p = ui.painter();
            let c = r.left_center() + vec2(23.0, 0.0);
            if active {
                p.rect_filled(r.shrink2(vec2(0.0, 3.0)), 7, ACTIVE);
            }
            for (draw, sign) in [(i > 0, -1.0), (i + 1 < STEPS.len(), 1.0)] {
                if draw {
                    p.line_segment([c + vec2(0.0, sign * 13.0), c + vec2(0.0, sign * pitch / 2.0)], Stroke::new(1.0, OUTLINE));
                }
            }
            let fill = if active {
                accent
            } else if done {
                LINE
            } else {
                BAR
            };
            let ring = if i > now { Stroke::new(1.0, OUTLINE) } else { Stroke::NONE };
            p.circle(c, 11.5, fill, ring);
            if done {
                p.add(Shape::line(
                    vec![c + vec2(-4.5, 0.3), c + vec2(-1.2, 3.6), c + vec2(4.8, -3.4)],
                    Stroke::new(1.8, GOOD),
                ));
            } else {
                p.text(c, egui::Align2::CENTER_CENTER, i + 1, FontId::proportional(13.0), if active { BAR } else { MUTED });
            }
            let font = if active { FontId::new(15.0, FontFamily::Name("Semibold".into())) } else { FontId::proportional(15.0) };
            p.text(c + vec2(24.0, if i == 5 { -7.0 } else { 0.0 }), egui::Align2::LEFT_CENTER, step, font, if active { TEXT } else { MUTED });
            if i == 5 {
                p.text(c + vec2(24., 10.), egui::Align2::LEFT_CENTER, "Optional", FontId::proportional(12.), MUTED);
            }
        }
    });
}

pub(super) enum Glyph {
    Apps,
    Backup,
    Help,
    Model,
    Serial,
    System,
    Cable,
    Offline,
    /// How full, in percent.
    Battery(u8),
}

fn glyph(ui: &Ui, c: egui::Pos2, icon: Glyph) {
    let p = ui.painter();
    // On whole pixels, so that straight lines are sharp and equally thick.
    let c = egui::pos2(p.round_to_pixel_center(c.x), p.round_to_pixel_center(c.y));
    let s = Stroke::new(1.5, MUTED);
    let line = |a, b, x, y| {
        p.line_segment([c + vec2(a, b), c + vec2(x, y)], s);
    };
    let rect = |x, y, w, h| {
        p.rect_stroke(egui::Rect::from_center_size(c + vec2(x, y), vec2(w, h)), 2, s, egui::StrokeKind::Middle);
    };
    match icon {
        Glyph::Apps => {
            for x in [-4., 4.] {
                for y in [-4., 4.] {
                    p.rect_stroke(egui::Rect::from_center_size(c + vec2(x, y), vec2(5.5, 5.5)), 1, s, egui::StrokeKind::Middle);
                }
            }
        }
        Glyph::Backup => {
            // One closed outline keeps the sides flush with both curved ends.
            let rim = |y: f32, direction: f32| {
                (0..=24).map(move |i| {
                    let angle = std::f32::consts::PI * i as f32 / 24.;
                    c + vec2(7. * angle.cos(), 2.5 * angle.sin()) * direction + vec2(0., y)
                })
            };
            let outline = rim(-5., -1.).chain(rim(5., 1.)).collect();
            p.add(egui::Shape::closed_line(outline, s));
            for y in [-5., 0.] {
                p.add(egui::Shape::line(rim(y, 1.).collect(), s));
            }
        }
        Glyph::Help => {
            p.circle_stroke(c, 7.5, s);
            p.text(c, egui::Align2::CENTER_CENTER, "?", FontId::proportional(13.), MUTED);
        }
        Glyph::Model => {
            // Goggles with a place for the nose, and an end of the band on each side.
            let goggles = [(-6.5, -4., 2.2), (6.5, -4., 2.2), (6.5, 5., 2.2), (3., 5., 1.2), (0., 1.5, 1.2), (-3., 5., 1.2), (-6.5, 5., 2.2)];
            p.add(egui::Shape::closed_line(rounded(c, &goggles), s));
            line(-9., -2., -9., 2.);
            line(9., -2., 9., 2.);
        }
        Glyph::Serial => {
            for x in [-3., 3.] {
                line(-6., x, 6., x);
                line(x + 1.5, -6., x - 1.5, 6.);
            }
        }
        Glyph::System => {
            // Layers, for the software. A chip has too many small parts for this size.
            p.add(egui::Shape::closed_line(rounded(c, &[(0., -6.5, 1.), (7.5, -2., 1.), (0., 2.5, 1.), (-7.5, -2., 1.)]), s));
            p.add(egui::Shape::line([(-7.5, 2.), (0., 6.5), (7.5, 2.)].map(|(x, y)| c + vec2(x, y)).into(), s));
        }
        Glyph::Cable => {
            rect(0., -3.5, 6., 4.5);
            line(0., -1.2, 0., 6.5);
            line(-2., 2.5, 2., 2.5);
        }
        Glyph::Offline => {
            let arc = |rad: f32| {
                (0..=12).map(move |i| {
                    let a = -std::f32::consts::FRAC_PI_4 * 3.0 + (std::f32::consts::FRAC_PI_2 * i as f32 / 12.0);
                    c + vec2(0.0, 4.0) + vec2(rad * a.cos(), rad * a.sin())
                }).collect()
            };
            p.add(Shape::line(arc(8.0), s));
            p.add(Shape::line(arc(4.5), s));
            p.circle_filled(c + vec2(0.0, 4.0), 1.3, MUTED);
            p.line_segment([c + vec2(-6.0, -5.5), c + vec2(6.0, 5.5)], Stroke::new(1.7, BAD));
        }
        Glyph::Battery(percent) => {
            rect(-1., 0., 14., 9.);
            line(8., -1.5, 8., 1.5);
            let full = (10. * percent.min(100) as f32 / 100.).max(1.);
            p.rect_filled(egui::Rect::from_min_size(c + vec2(-6., -2.5), vec2(full, 5.)), 0.5, MUTED);
        }
    }
}

/// An outline through these points, x, y and how far each corner is rounded. Two neighbours'
/// roundings must fit on the side between them, or the outline turns back and gets a spike.
fn rounded(c: egui::Pos2, corners: &[(f32, f32, f32)]) -> Vec<egui::Pos2> {
    let at = |i: usize| c + vec2(corners[i % corners.len()].0, corners[i % corners.len()].1);
    let n = corners.len();
    (0..n)
        .flat_map(|i| {
            let (before, here, after, r) = (at(i + n - 1), at(i), at(i + 1), corners[i].2);
            debug_assert!(r + corners[(i + 1) % n].2 < (after - here).length());
            let (a, b) = (here + (before - here).normalized() * r, here + (after - here).normalized() * r);
            (0..=6).map(move |k| {
                let t = k as f32 / 6.;
                a.lerp(here, t).lerp(here.lerp(b, t), t)
            })
        })
        .collect()
}

pub(super) fn choice(ui: &mut Ui, icon: Glyph, title: &str, help: &str) -> bool {
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, title));
    let p = ui.painter();
    if response.hovered() || response.has_focus() {
        p.rect_filled(r, 6, ACTIVE);
    }
    glyph(ui, r.left_center() + vec2(15., 0.), icon);
    p.text(
        r.left_center() + vec2(36., 0.),
        egui::Align2::LEFT_CENTER,
        title,
        FontId::new(15., FontFamily::Name("Semibold".into())),
        TEXT,
    );
    let c = r.right_center() - vec2(14., 0.);
    p.add(egui::Shape::line(vec![c - vec2(2., 5.), c + vec2(3., 0.), c + vec2(-2., 5.)], Stroke::new(1.5, MUTED)));
    response.on_hover_text(help).clicked()
}

pub(super) fn detail(ui: &mut Ui, icon: Glyph, title: &str, text: &str, tone: Option<Color32>) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(18., 20.), Sense::hover());
        glyph(ui, r.center(), icon);
        ui.allocate_ui_with_layout(vec2(126., 20.), Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_width(126.0);
            ui.weak(title);
        });
        ui.add(egui::Label::new(bold(text, 15.).color(tone.unwrap_or(TEXT))).selectable(true).wrap());
    });
}

/// Footer link with a GitHub mark, current version, and an arrow badge when a newer release exists.
pub(super) fn github_release(ui: &mut Ui, current: &str, update: Option<&crate::release::Release>) -> bool {
    let label = match update {
        Some(rel) => format!("v{current} · {}", rel.tag),
        None => format!("v{current}"),
    };
    let tooltip = match update {
        Some(rel) => format!("New release {} available on GitHub (current: v{current}). Click to open the download page.", rel.tag),
        None => format!("Phydre Unlock v{current} on GitHub. Click to open Releases."),
    };
    let font = FontId::new(13.0, FontFamily::Name("Semibold".into()));
    let text_w = ui.painter().layout_no_wrap(label.clone(), font.clone(), TEXT).size().x;
    let icon_w = 15.0;
    let arrow_w = if update.is_some() { 15.0 } else { 0.0 };
    let pad_x = if update.is_some() { 8.0 } else { 4.0 };
    let gap = 5.0;
    let width = pad_x * 2.0 + icon_w + gap + text_w + if update.is_some() { gap + arrow_w } else { 0.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(width, 22.0), Sense::click());
    let accessible = match update {
        Some(rel) => format!("New release {} available on GitHub", rel.tag),
        None => format!("GitHub v{current}"),
    };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, accessible.clone()));
    let hovered = response.hovered() || response.has_focus();
    let p = ui.painter();
    if update.is_some() {
        let fill = if hovered { ACCENT.gamma_multiply(0.24) } else { ACCENT.gamma_multiply(0.14) };
        let stroke = Stroke::new(1.0, ACCENT.gamma_multiply(if hovered { 0.75 } else { 0.45 }));
        p.rect(rect, 6, fill, stroke, egui::StrokeKind::Inside);
    } else if hovered {
        p.rect_filled(rect, 6, ACTIVE);
    }
    let fg = if update.is_some() { ACCENT } else if hovered { TEXT } else { MUTED };
    let text_color = if update.is_some() { TEXT } else { fg };
    let galley = p.layout_no_wrap(label, font, text_color);
    let cy = rect.center().y;
    let mut x = rect.left() + pad_x;
    paint_github(p, egui::pos2(x + icon_w * 0.5, cy), fg);
    x += icon_w + gap;
    p.galley(egui::pos2(x, cy - galley.size().y * 0.5), galley, text_color);
    if update.is_some() {
        x += text_w + gap;
        paint_download_arrow(p, egui::pos2(x + arrow_w * 0.5, cy), ACCENT);
    }
    response.on_hover_text(tooltip).clicked()
}

/// Crisp vector GitHub mark (head + ears + body silhouette in a circle).
fn paint_github(p: &egui::Painter, c: egui::Pos2, color: Color32) {
    let c = egui::pos2(p.round_to_pixel_center(c.x), p.round_to_pixel_center(c.y));
    let r = 6.5;
    p.circle_stroke(c, r, Stroke::new(1.3, color));
    // Cat silhouette inside the ring: ears, round head, shoulders.
    let head = [
        (-3.2, -1.5), (-3.5, -4.1), (-1.4, -2.7),
        (1.4, -2.7), (3.5, -4.1), (3.2, -1.5),
        (3.8, 0.4), (2.7, 2.2), (1.3, 2.6),
        (1.8, 5.4), (-1.8, 5.4), (-1.3, 2.6),
        (-2.7, 2.2), (-3.8, 0.4),
    ];
    let pts: Vec<egui::Pos2> = head.iter().map(|(x, y)| c + vec2(*x, *y)).collect();
    p.add(Shape::closed_line(pts, Stroke::new(1.2, color)));
}

/// Crisp downward download arrow over a short tray bar, indicating a new release to download.
fn paint_download_arrow(p: &egui::Painter, c: egui::Pos2, color: Color32) {
    let c = egui::pos2(p.round_to_pixel_center(c.x), p.round_to_pixel_center(c.y));
    let s = Stroke::new(1.6, color);
    p.line_segment([c + vec2(0.0, -4.5), c + vec2(0.0, 2.2)], s);
    p.add(Shape::line(vec![c + vec2(-3.2, -0.8), c + vec2(0.0, 2.4), c + vec2(3.2, -0.8)], s));
    p.line_segment([c + vec2(-4.0, 4.8), c + vec2(4.0, 4.8)], s);
}
