use crate::theme::IdeTheme;
use egui::{Color32, CursorIcon, Pos2, Rect, Rounding, Sense, Shape, Stroke};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryIconKind {
    FolderClosed,
    FolderOpen,
    Python,
    Notebook,
    Rust,
    Config,
    Json,
    Markdown,
    Web,
    Shell,
    Git,
    Binary,
    GenericFile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolIcon {
    NewFile,
    NewFolder,
    CollapseAll,
    Refresh,
    CollapsePanel,
    ExpandPanel,
}

pub fn entry_icon_kind(path: &Path, is_dir: bool, is_expanded: bool) -> EntryIconKind {
    if is_dir {
        return if is_expanded {
            EntryIconKind::FolderOpen
        } else {
            EntryIconKind::FolderClosed
        };
    }

    if let Some(file_name) = path.file_name().and_then(|n| n.to_str()) {
        let lower = file_name.to_ascii_lowercase();
        if matches!(lower.as_str(), ".gitignore" | ".gitattributes" | ".gitmodules") {
            return EntryIconKind::Git;
        }
        if lower == ".env" || lower.starts_with(".env.") {
            return EntryIconKind::Config;
        }
    }

    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("py" | "pyi" | "pyw") => EntryIconKind::Python,
        Some("ipynb") => EntryIconKind::Notebook,
        Some("rs") => EntryIconKind::Rust,
        Some("json" | "jsonc") => EntryIconKind::Json,
        Some("toml" | "yaml" | "yml" | "ini" | "cfg" | "env") => EntryIconKind::Config,
        Some("md" | "txt" | "rst") => EntryIconKind::Markdown,
        Some("html" | "htm" | "css" | "scss" | "js" | "jsx" | "ts" | "tsx") => EntryIconKind::Web,
        Some("ps1" | "bat" | "cmd" | "sh" | "bash" | "zsh") => EntryIconKind::Shell,
        Some(
            "pdf" | "docx" | "doc" | "zip" | "rar" | "7z" | "tar" | "gz" | "exe" | "dll" | "so"
            | "dylib" | "pt" | "pth" | "onnx" | "bin" | "png" | "jpg" | "jpeg" | "ico" | "db"
            | "sqlite",
        ) => EntryIconKind::Binary,
        _ => EntryIconKind::GenericFile,
    }
}

fn maybe_dim(color: Color32, dimmed: bool) -> Color32 {
    if dimmed {
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 115)
    } else {
        color
    }
}

