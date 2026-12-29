use crate::env::{
    detect_uv_executable, discover_venv_python_in_dir, hidden_command, inspect_interpreter_named,
    venv_python_path, InterpreterKind, PythonInterpreter,
};
use crate::{RepaintFn, RuntimeEvent, TerminalLineKind};
use crossbeam_channel::Sender;
use std::fs;
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

const PYTHON_KEYWORDS: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif",
    "else", "except", "false", "finally", "for", "from", "global", "if", "import", "in", "is",
    "lambda", "none", "nonlocal", "not", "or", "pass", "raise", "return", "true", "try", "while",
    "with", "yield", "match", "case",
];

const DJANGO_RESERVED_NAMES: &[&str] = &["django", "test", "tests", "site"];

const COMMON_GITIGNORE: &str = "\
# Python
__pycache__/
*.py[cod]
*.egg-info/
.venv/
venv/
env/
.pytest_cache/
.mypy_cache/
.ruff_cache/

# IDE & OS
.idea/
.vscode/
.DS_Store
Thumbs.db
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectTemplate {
    PurePython,
    Django { include_drf: bool },
    FastApi,
    Flask,
    DataScience,
}

impl ProjectTemplate {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::PurePython => "Pure Python",
            Self::Django { .. } => "Django",
            Self::FastApi => "FastAPI",
            Self::Flask => "Flask",
            Self::DataScience => "Data Science",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::PurePython => "Minimal script project with pyproject.toml and README.",
            Self::Django { .. } => "Full-stack Django web app (optional DRF API support).",
            Self::FastApi => "Async REST API starter powered by FastAPI & Uvicorn.",
            Self::Flask => "Lightweight Flask web application starter.",
            Self::DataScience => "Jupyter notebook (.ipynb) starter with src package.",
        }
    }

    pub fn default_install_packages(self) -> bool {
        matches!(
            self,
            Self::Django { .. } | Self::FastApi | Self::Flask
        )
    }

    pub fn packages_to_install(self) -> &'static [&'static str] {
        match self {
            Self::PurePython => &[],
            Self::Django { include_drf: false } => &["django"],
            Self::Django { include_drf: true } => &["django", "djangorestframework"],
            Self::FastApi => &["fastapi", "uvicorn[standard]"],
            Self::Flask => &["flask"],
            Self::DataScience => &["jupyter", "numpy", "pandas"],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectEnvSetup {
    CreateNewVenv {
        base_python: PathBuf,
        use_uv_if_available: bool,
    },
    UseExistingInterpreter(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProjectConfig {
    pub name: String,
    pub parent_dir: PathBuf,
    pub template: ProjectTemplate,
    pub env_setup: ProjectEnvSetup,
    pub install_packages: bool,
}

#[derive(Debug, Clone)]
pub struct CreatedProject {
    pub project_dir: PathBuf,
    pub entry_file: Option<PathBuf>,
    pub interpreter: Option<PythonInterpreter>,
    pub template: ProjectTemplate,
}

/// Sanitizes a user-facing project name into a valid Python/Django package identifier.
pub fn sanitize_django_package_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Project name cannot be empty.".to_owned());
    }
    let sanitized: String = trimmed
        .chars()
        .map(|c| {
            if c == '-' || c.is_whitespace() {
                '_'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();
    if sanitized.is_empty()
        || !sanitized
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        || !sanitized
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(format!(
            "\"{trimmed}\" cannot be converted into a valid Django Python package name."
        ));
    }
    if PYTHON_KEYWORDS.contains(&sanitized.as_str())
        || DJANGO_RESERVED_NAMES.contains(&sanitized.as_str())
    {
        return Err(format!(
            "\"{sanitized}\" is a reserved Python/Django name. Choose a different project name."
        ));
    }
    Ok(sanitized)
}

/// Validates a `NewProjectConfig` before creating any files or directories on disk.
pub fn validate_project_config(cfg: &NewProjectConfig) -> Result<(), String> {
    let name = cfg.name.trim();
    if name.is_empty() {
        return Err("Project name cannot be empty.".to_owned());
    }
    if name.contains('/') || name.contains('\\') || name == "." || name == ".." {
        return Err("Project name must not contain path separators or '..'.".to_owned());
    }
    if cfg.parent_dir.as_os_str().is_empty() || !cfg.parent_dir.is_dir() {
        return Err("Selected parent location does not exist.".to_owned());
    }

    let target_dir = cfg.parent_dir.join(name);
    if target_dir.exists() {
        if !target_dir.is_dir() {
            return Err("A file with that name already exists at the target location.".to_owned());
        }
        let has_entries = fs::read_dir(&target_dir)
            .map_err(|e| format!("Cannot inspect target directory: {e}"))?
            .next()
            .is_some();
        if has_entries {
            return Err(format!(
                "Target directory \"{}\" already exists and is not empty.",
                target_dir.display()
            ));
        }
    }

    if matches!(cfg.template, ProjectTemplate::Django { .. }) {
        let _ = sanitize_django_package_name(name)?;
    }

    match &cfg.env_setup {
        ProjectEnvSetup::CreateNewVenv { base_python, .. } => {
            if !base_python.is_file() {
                return Err("Selected base Python interpreter does not exist.".to_owned());
            }
        }
        ProjectEnvSetup::UseExistingInterpreter(path) => {
            if !path.is_file() {
                return Err("Selected Python interpreter does not exist.".to_owned());
            }
        }
    }

    Ok(())
}

/// Inserts `'rest_framework',` into `INSTALLED_APPS = [...]` inside a Django `settings.py`.
pub fn add_drf_to_django_settings(settings_path: &Path) -> io::Result<()> {
    let content = fs::read_to_string(settings_path)?;
    if content.contains("'rest_framework'") || content.contains("\"rest_framework\"") {
        return Ok(());
    }
    let marker = "INSTALLED_APPS = [";
    let Some(start) = content.find(marker) else {
        return Ok(());
    };
    let after_start = start + marker.len();
    let Some(rel_end) = content[after_start..].find(']') else {
        return Ok(());
    };
    let insert_pos = after_start + rel_end;
    let mut updated = String::with_capacity(content.len() + 32);
    updated.push_str(&content[..insert_pos]);
    if !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push_str("    'rest_framework',\n");
    updated.push_str(&content[insert_pos..]);
    fs::write(settings_path, updated)
}

/// Writes starter template files into `project_dir` and returns the recommended entry file.
pub fn scaffold_project_files(
    cfg: &NewProjectConfig,
    project_dir: &Path,
    online_django_created: bool,
) -> io::Result<Option<PathBuf>> {
    fs::create_dir_all(project_dir)?;
    let name = cfg.name.trim();

    match cfg.template {
        ProjectTemplate::PurePython => {
            let main_py = project_dir.join("main.py");
            fs::write(
                &main_py,
                format!(
                    "def main() -> None:\n    print(\"Hello from {name}!\")\n\n\nif __name__ == \"__main__\":\n    main()\n"
                ),
            )?;
            fs::write(
                project_dir.join("pyproject.toml"),
                format!(
                    "[project]\nname = \"{}\"\nversion = \"0.1.0\"\nrequires-python = \">=3.10\"\n",
                    name.to_ascii_lowercase().replace([' ', '_'], "-")
                ),
            )?;
            fs::write(project_dir.join(".gitignore"), COMMON_GITIGNORE)?;
            fs::write(
                project_dir.join("README.md"),
                format!("# {name}\n\nRun with:\n\n```bash\npython main.py\n```\n"),
            )?;
            Ok(Some(main_py))
        }
        ProjectTemplate::Django { include_drf } => {
            let pkg_name = sanitize_django_package_name(name)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
            let reqs = if include_drf {
                "django\ndjangorestframework\n"
            } else {
                "django\n"
            };
            fs::write(project_dir.join("requirements.txt"), reqs)?;
            fs::write(
                project_dir.join(".gitignore"),
                format!("{COMMON_GITIGNORE}db.sqlite3\nmedia/\nstaticfiles/\n"),
            )?;

            if online_django_created {
                let settings_py = project_dir.join(&pkg_name).join("settings.py");
                if include_drf && settings_py.is_file() {
                    add_drf_to_django_settings(&settings_py)?;
                }
                let entry = if settings_py.is_file() {
                    settings_py
                } else {
                    project_dir.join("manage.py")
                };
                return Ok(Some(entry));
            }

            let readme = project_dir.join("README.md");
            let drf_note = if include_drf {
                "\nAfter running startproject, add `'rest_framework'` to `INSTALLED_APPS` in settings.py.\n"
            } else {
                ""
            };
            fs::write(
                &readme,
                format!(
                    "# {name} (Django Starter)\n\nOffline mode was selected, so Django packages were not installed.\n\n## Next steps\n\n```bash\npip install -r requirements.txt\ndjango-admin startproject {pkg_name} .\npython manage.py runserver\n```{drf_note}"
                ),
            )?;
            Ok(Some(readme))
        }
        ProjectTemplate::FastApi => {
            let main_py = project_dir.join("main.py");
            fs::write(
                &main_py,
                format!(
                    "from fastapi import FastAPI\n\napp = FastAPI(title=\"{name}\")\n\n\n@app.get(\"/\")\ndef read_root() -> dict[str, str]:\n    return {{\"message\": \"Hello from {name}!\"}}\n\n\n@app.get(\"/health\")\ndef health_check() -> dict[str, str]:\n    return {{\"status\": \"ok\"}}\n"
                ),
            )?;
            fs::write(
                project_dir.join("requirements.txt"),
                "fastapi\nuvicorn[standard]\n",
            )?;
            fs::write(project_dir.join(".gitignore"), COMMON_GITIGNORE)?;
            Ok(Some(main_py))
        }
        ProjectTemplate::Flask => {
            let app_py = project_dir.join("app.py");
            fs::write(
                &app_py,
                format!(
                    "from flask import Flask\n\napp = Flask(__name__)\n\n\n@app.route(\"/\")\ndef index() -> str:\n    return \"Hello from {name}!\"\n\n\nif __name__ == \"__main__\":\n    app.run(debug=True)\n"
                ),
            )?;
            fs::write(project_dir.join("requirements.txt"), "flask\n")?;
            fs::write(project_dir.join(".gitignore"), COMMON_GITIGNORE)?;
            Ok(Some(app_py))
        }
        ProjectTemplate::DataScience => {
            let src_dir = project_dir.join("src");
            fs::create_dir_all(&src_dir)?;
            fs::write(src_dir.join("__init__.py"), "")?;
            fs::write(
                project_dir.join("requirements.txt"),
                "jupyter\nnumpy\npandas\nmatplotlib\n",
            )?;
            fs::write(project_dir.join(".gitignore"), COMMON_GITIGNORE)?;

            let notebook = serde_json::json!({
                "cells": [
                    {
                        "cell_type": "markdown",
                        "metadata": {},
                        "source": [
                            format!("# {name}\n"),
                            "\n",
                            "Starter data science notebook.\n"
                        ]
                    },
                    {
                        "cell_type": "code",
                        "execution_count": null,
                        "metadata": {},
                        "outputs": [],
                        "source": [
                            "import sys\n",
                            "print(\"Python:\", sys.version)\n"
                        ]
                    }
                ],
                "metadata": {
                    "kernelspec": {
                        "display_name": "Python 3",
                        "language": "python",
                        "name": "python3"
                    },
                    "language_info": {
                        "name": "python"
                    }
                },
                "nbformat": 4,
                "nbformat_minor": 5
            });
            let nb_path = project_dir.join("main.ipynb");
            let json_text = serde_json::to_string_pretty(&notebook)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
            fs::write(&nb_path, json_text)?;
            Ok(Some(nb_path))
        }
    }
}

/// Runs project creation, venv setup, package installation, and template scaffolding off the UI thread.
pub fn create_project_async(
    cfg: NewProjectConfig,
    tx: Sender<RuntimeEvent>,
    repaint: RepaintFn,
) {
    thread::Builder::new()
        .name("ide-new-project".into())
        .spawn(move || {
            let result = run_create_project(&cfg, &tx, &repaint);
            let _ = tx.send(RuntimeEvent::ProjectCreated(result));
            repaint();
        })
        .ok();
}

fn emit_step(tx: &Sender<RuntimeEvent>, repaint: &RepaintFn, msg: impl Into<String>) {
    let text = msg.into();
    let _ = tx.send(RuntimeEvent::ProjectCreationStep(text.clone()));
    let _ = tx.send(RuntimeEvent::TerminalLine {
        kind: TerminalLineKind::System,
        text,
    });
    repaint();
}

fn run_create_project(
    cfg: &NewProjectConfig,
    tx: &Sender<RuntimeEvent>,
    repaint: &RepaintFn,
) -> Result<CreatedProject, String> {
    validate_project_config(cfg)?;

    let project_dir = cfg.parent_dir.join(cfg.name.trim());
    emit_step(tx, repaint, format!("Creating directory {}...", project_dir.display()));
    fs::create_dir_all(&project_dir)
        .map_err(|e| format!("Failed to create project directory: {e}"))?;

    let mut use_uv = false;
    let interpreter = match &cfg.env_setup {
        ProjectEnvSetup::CreateNewVenv {
            base_python,
            use_uv_if_available,
        } => {
            use_uv = *use_uv_if_available;
            let venv_dir = project_dir.join(".venv");
            let uv_exe = if use_uv { detect_uv_executable() } else { None };
            emit_step(tx, repaint, "Creating .venv virtual environment...");

            let ok = if let Some(uv) = &uv_exe {
                let mut cmd = hidden_command(uv);
                cmd.arg("venv")
                    .arg(&venv_dir)
                    .arg("--python")
                    .arg(base_python)
                    .current_dir(&project_dir);
                if run_streaming_command(cmd, tx, repaint).is_ok() {
                    true
                } else {
                    emit_step(
                        tx,
                        repaint,
                        "uv venv failed; falling back to python -m venv...",
                    );
                    let mut fb = hidden_command(base_python);
                    fb.args(["-m", "venv"])
                        .arg(&venv_dir)
                        .current_dir(&project_dir);
                    run_streaming_command(fb, tx, repaint)?;
                    false
                }
            } else {
                let mut cmd = hidden_command(base_python);
                cmd.args(["-m", "venv"])
                    .arg(&venv_dir)
                    .current_dir(&project_dir);
                run_streaming_command(cmd, tx, repaint)?;
                false
            };
            let _ = ok;
            let py_path = venv_python_path(&venv_dir);
            inspect_interpreter_named(
                py_path,
                InterpreterKind::WorkspaceVenv,
                Some(".venv".to_owned()),
            )
            .ok_or_else(|| "Created .venv, but Python executable could not be probed.".to_owned())?
        }
        ProjectEnvSetup::UseExistingInterpreter(path) => {
            let py = discover_venv_python_in_dir(path).unwrap_or_else(|| path.clone());
            inspect_interpreter_named(py, InterpreterKind::Custom, None)
                .ok_or_else(|| format!("Selected interpreter is invalid: {}", path.display()))?
        }
    };

    let packages = cfg.template.packages_to_install();
    if cfg.install_packages && !packages.is_empty() {
        emit_step(
            tx,
            repaint,
            format!("Installing {}...", packages.join(", ")),
        );
        let uv_exe = if use_uv { detect_uv_executable() } else { None };
        if let Some(uv) = uv_exe {
            let mut cmd = hidden_command(&uv);
            cmd.args(["pip", "install", "--python"])
                .arg(&interpreter.path)
                .args(packages)
                .current_dir(&project_dir);
            if run_streaming_command(cmd, tx, repaint).is_err() {
                emit_step(
                    tx,
                    repaint,
                    "uv pip install failed; falling back to python -m pip...",
                );
                let mut pip_cmd = hidden_command(&interpreter.path);
                pip_cmd
                    .args(["-m", "pip", "install"])
                    .args(packages)
                    .current_dir(&project_dir);
                run_streaming_command(pip_cmd, tx, repaint)?;
            }
        } else {
            let mut pip_cmd = hidden_command(&interpreter.path);
            pip_cmd
                .args(["-m", "pip", "install"])
                .args(packages)
                .current_dir(&project_dir);
            run_streaming_command(pip_cmd, tx, repaint)?;
        }
    }

    let mut online_django_created = false;
    if let ProjectTemplate::Django { .. } = cfg.template {
        if cfg.install_packages {
            let pkg_name = sanitize_django_package_name(&cfg.name)?;
            emit_step(
                tx,
                repaint,
                format!("Running django startproject {pkg_name} . ..."),
            );
            let mut cmd = hidden_command(&interpreter.path);
            cmd.args(["-m", "django", "startproject", &pkg_name, "."])
                .current_dir(&project_dir);
            run_streaming_command(cmd, tx, repaint)?;
            online_django_created = true;
        }
    }

    emit_step(tx, repaint, "Generating starter project files...");
    let entry_file = scaffold_project_files(cfg, &project_dir, online_django_created)
        .map_err(|e| format!("Failed to write starter files: {e}"))?;

    emit_step(
        tx,
        repaint,
        format!("Project \"{}\" created successfully.", cfg.name.trim()),
    );

    Ok(CreatedProject {
        project_dir,
        entry_file,
        interpreter: Some(interpreter),
        template: cfg.template,
    })
}

fn run_streaming_command(
    mut cmd: Command,
    tx: &Sender<RuntimeEvent>,
    repaint: &RepaintFn,
) -> Result<(), String> {
    cmd.env("PYTHONUNBUFFERED", "1")
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to launch command: {e}"))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let out_handle = stdout.map(|pipe| {
        let tx = tx.clone();
        let repaint = std::sync::Arc::clone(repaint);
        thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                let _ = tx.send(RuntimeEvent::TerminalLine {
                    kind: TerminalLineKind::Stdout,
                    text: line,
                });
                repaint();
            }
        })
    });
    let err_handle = stderr.map(|pipe| {
        let tx = tx.clone();
        let repaint = std::sync::Arc::clone(repaint);
        thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                let _ = tx.send(RuntimeEvent::TerminalLine {
                    kind: TerminalLineKind::Stderr,
                    text: line,
                });
                repaint();
            }
        })
    });

    let status = child
        .wait()
        .map_err(|e| format!("Failed while waiting for command: {e}"))?;
    if let Some(h) = out_handle {
        let _ = h.join();
    }
    if let Some(h) = err_handle {
        let _ = h.join();
    }
    if status.success() {
        Ok(())
    } else {
        Err(format!("Command exited with status {status}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("pyrust_scaffold_test_{label}_{nanos}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn validates_names_existing_dirs_and_django_keywords() {
        let parent = make_temp_dir("validate");
        let fake_py = parent.join("python_stub.exe");
        fs::write(&fake_py, b"").unwrap();

        assert_eq!(sanitize_django_package_name("my-shop").unwrap(), "my_shop");
        assert_eq!(sanitize_django_package_name("My App").unwrap(), "my_app");
        assert!(sanitize_django_package_name("class").is_err());
        assert!(sanitize_django_package_name("django").is_err());
        assert!(sanitize_django_package_name("123app").is_err());

        let base_cfg = NewProjectConfig {
            name: String::new(),
            parent_dir: parent.clone(),
            template: ProjectTemplate::PurePython,
            env_setup: ProjectEnvSetup::UseExistingInterpreter(fake_py.clone()),
            install_packages: false,
        };
        assert!(validate_project_config(&base_cfg).is_err());

        let existing = parent.join("occupied");
        fs::create_dir_all(&existing).unwrap();
        fs::write(existing.join("file.txt"), "hi").unwrap();
        let occ_cfg = NewProjectConfig {
            name: "occupied".to_owned(),
            ..base_cfg.clone()
        };
        assert!(validate_project_config(&occ_cfg).is_err());

        let kw_django = NewProjectConfig {
            name: "class".to_owned(),
            template: ProjectTemplate::Django { include_drf: true },
            ..base_cfg.clone()
        };
        assert!(validate_project_config(&kw_django).is_err());

        let valid_django = NewProjectConfig {
            name: "my-shop".to_owned(),
            template: ProjectTemplate::Django { include_drf: true },
            ..base_cfg
        };
        assert!(validate_project_config(&valid_django).is_ok());

        let _ = fs::remove_dir_all(&parent);
    }

    #[test]
    fn scaffolds_all_templates_and_patches_drf_settings() {
        let parent = make_temp_dir("templates");
        let fake_py = parent.join("python_stub.exe");
        fs::write(&fake_py, b"").unwrap();

        for (dir_name, template) in [
            ("pure_app", ProjectTemplate::PurePython),
            ("fast_app", ProjectTemplate::FastApi),
            ("flask_app", ProjectTemplate::Flask),
            ("ds_app", ProjectTemplate::DataScience),
            (
                "dj_app",
                ProjectTemplate::Django { include_drf: true },
            ),
        ] {
            let cfg = NewProjectConfig {
                name: dir_name.to_owned(),
                parent_dir: parent.clone(),
                template,
                env_setup: ProjectEnvSetup::UseExistingInterpreter(fake_py.clone()),
                install_packages: false,
            };
            let target = parent.join(dir_name);
            let entry = scaffold_project_files(&cfg, &target, false).unwrap().unwrap();
            assert!(entry.is_file());
            assert!(target.join(".gitignore").is_file());

            match template {
                ProjectTemplate::PurePython => {
                    assert!(target.join("main.py").is_file());
                    assert!(target.join("pyproject.toml").is_file());
                }
                ProjectTemplate::FastApi => {
                    let main = fs::read_to_string(target.join("main.py")).unwrap();
                    assert!(main.contains("FastAPI("));
                }
                ProjectTemplate::Flask => {
                    let app = fs::read_to_string(target.join("app.py")).unwrap();
                    assert!(app.contains("Flask("));
                }
                ProjectTemplate::DataScience => {
                    let nb_text = fs::read_to_string(target.join("main.ipynb")).unwrap();
                    let val: serde_json::Value = serde_json::from_str(&nb_text).unwrap();
                    assert_eq!(val["nbformat"], 4);
                    assert!(target.join("src/__init__.py").is_file());
                }
                ProjectTemplate::Django { .. } => {
                    let reqs = fs::read_to_string(target.join("requirements.txt")).unwrap();
                    assert!(reqs.contains("djangorestframework"));
                }
            }
        }

        // Test DRF injection into settings.py (and idempotency).
        let settings = parent.join("settings.py");
        fs::write(
            &settings,
            "INSTALLED_APPS = [\n    'django.contrib.admin',\n]\n",
        )
        .unwrap();
        add_drf_to_django_settings(&settings).unwrap();
        add_drf_to_django_settings(&settings).unwrap();
        let patched = fs::read_to_string(&settings).unwrap();
        assert_eq!(patched.matches("'rest_framework'").count(), 1);

        let _ = fs::remove_dir_all(&parent);
    }
}
