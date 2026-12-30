use egui::{ColorImage, TextureHandle, TextureOptions};
use ide_core::IconPackMeta;
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Options, Tree};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

const MAX_CACHED_ICONS: usize = 256;
const RASTER_SIZE: u32 = 32;

/// Lazy, memory-bounded SVG icon pack texture cache.
/// Never pre-loads or pre-rasterizes all icons in a pack (e.g., `vscode-icons`'s 1,862 SVGs).
pub struct IconPackCache {
    active_pack: Option<IconPackMeta>,
    is_light: bool,
    textures: HashMap<String, Option<TextureHandle>>,
}

impl Default for IconPackCache {
    fn default() -> Self {
        Self::new()
    }
}

impl IconPackCache {
    pub fn new() -> Self {
        Self {
            active_pack: None,
            is_light: false,
            textures: HashMap::new(),
        }
    }

    pub fn sync_pack(&mut self, pack: Option<IconPackMeta>, is_light: bool) {
        let pack_changed = match (&self.active_pack, &pack) {
            (Some(a), Some(b)) => a.name != b.name || a.icons_dir != b.icons_dir,
            (None, None) => false,
            _ => true,
        };
        if pack_changed || self.is_light != is_light {
            self.active_pack = pack;
            self.is_light = is_light;
            self.textures.clear();
        }
    }

    /// Lazily resolves and rasterizes a single matching SVG icon at 32x32 HiDPI.
    /// Returns `None` if no external pack is active, no icon matches, or SVG parsing fails.
    pub fn get_or_load(
        &mut self,
        ctx: &egui::Context,
        path: &Path,
        is_dir: bool,
        is_expanded: bool,
    ) -> Option<TextureHandle> {
        let pack = self.active_pack.as_ref()?;
        let candidates = resolve_icon_candidates(path, is_dir, is_expanded, self.is_light);
        let cache_key = candidates.first()?.clone();

        if let Some(cached) = self.textures.get(&cache_key) {
            return cached.clone();
        }

        if self.textures.len() >= MAX_CACHED_ICONS {
            self.textures.clear();
        }

        let mut loaded: Option<TextureHandle> = None;
        for file_name in &candidates {
            if !file_name.ends_with(".svg") {
                continue;
            }
            let icon_path = pack.icons_dir.join(file_name);
            if !icon_path.is_file() {
                continue;
            }
            let Ok(bytes) = fs::read(&icon_path) else {
                continue;
            };
            let Some(color_image) = rasterize_svg_to_color_image(&bytes, RASTER_SIZE) else {
                continue;
            };
            let tex_name = format!("icon_pack::{}:{file_name}", pack.name);
            loaded = Some(ctx.load_texture(tex_name, color_image, TextureOptions::LINEAR));
            break;
        }

        self.textures.insert(cache_key, loaded.clone());
        loaded
    }
}

/// Rasterizes a single SVG byte slice into a centered, aspect-preserving `size x size` `ColorImage`.
pub fn rasterize_svg_to_color_image(svg_bytes: &[u8], size: u32) -> Option<ColorImage> {
    if size == 0 || svg_bytes.is_empty() {
        return None;
    }
    let opts = Options::default();
    let tree = Tree::from_data(svg_bytes, &opts).ok()?;
    let tree_size = tree.size();
    let w = tree_size.width();
    let h = tree_size.height();
    if w <= 0.0_f32 || h <= 0.0_f32 || !w.is_finite() || !h.is_finite() {
        return None;
    }
    let mut pixmap = Pixmap::new(size, size)?;
    let target = size as f32;
    let scale = (target / w).min(target / h);
    let tx = (target - w * scale) * 0.5_f32;
    let ty = (target - h * scale) * 0.5_f32;
    let transform = Transform::from_scale(scale, scale).post_translate(tx, ty);
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    Some(ColorImage::from_rgba_premultiplied(
        [size as usize, size as usize],
        pixmap.data(),
    ))
}

