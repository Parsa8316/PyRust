use crate::env::is_pyvenv_dir;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunConfig {
    CurrentFile,
    DjangoServer {
        manage_py: PathBuf,
        host_port: String,
    },
    FastApiServer {
        module_app: String,
        cwd: PathBuf,
    },
    FlaskServer {
        app_file: PathBuf,
    },
}

impl RunConfig {
    pub fn label(&self) -> String {
        match self {
            Self::CurrentFile => "Current File".to_owned(),
            Self::DjangoServer { host_port, .. } => format!("Django: runserver ({host_port})"),
            Self::FastApiServer { module_app, .. } => format!("FastAPI: {module_app}"),
            Self::FlaskServer { .. } => "Flask: run".to_owned(),
        }
    }
}

/// Detects PyCharm-style run targets inside `workspace` without executing Python.
pub fn detect_run_configs(workspace: &Path) -> Vec<RunConfig> {
    let mut configs = vec![RunConfig::CurrentFile];

    // 1. Django `manage.py` at root or 1 level deep (skipping venvs and noise dirs).
    let root_manage = workspace.join("manage.py");
    if root_manage.is_file() {
        configs.push(RunConfig::DjangoServer {
            manage_py: root_manage,
            host_port: "127.0.0.1:8000".to_owned(),
        });
    } else if let Ok(entries) = fs::read_dir(workspace) {
        let mut sub_dirs: Vec<PathBuf> = entries
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                if !e.file_type().ok()?.is_dir() {
                    return None;
                }
                let name = e.file_name().to_string_lossy().into_owned();
                if matches!(
                    name.as_str(),
                    ".git" | ".venv" | "venv" | "env" | "node_modules" | "target" | "__pycache__"
                ) || is_pyvenv_dir(&p)
                {
                    return None;
                }
                Some(p)
            })
            .collect();
        sub_dirs.sort();
        for dir in sub_dirs {
            let manage = dir.join("manage.py");
            if manage.is_file() {
                configs.push(RunConfig::DjangoServer {
                    manage_py: manage,
                    host_port: "127.0.0.1:8000".to_owned(),
                });
                break;
            }
        }
    }

    // 2. FastAPI (`main.py` containing `FastAPI(`).
    let main_py = workspace.join("main.py");
    if main_py.is_file() && file_contains_snippet(&main_py, "FastAPI(") {
        configs.push(RunConfig::FastApiServer {
            module_app: "main:app".to_owned(),
            cwd: workspace.to_path_buf(),
        });
    }

    // 3. Flask (`app.py` containing `Flask(`).
    let app_py = workspace.join("app.py");
    if app_py.is_file() && file_contains_snippet(&app_py, "Flask(") {
        configs.push(RunConfig::FlaskServer { app_file: app_py });
    }

    configs
}

fn file_contains_snippet(path: &Path, snippet: &str) -> bool {
    const MAX_CHECK_BYTES: u64 = 256 * 1024;
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if meta.len() > MAX_CHECK_BYTES {
        return false;
    }
    fs::read_to_string(path)
        .map(|text| text.contains(snippet))
        .unwrap_or(false)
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
        let dir = std::env::temp_dir().join(format!("pyrust_run_cfg_test_{label}_{nanos}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn detects_django_fastapi_and_flask_run_configs() {
        let ws = make_temp_dir("detect");
        fs::create_dir_all(ws.join("backend")).unwrap();
        fs::write(ws.join("backend/manage.py"), "#!/usr/bin/env python\n").unwrap();
        fs::write(ws.join("main.py"), "from fastapi import FastAPI\napp = FastAPI()\n").unwrap();
        fs::write(ws.join("app.py"), "from flask import Flask\napp = Flask(__name__)\n").unwrap();

        let cfgs = detect_run_configs(&ws);
        assert!(matches!(cfgs[0], RunConfig::CurrentFile));
        assert!(cfgs.iter().any(|c| matches!(c, RunConfig::DjangoServer { .. })));
        assert!(cfgs.iter().any(|c| matches!(c, RunConfig::FastApiServer { .. })));
        assert!(cfgs.iter().any(|c| matches!(c, RunConfig::FlaskServer { .. })));

        let _ = fs::remove_dir_all(&ws);
    }
}
