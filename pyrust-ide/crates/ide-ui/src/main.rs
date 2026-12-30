#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod debug_view;
mod dock;
mod editor_view;
mod git_publish;
mod git_view;
mod help_view;
mod icons;
mod new_project;
mod notebook_view;
mod notifications;
mod packages_view;
mod project_tree;
mod quick_open;
mod search_view;
mod settings_view;
mod svg_icons;
mod terminal_view;
mod theme;
mod tree_dialog;
mod ui_kit;
mod welcome_view;

use app::{normalize_path, PyRustApp};
use resvg::tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) const APP_ICON_PNG: &[u8] = include_bytes!("../../../assets/pyrust-icon.png");
const WINDOW_ICON_SIZE: u32 = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CliLaunchTarget {
    Directory(PathBuf),
    File { workspace: PathBuf, file: PathBuf },
}

pub(crate) fn classify_cli_launch_path(arg: &Path) -> Option<CliLaunchTarget> {
    if arg.as_os_str().is_empty() {
        return None;
    }
    let abs = if arg.is_absolute() {
        arg.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(arg)
    };
    let norm = normalize_path(&abs);
    if norm.is_dir() {
        Some(CliLaunchTarget::Directory(norm))
    } else if norm.is_file() {
        let workspace = norm
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        Some(CliLaunchTarget::File {
            workspace,
            file: norm,
        })
    } else {
        None
    }
}

fn decode_and_scale_png(png_bytes: &[u8], size: u32) -> Option<Pixmap> {
    if size == 0 || png_bytes.is_empty() {
        return None;
    }
    let src = Pixmap::decode_png(png_bytes).ok()?;
    if src.width() == size && src.height() == size {
        return Some(src);
    }
    let mut dst = Pixmap::new(size, size)?;
    let target = size as f32;
    let sw = src.width() as f32;
    let sh = src.height() as f32;
    let scale = (target / sw).min(target / sh);
    let tx = (target - sw * scale) * 0.5_f32;
    let ty = (target - sh * scale) * 0.5_f32;
    let paint = PixmapPaint {
        quality: FilterQuality::Bicubic,
        ..PixmapPaint::default()
    };
    let transform = Transform::from_scale(scale, scale).post_translate(tx, ty);
    dst.as_mut()
        .draw_pixmap(0, 0, src.as_ref(), &paint, transform, None);
    Some(dst)
}

pub(crate) fn render_app_icon_color_image(size: u32) -> Option<egui::ColorImage> {
    let pixmap = decode_and_scale_png(APP_ICON_PNG, size)?;
    Some(egui::ColorImage::from_rgba_premultiplied(
        [size as usize, size as usize],
        pixmap.data(),
    ))
}

pub(crate) fn load_window_icon_from_png(png_bytes: &[u8], size: u32) -> Option<egui::IconData> {
    let pixmap = decode_and_scale_png(png_bytes, size)?;
    let premul = pixmap.data();
    let mut rgba = Vec::with_capacity(premul.len());
    // egui::IconData expects unpremultiplied RGBA; tiny-skia stores premultiplied RGBA.
    for px in premul.chunks_exact(4) {
        let a = px[3];
        if a == 0 {
            rgba.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            rgba.extend_from_slice(px);
        } else {
            let af = a as f32 / 255.0_f32;
            let unpremul = |c: u8| ((c as f32 / af).round().clamp(0.0_f32, 255.0_f32)) as u8;
            rgba.extend_from_slice(&[unpremul(px[0]), unpremul(px[1]), unpremul(px[2]), a]);
        }
    }
    Some(egui::IconData {
        rgba,
        width: size,
        height: size,
    })
}