pub fn paint_entry_icon(
    painter: &egui::Painter,
    rect: Rect,
    kind: EntryIconKind,
    theme: &IdeTheme,
    dimmed: bool,
) {
    let s = rect.width().min(rect.height());
    let r = Rect::from_center_size(rect.center(), egui::vec2(s, s));
    let x0 = r.left();
    let y0 = r.top();
    let px = |fx: f32, fy: f32| Pos2::new(x0 + fx * s, y0 + fy * s);
    let tone = |dark: Color32, light: Color32| maybe_dim(if theme.is_light { light } else { dark }, dimmed);

    match kind {
        EntryIconKind::FolderClosed => {
            let fill = tone(Color32::from_rgb(176, 152, 102), Color32::from_rgb(206, 162, 74));
            let stroke = Stroke::new(1.0_f32, tone(Color32::from_rgb(142, 122, 80), Color32::from_rgb(164, 124, 48)));
            // Tab
            painter.rect_filled(
                Rect::from_min_max(px(0.10, 0.20), px(0.46, 0.36)),
                Rounding::same(1.2_f32),
                fill,
            );
            // Body
            let body = Rect::from_min_max(px(0.10, 0.30), px(0.90, 0.82));
            painter.rect_filled(body, Rounding::same(1.6_f32), fill);
            painter.rect_stroke(body, Rounding::same(1.6_f32), stroke);
        }
        EntryIconKind::FolderOpen => {
            let back = tone(Color32::from_rgb(142, 120, 78), Color32::from_rgb(176, 134, 56));
            let front = tone(Color32::from_rgb(204, 178, 118), Color32::from_rgb(224, 180, 86));
            painter.rect_filled(
                Rect::from_min_max(px(0.10, 0.20), px(0.46, 0.36)),
                Rounding::same(1.2_f32),
                back,
            );
            painter.rect_filled(
                Rect::from_min_max(px(0.10, 0.30), px(0.84, 0.78)),
                Rounding::same(1.4_f32),
                back,
            );
            // Angled front flap
            painter.add(Shape::convex_polygon(
                vec![px(0.10, 0.80), px(0.22, 0.44), px(0.93, 0.44), px(0.82, 0.80)],
                front,
                Stroke::new(0.8_f32, back),
            ));
        }
        EntryIconKind::Python => {
            let blue = tone(Color32::from_rgb(76, 152, 224), Color32::from_rgb(46, 112, 186));
            let yellow = tone(Color32::from_rgb(236, 198, 78), Color32::from_rgb(206, 156, 24));
            let dot_bg = maybe_dim(theme.panel_bg, dimmed);
            // Top-left blue body + snout
            painter.rect_filled(
                Rect::from_min_max(px(0.24, 0.12), px(0.68, 0.46)),
                Rounding::same(2.0_f32),
                blue,
            );
            painter.rect_filled(
                Rect::from_min_max(px(0.12, 0.30), px(0.56, 0.56)),
                Rounding::same(1.8_f32),
                blue,
            );
            // Bottom-right yellow body + snout
            painter.rect_filled(
                Rect::from_min_max(px(0.32, 0.54), px(0.76, 0.88)),
                Rounding::same(2.0_f32),
                yellow,
            );
            painter.rect_filled(
                Rect::from_min_max(px(0.44, 0.44), px(0.88, 0.70)),
                Rounding::same(1.8_f32),
                yellow,
            );
            // Crisp eye dots
            painter.circle_filled(px(0.36, 0.24), s * 0.065, dot_bg);
            painter.circle_filled(px(0.64, 0.76), s * 0.065, dot_bg);
        }
        EntryIconKind::Notebook => {
            let orange = tone(Color32::from_rgb(238, 138, 56), Color32::from_rgb(214, 108, 22));
            let page = Rect::from_min_max(px(0.24, 0.14), px(0.86, 0.86));
            painter.rect_stroke(page, Rounding::same(1.4_f32), Stroke::new(1.2_f32, orange));
            // Spine rings
            for fy in [0.30, 0.50, 0.70] {
                painter.line_segment([px(0.12, fy), px(0.28, fy)], Stroke::new(1.3_f32, orange));
            }
            // Inner lines
            painter.line_segment([px(0.38, 0.38), px(0.72, 0.38)], Stroke::new(1.0_f32, orange));
            painter.line_segment([px(0.38, 0.58), px(0.64, 0.58)], Stroke::new(1.0_f32, orange));
        }
        EntryIconKind::Rust => {
            let rust = tone(Color32::from_rgb(224, 126, 86), Color32::from_rgb(190, 84, 42));
            let center = r.center();
            let outer = s * 0.36;
            painter.circle_stroke(center, outer, Stroke::new(1.4_f32, rust));
            // Gear teeth
            for i in 0..8 {
                let angle = i as f32 * std::f32::consts::FRAC_PI_4;
                let a = Pos2::new(center.x + angle.cos() * (outer - 0.5), center.y + angle.sin() * (outer - 0.5));
                let b = Pos2::new(center.x + angle.cos() * (outer + 1.8), center.y + angle.sin() * (outer + 1.8));
                painter.line_segment([a, b], Stroke::new(1.5_f32, rust));
            }
            painter.circle_filled(center, s * 0.12, rust);
        }
        EntryIconKind::Config => {
            let gold = tone(Color32::from_rgb(218, 178, 86), Color32::from_rgb(176, 128, 22));
            let st = Stroke::new(1.2_f32, gold);
            for (fy, kx) in [(0.28, 0.36), (0.50, 0.66), (0.72, 0.44)] {
                painter.line_segment([px(0.14, fy), px(0.86, fy)], st);
                painter.circle_filled(px(kx, fy), s * 0.10, gold);
            }
        }
        EntryIconKind::Json => {
            let teal = tone(Color32::from_rgb(92, 196, 186), Color32::from_rgb(24, 138, 128));
            let st = Stroke::new(1.25_f32, teal);
            // Left `{`
            painter.add(Shape::line(
                vec![px(0.42, 0.18), px(0.28, 0.24), px(0.28, 0.44), px(0.18, 0.50), px(0.28, 0.56), px(0.28, 0.76), px(0.42, 0.82)],
                st,
            ));
            // Right `}`
            painter.add(Shape::line(
                vec![px(0.58, 0.18), px(0.72, 0.24), px(0.72, 0.44), px(0.82, 0.50), px(0.72, 0.56), px(0.72, 0.76), px(0.58, 0.82)],
                st,
            ));
        }
        EntryIconKind::Markdown => {
            let doc = tone(Color32::from_rgb(138, 198, 148), Color32::from_rgb(56, 136, 72));
            let st = Stroke::new(1.1_f32, doc);
            painter.rect_stroke(
                Rect::from_min_max(px(0.18, 0.12), px(0.82, 0.88)),
                Rounding::same(1.4_f32),
                st,
            );
            painter.line_segment([px(0.32, 0.34), px(0.68, 0.34)], st);
            painter.line_segment([px(0.32, 0.52), px(0.68, 0.52)], st);
            painter.line_segment([px(0.32, 0.70), px(0.54, 0.70)], st);
        }
        EntryIconKind::Web => {
            let cyan = tone(Color32::from_rgb(96, 186, 240), Color32::from_rgb(26, 118, 196));
            let st = Stroke::new(1.25_f32, cyan);
            painter.add(Shape::line(vec![px(0.36, 0.28), px(0.16, 0.50), px(0.36, 0.72)], st));
            painter.add(Shape::line(vec![px(0.64, 0.28), px(0.84, 0.50), px(0.64, 0.72)], st));
            painter.line_segment([px(0.56, 0.22), px(0.44, 0.78)], st);
        }
        EntryIconKind::Shell => {
            let green = tone(Color32::from_rgb(122, 206, 138), Color32::from_rgb(38, 142, 62));
            let st = Stroke::new(1.25_f32, green);
            painter.rect_stroke(
                Rect::from_min_max(px(0.12, 0.20), px(0.88, 0.80)),
                Rounding::same(1.6_f32),
                Stroke::new(1.0_f32, green),
            );
            painter.add(Shape::line(vec![px(0.28, 0.38), px(0.46, 0.50), px(0.28, 0.62)], st));
            painter.line_segment([px(0.52, 0.62), px(0.72, 0.62)], st);
        }
        EntryIconKind::Git => {
            let coral = tone(Color32::from_rgb(232, 118, 92), Color32::from_rgb(198, 72, 46));
            let st = Stroke::new(1.25_f32, coral);
            painter.line_segment([px(0.32, 0.26), px(0.32, 0.74)], st);
            painter.add(Shape::line(vec![px(0.32, 0.58), px(0.66, 0.42), px(0.66, 0.30)], st));
            painter.circle_filled(px(0.32, 0.24), s * 0.10, coral);
            painter.circle_filled(px(0.32, 0.76), s * 0.10, coral);
            painter.circle_filled(px(0.66, 0.28), s * 0.10, coral);
        }
        EntryIconKind::Binary => {
            let muted = tone(Color32::from_rgb(138, 144, 156), Color32::from_rgb(112, 118, 130));
            let st = Stroke::new(1.1_f32, muted);
            let box_rect = Rect::from_min_max(px(0.20, 0.44), px(0.80, 0.84));
            painter.rect_filled(box_rect, Rounding::same(1.5_f32), muted);
            painter.add(Shape::line(
                vec![px(0.32, 0.44), px(0.32, 0.26), px(0.50, 0.18), px(0.68, 0.26), px(0.68, 0.44)],
                st,
            ));
        }
        EntryIconKind::GenericFile => {
            let fg = tone(Color32::from_rgb(168, 174, 186), Color32::from_rgb(104, 110, 122));
            let st = Stroke::new(1.1_f32, fg);
            painter.add(Shape::closed_line(
                vec![px(0.20, 0.12), px(0.62, 0.12), px(0.82, 0.32), px(0.82, 0.88), px(0.20, 0.88)],
                st,
            ));
            painter.add(Shape::line(
                vec![px(0.62, 0.12), px(0.62, 0.32), px(0.82, 0.32)],
                st,
            ));
        }
    }
}