/// Resolves ordered `vscode-icons`-compatible SVG filenames for any file or folder path.
pub fn resolve_icon_candidates(
    path: &Path,
    is_dir: bool,
    is_expanded: bool,
    is_light: bool,
) -> Vec<String> {
    let mut base_names: Vec<String> = Vec::new();
    let push_unique = |list: &mut Vec<String>, s: String| {
        if !list.contains(&s) {
            list.push(s);
        }
    };

    if is_dir {
        let dir_lower = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let suffix = if is_expanded { "_opened" } else { "" };

        let mapped = match dir_lower.as_str() {
            "src" | "source" => Some("src"),
            "tests" | "test" | "__tests__" => Some("test"),
            ".git" => Some("git"),
            ".github" => Some("github"),
            "docs" | "doc" => Some("docs"),
            "assets" | "asset" | "images" | "img" => Some("asset"),
            "config" | "configs" | ".config" => Some("config"),
            "api" => Some("api"),
            "app" => Some("app"),
            "components" | "component" => Some("component"),
            "static" | "public" => Some("public"),
            "templates" | "template" => Some("template"),
            "migrations" | "db" | "database" => Some("db"),
            "venv" | ".venv" | "env" => Some("python"),
            "node_modules" => Some("node"),
            "target" | "dist" | "build" => Some("dist"),
            ".vscode" => Some("vscode"),
            "scripts" => Some("script"),
            "utils" | "helpers" => Some("helper"),
            "models" => Some("model"),
            "views" => Some("view"),
            "controllers" => Some("controller"),
            _ => None,
        };
        if let Some(m) = mapped {
            push_unique(&mut base_names, format!("folder_type_{m}{suffix}.svg"));
            if is_expanded {
                push_unique(&mut base_names, format!("folder_type_{m}.svg"));
            }
        }
        if dir_lower == "static" {
            push_unique(&mut base_names, format!("folder_type_asset{suffix}.svg"));
        }
        if !dir_lower.is_empty() {
            let clean = dir_lower.trim_start_matches('.');
            if !clean.is_empty() {
                push_unique(&mut base_names, format!("folder_type_{clean}{suffix}.svg"));
            }
        }
        push_unique(
            &mut base_names,
            if is_expanded {
                "default_folder_opened.svg".to_owned()
            } else {
                "default_folder.svg".to_owned()
            },
        );
    } else {
        let file_lower = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        // Exact filename matches first.
        match file_lower.as_str() {
            "cargo.toml" | "cargo.lock" => {
                push_unique(&mut base_names, "file_type_cargo.svg".to_owned());
            }
            "dockerfile" | "docker-compose.yml" | "docker-compose.yaml" => {
                push_unique(&mut base_names, "file_type_docker.svg".to_owned());
                push_unique(&mut base_names, "file_type_docker2.svg".to_owned());
            }
            ".gitignore" | ".gitattributes" | ".gitmodules" => {
                push_unique(&mut base_names, "file_type_git.svg".to_owned());
            }
            "readme.md" | "readme.txt" | "readme" => {
                push_unique(&mut base_names, "file_type_markdown.svg".to_owned());
            }
            "license" | "license.md" | "license.txt" | "copying" | "notice" | "notice.txt" => {
                push_unique(&mut base_names, "file_type_license.svg".to_owned());
            }
            "requirements.txt" => {
                push_unique(&mut base_names, "file_type_pip.svg".to_owned());
                push_unique(&mut base_names, "file_type_pythonconfig.svg".to_owned());
            }
            "pyproject.toml" => {
                push_unique(&mut base_names, "file_type_poetry.svg".to_owned());
                push_unique(&mut base_names, "file_type_toml.svg".to_owned());
            }
            "manage.py" | "wsgi.py" | "asgi.py" => {
                push_unique(&mut base_names, "file_type_django.svg".to_owned());
                push_unique(&mut base_names, "file_type_python.svg".to_owned());
            }
            ".env" => {
                push_unique(&mut base_names, "file_type_dotenv.svg".to_owned());
            }
            "pytest.ini" | "conftest.py" => {
                push_unique(&mut base_names, "file_type_pytest.svg".to_owned());
                push_unique(&mut base_names, "file_type_python.svg".to_owned());
            }
            _ => {
                if file_lower.starts_with(".env.") {
                    push_unique(&mut base_names, "file_type_dotenv.svg".to_owned());
                } else if file_lower.starts_with("dockerfile.") {
                    push_unique(&mut base_names, "file_type_docker.svg".to_owned());
                }
            }
        }

        // Extension matches next.
        if let Some(ext) = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
        {
            let ext_candidates: &[&str] = match ext.as_str() {
                "py" | "pyi" | "pyw" => &["file_type_python.svg"],
                "ipynb" => &["file_type_jupyter.svg"],
                "rs" => &["file_type_rust.svg"],
                "toml" => &["file_type_toml.svg"],
                "json" | "jsonc" => &["file_type_json.svg"],
                "yaml" | "yml" => &["file_type_yaml.svg"],
                "md" | "markdown" => &["file_type_markdown.svg"],
                "html" | "htm" => &["file_type_html.svg"],
                "css" | "scss" => &["file_type_css.svg"],
                "js" | "mjs" | "cjs" => &["file_type_js.svg"],
                "jsx" => &["file_type_reactjs.svg", "file_type_js.svg"],
                "ts" => &["file_type_typescript.svg"],
                "tsx" => &["file_type_reactts.svg", "file_type_typescript.svg"],
                "sql" => &["file_type_sql.svg"],
                "sqlite" | "sqlite3" | "db" => &["file_type_db.svg", "file_type_sql.svg"],
                "sh" | "bash" | "zsh" => &["file_type_shell.svg"],
                "ps1" | "psm1" => &["file_type_powershell.svg"],
                "bat" | "cmd" => &["file_type_bat.svg"],
                "pdf" => &["file_type_pdf.svg"],
                "zip" | "rar" | "7z" | "tar" | "gz" | "xz" => &["file_type_zip.svg"],
                "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" | "bmp" => {
                    &["file_type_image.svg"]
                }
                "csv" => &["file_type_csv.svg"],
                "xlsx" | "xls" => &["file_type_excel.svg"],
                "docx" | "doc" => &["file_type_word.svg"],
                "txt" | "log" => &["file_type_text.svg"],
                "ini" => &["file_type_ini.svg", "file_type_config.svg"],
                "cfg" => &["file_type_config.svg", "file_type_ini.svg"],
                "xml" => &["file_type_xml.svg"],
                "c" => &["file_type_c.svg"],
                "h" => &["file_type_cheader.svg", "file_type_c.svg"],
                "cpp" | "cc" | "cxx" => &["file_type_cpp.svg"],
                "hpp" | "hh" => &["file_type_cppheader.svg", "file_type_cpp.svg"],
                "java" => &["file_type_java.svg"],
                "go" => &["file_type_go.svg"],
                _ => &[],
            };
            for c in ext_candidates {
                push_unique(&mut base_names, (*c).to_owned());
            }
            // Generic extension fallback works with any of the 1,862 vscode-icons entries.
            if !ext.is_empty() {
                push_unique(&mut base_names, format!("file_type_{ext}.svg"));
            }
        }

        push_unique(&mut base_names, "default_file.svg".to_owned());
    }

    if !is_light {
        return base_names;
    }

    // Light themes check `file_type_light_*` / `folder_type_light_*` before standard variants.
    let mut with_light = Vec::with_capacity(base_names.len() * 2);
    for name in base_names {
        if let Some(rest) = name.strip_prefix("file_type_") {
            with_light.push(format!("file_type_light_{rest}"));
        } else if let Some(rest) = name.strip_prefix("folder_type_") {
            with_light.push(format!("folder_type_light_{rest}"));
        }
        with_light.push(name);
    }
    with_light
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_vscode_icons_candidates_for_files_folders_and_light_theme() {
        let py_dark = resolve_icon_candidates(Path::new("main.py"), false, false, false);
        assert_eq!(py_dark[0], "file_type_python.svg");
        assert!(py_dark.contains(&"default_file.svg".to_owned()));

        let py_light = resolve_icon_candidates(Path::new("main.py"), false, false, true);
        assert_eq!(py_light[0], "file_type_light_python.svg");
        assert_eq!(py_light[1], "file_type_python.svg");

        let cargo = resolve_icon_candidates(Path::new("Cargo.toml"), false, false, false);
        assert_eq!(cargo[0], "file_type_cargo.svg");

        let django = resolve_icon_candidates(Path::new("manage.py"), false, false, false);
        assert_eq!(django[0], "file_type_django.svg");
        assert!(django.contains(&"file_type_python.svg".to_owned()));

        let src_closed = resolve_icon_candidates(Path::new("src"), true, false, false);
        assert_eq!(src_closed[0], "folder_type_src.svg");
        assert!(src_closed.contains(&"default_folder.svg".to_owned()));

        let src_open = resolve_icon_candidates(Path::new("src"), true, true, true);
        assert_eq!(src_open[0], "folder_type_light_src_opened.svg");
        assert_eq!(src_open[1], "folder_type_src_opened.svg");
        assert!(src_open.contains(&"default_folder_opened.svg".to_owned()));
    }

    #[test]
    fn rasterizes_minimal_svg_to_32x32_color_image() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6" fill="#3574F0"/></svg>"##;
        let img = rasterize_svg_to_color_image(svg, 32).expect("svg should rasterize");
        assert_eq!(img.size, [32, 32]);
        assert!(img.pixels.iter().any(|p| p.a() > 0));
        assert!(rasterize_svg_to_color_image(b"not-an-svg", 32).is_none());
    }
}