fn main() -> eframe::Result<()> {
    let launch_target = std::env::args_os()
        .nth(1)
        .and_then(|arg| classify_cli_launch_path(Path::new(&arg)));

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([800.0, 500.0])
        .with_title("PyRust IDE");
    if let Some(icon) = load_window_icon_from_png(APP_ICON_PNG, WINDOW_ICON_SIZE) {
        viewport = viewport.with_icon(Arc::new(icon));
    }

    let native_options = eframe::NativeOptions {
        viewport,
        vsync: true,
        ..Default::default()
    };

    eframe::run_native(
        "PyRust IDE",
        native_options,
        Box::new(move |cc| Ok(Box::new(PyRustApp::new(cc, launch_target)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_ico_from_png(png_bytes: &[u8], sizes: &[u32]) -> Vec<u8> {
        let mut pngs: Vec<(u32, Vec<u8>)> = Vec::with_capacity(sizes.len());
        for &size in sizes {
            let pixmap = decode_and_scale_png(png_bytes, size)
                .unwrap_or_else(|| panic!("failed to decode/scale PNG at {size}x{size}"));
            let png = pixmap
                .encode_png()
                .unwrap_or_else(|e| panic!("failed to encode PNG at {size}x{size}: {e}"));
            pngs.push((size, png));
        }

        let count = pngs.len() as u16;
        let mut out = Vec::new();
        // ICONDIR header: reserved=0, type=1 (ICO), count=N
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&1_u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());

        let mut offset = 6_u32 + (pngs.len() as u32) * 16_u32;
        for (size, png) in &pngs {
            let dim_byte = if *size >= 256 { 0_u8 } else { *size as u8 };
            out.push(dim_byte); // width
            out.push(dim_byte); // height
            out.push(0); // color count
            out.push(0); // reserved
            out.extend_from_slice(&1_u16.to_le_bytes()); // color planes
            out.extend_from_slice(&32_u16.to_le_bytes()); // bits per pixel
            out.extend_from_slice(&(png.len() as u32).to_le_bytes());
            out.extend_from_slice(&offset.to_le_bytes());
            offset += png.len() as u32;
        }
        for (_, png) in pngs {
            out.extend_from_slice(&png);
        }
        out
    }

    #[test]
    #[ignore = "utility generator for assets/pyrust.ico"]
    fn generate_app_ico() {
        let sizes = [16_u32, 24, 32, 48, 64, 256];
        let ico_bytes = build_ico_from_png(APP_ICON_PNG, &sizes);
        let out_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/pyrust.ico");
        std::fs::write(&out_path, &ico_bytes).expect("failed to write assets/pyrust.ico");
    }

    #[test]
    fn app_icon_png_decodes_to_64x64_rgba_with_transparent_corners() {
        let icon = load_window_icon_from_png(APP_ICON_PNG, 64).expect("icon decode failed");
        assert_eq!(icon.width, 64);
        assert_eq!(icon.height, 64);
        assert_eq!(icon.rgba.len(), 64 * 64 * 4);
        // Transparent outer squircle corners and opaque center.
        assert_eq!(icon.rgba[3], 0);
        let center_idx = ((32 * 64) + 32) * 4 + 3;
        assert_eq!(icon.rgba[center_idx], 255);
    }

    #[test]
    fn app_ico_has_valid_header_and_six_frames() {
        let ico_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/pyrust.ico");
        let bytes = std::fs::read(&ico_path).expect("assets/pyrust.ico must exist");
        assert!(bytes.len() > 6 + 6 * 16);
        assert_eq!(&bytes[0..4], &[0x00, 0x00, 0x01, 0x00]);
        assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), 6);
    }

    #[test]
    fn classify_cli_launch_path_handles_dir_file_and_missing() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("pyrust_cli_test_{stamp}"));
        let file = dir.join("sample.py");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&file, "print('hi')\n").unwrap();

        match classify_cli_launch_path(&dir) {
            Some(CliLaunchTarget::Directory(got)) => assert_eq!(got, normalize_path(&dir)),
            other => panic!("expected Directory, got {other:?}"),
        }
        match classify_cli_launch_path(&file) {
            Some(CliLaunchTarget::File {
                workspace,
                file: got_file,
            }) => {
                assert_eq!(workspace, normalize_path(&dir));
                assert_eq!(got_file, normalize_path(&file));
            }
            other => panic!("expected File, got {other:?}"),
        }
        assert!(classify_cli_launch_path(&dir.join("does_not_exist.py")).is_none());
        assert!(classify_cli_launch_path(Path::new("")).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