pub fn paint_tool_icon(painter: &egui::Painter, rect: Rect, icon: ToolIcon, color: Color32) {
    let s = rect.width().min(rect.height());
    let r = Rect::from_center_size(rect.center(), egui::vec2(s, s));
    let px = |fx: f32, fy: f32| Pos2::new(r.left() + fx * s, r.top() + fy * s);
    let st = Stroke::new(1.3_f32, color);

    match icon {
        ToolIcon::NewFile => {
            painter.add(Shape::closed_line(
                vec![px(0.18, 0.12), px(0.58, 0.12), px(0.76, 0.30), px(0.76, 0.88), px(0.18, 0.88)],
                st,
            ));
            painter.line_segment([px(0.68, 0.64), px(0.92, 0.64)], Stroke::new(1.4_f32, color));
            painter.line_segment([px(0.80, 0.52), px(0.80, 0.76)], Stroke::new(1.4_f32, color));
        }
        ToolIcon::NewFolder => {
            painter.add(Shape::closed_line(
                vec![
                    px(0.10, 0.24),
                    px(0.42, 0.24),
                    px(0.50, 0.34),
                    px(0.88, 0.34),
                    px(0.88, 0.82),
                    px(0.10, 0.82),
                ],
                st,
            ));
            painter.line_segment([px(0.49, 0.46), px(0.49, 0.70)], Stroke::new(1.35_f32, color));
            painter.line_segment([px(0.37, 0.58), px(0.61, 0.58)], Stroke::new(1.35_f32, color));
        }
        ToolIcon::CollapseAll => {
            painter.add(Shape::line(vec![px(0.24, 0.22), px(0.50, 0.44), px(0.76, 0.22)], st));
            painter.add(Shape::line(vec![px(0.24, 0.78), px(0.50, 0.56), px(0.76, 0.78)], st));
        }
        ToolIcon::Refresh => {
            let c = r.center();
            let rad = s * 0.31;
            let mut pts = Vec::with_capacity(14);
            for i in 0..14 {
                let t = -0.35 + (i as f32 / 13.0_f32) * (std::f32::consts::TAU * 0.78);
                pts.push(Pos2::new(c.x + t.cos() * rad, c.y + t.sin() * rad));
            }
            if let Some(&tip) = pts.last() {
                painter.add(Shape::line(pts, st));
                painter.add(Shape::line(
                    vec![
                        Pos2::new(tip.x - s * 0.14, tip.y - s * 0.04),
                        tip,
                        Pos2::new(tip.x + s * 0.02, tip.y - s * 0.16),
                    ],
                    st,
                ));
            }
        }
        ToolIcon::CollapsePanel => {
            painter.add(Shape::line(vec![px(0.24, 0.30), px(0.50, 0.56), px(0.76, 0.30)], st));
            painter.line_segment([px(0.20, 0.76), px(0.80, 0.76)], st);
        }
        ToolIcon::ExpandPanel => {
            painter.add(Shape::line(vec![px(0.24, 0.70), px(0.50, 0.44), px(0.76, 0.70)], st));
            painter.line_segment([px(0.20, 0.24), px(0.80, 0.24)], st);
        }
    }
}

pub fn icon_button(
    ui: &mut egui::Ui,
    icon: ToolIcon,
    tooltip: &str,
    enabled: bool,
    theme: &IdeTheme,
) -> egui::Response {
    let btn_size = egui::vec2(22.0_f32, 22.0_f32);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(btn_size, sense);
    if enabled && resp.hovered() {
        ui.painter()
            .rect_filled(rect, Rounding::same(4.0_f32), theme.hover_bg);
    }
    let color = if !enabled {
        Color32::from_rgba_unmultiplied(
            theme.text_muted.r(),
            theme.text_muted.g(),
            theme.text_muted.b(),
            100,
        )
    } else if resp.hovered() {
        theme.text_primary
    } else {
        theme.text_muted
    };
    let icon_rect = rect.shrink(3.5_f32);
    paint_tool_icon(ui.painter(), icon_rect, icon, color);
    resp.on_hover_text(tooltip)
}

pub fn close_icon_button(ui: &mut egui::Ui, theme: &IdeTheme) -> egui::Response {
    close_icon_button_with_tooltip(ui, egui::vec2(26.0_f32, 24.0_f32), 9.5_f32, "Close (Esc)", theme)
}

pub fn close_icon_button_compact(
    ui: &mut egui::Ui,
    tooltip: &str,
    theme: &IdeTheme,
) -> egui::Response {
    close_icon_button_with_tooltip(ui, egui::vec2(20.0_f32, 18.0_f32), 7.5_f32, tooltip, theme)
}

pub fn close_icon_button_with_tooltip(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    span: f32,
    tooltip: &str,
    theme: &IdeTheme,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered();
    let pressed = resp.is_pointer_button_down_on();
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let (fill, stroke_color) = if pressed {
        (Color32::from_rgb(178, 45, 45), Color32::WHITE)
    } else if hovered {
        let hover_red = if theme.is_light {
            Color32::from_rgb(218, 68, 68)
        } else {
            Color32::from_rgba_unmultiplied(212, 66, 66, 215)
        };
        (hover_red, Color32::WHITE)
    } else {
        (Color32::TRANSPARENT, theme.text_muted)
    };

    if fill != Color32::TRANSPARENT {
        ui.painter()
            .rect_filled(rect, Rounding::same(5.0_f32), fill);
    }

    let c = rect.center();
    let h = span * 0.5_f32;
    let st = Stroke::new(1.6_f32, stroke_color);
    ui.painter()
        .line_segment([Pos2::new(c.x - h, c.y - h), Pos2::new(c.x + h, c.y + h)], st);
    ui.painter()
        .line_segment([Pos2::new(c.x + h, c.y - h), Pos2::new(c.x - h, c.y + h)], st);

    resp.on_hover_text(tooltip)
}
