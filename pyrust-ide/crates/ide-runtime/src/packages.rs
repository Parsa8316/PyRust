use crate::env::{detect_uv_executable, hidden_command};
use crate::{RepaintFn, RuntimeEvent, TerminalLineKind};
use crossbeam_channel::Sender;
use serde_json::Value;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

const LIST_PACKAGES_SCRIPT: &str = r#"
import importlib.metadata as md, json
items = []
for d in md.distributions():
    name = (d.metadata.get("Name") or "").strip()
    if not name:
        continue
    version = (d.version or "").strip()
    summary = (d.metadata.get("Summary") or "").strip()
    editable = False
    try:
        raw = d.read_text("direct_url.json")
        if raw:
            info = json.loads(raw)
            editable = bool(info.get("dir_info", {}).get("editable", False))
    except Exception:
        pass
    items.append({"name": name, "version": version, "summary": summary, "editable": editable})
print(json.dumps(items))
"#;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledPackage {
    pub name: String,
    pub version: String,
    pub summary: String,
    pub latest_version: Option<String>,
    pub is_editable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageActionKind {
    Install,
    Upgrade,
    Uninstall,
    InstallRequirements,
    FreezeRequirements,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageOperationResult {
    pub action: PackageActionKind,
    pub ok: bool,
    pub summary: String,
    pub mutates_env: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageCommandSpec {
    Install { specs: Vec<String>, upgrade: bool },
    Uninstall { packages: Vec<String> },
    InstallRequirements { req_file: PathBuf },
    FreezeRequirements,
    Outdated,
}

/// Normalizes a Python distribution name for deduplication and outdated lookups (PEP 503-style).
pub fn normalize_package_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut prev_dash = false;
    for ch in name.trim().chars() {
        if matches!(ch, '-' | '_' | '.') {
            if !prev_dash && !out.is_empty() {
                out.push('-');
                prev_dash = true;
            }
        } else {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Parses comma- or whitespace-separated pip package specs and rejects flag injection / control chars.
pub fn parse_package_specs(raw: &str) -> Result<Vec<String>, String> {
    if raw.chars().any(char::is_control) {
        return Err("Package specification contains invalid control characters.".to_owned());
    }
    let specs: Vec<String> = raw
        .split(|ch: char| ch == ',' || ch.is_whitespace())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if specs.is_empty() {
        return Err("Enter at least one package name.".to_owned());
    }
    for spec in &specs {
        if spec.starts_with('-') {
            return Err(format!(
                "Invalid package spec '{spec}': flags starting with '-' are not allowed."
            ));
        }
    }
    Ok(specs)
}

/// Parses JSON output produced by `LIST_PACKAGES_SCRIPT` (`importlib.metadata.distributions()`).
pub fn parse_installed_packages_json(raw: &str) -> Result<Vec<InstalledPackage>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let value: Value = serde_json::from_str(trimmed)
        .map_err(|e| format!("Failed to parse installed packages JSON: {e}"))?;
    let arr = value
        .as_array()
        .ok_or_else(|| "Installed packages JSON must be an array.".to_owned())?;

    let mut dedup: HashMap<String, InstalledPackage> = HashMap::new();
    for item in arr {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if name.is_empty() {
            continue;
        }
        let version = item
            .get("version")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_owned();
        let summary = item
            .get("summary")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_owned();
        let is_editable = item
            .get("editable")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let key = normalize_package_name(name);
        dedup.entry(key).or_insert_with(|| InstalledPackage {
            name: name.to_owned(),
            version,
            summary,
            latest_version: None,
            is_editable,
        });
    }

    let mut list: Vec<InstalledPackage> = dedup.into_values().collect();
    list.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(list)
}

/// Parses JSON output from `pip list --outdated --format=json` or `uv pip list --outdated --format=json`.
pub fn parse_outdated_packages_json(raw: &str) -> Result<HashMap<String, String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(HashMap::new());
    }
    let value: Value = serde_json::from_str(trimmed)
        .map_err(|e| format!("Failed to parse outdated packages JSON: {e}"))?;
    let arr = value
        .as_array()
        .ok_or_else(|| "Outdated packages JSON must be an array.".to_owned())?;

    let mut map = HashMap::new();
    for item in arr {
        let Some(name) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        let Some(latest) = item.get("latest_version").and_then(Value::as_str) else {
            continue;
        };
        if !name.trim().is_empty() && !latest.trim().is_empty() {
            map.insert(normalize_package_name(name), latest.trim().to_owned());
        }
    }
    Ok(map)
}

/// Builds `(program, args)` preferring `uv pip` when `uv_path` is provided, falling back to `python -m pip`.
pub fn build_package_command_spec(
    python_path: &Path,
    spec: &PackageCommandSpec,
    uv_path: Option<&Path>,
) -> (PathBuf, Vec<OsString>) {
    let mut args = Vec::new();
    if let Some(uv) = uv_path {
        args.push(OsString::from("pip"));
        match spec {
            PackageCommandSpec::Install { specs, upgrade } => {
                args.push(OsString::from("install"));
                args.push(OsString::from("--python"));
                args.push(python_path.as_os_str().to_os_string());
                if *upgrade {
                    args.push(OsString::from("--upgrade"));
                }
                for s in specs {
                    args.push(OsString::from(s));
                }
            }
            PackageCommandSpec::Uninstall { packages } => {
                args.push(OsString::from("uninstall"));
                args.push(OsString::from("--python"));
                args.push(python_path.as_os_str().to_os_string());
                for p in packages {
                    args.push(OsString::from(p));
                }
            }
            PackageCommandSpec::InstallRequirements { req_file } => {
                args.push(OsString::from("install"));
                args.push(OsString::from("--python"));
                args.push(python_path.as_os_str().to_os_string());
                args.push(OsString::from("-r"));
                args.push(req_file.as_os_str().to_os_string());
            }
            PackageCommandSpec::FreezeRequirements => {
                args.push(OsString::from("freeze"));
                args.push(OsString::from("--python"));
                args.push(python_path.as_os_str().to_os_string());
            }
            PackageCommandSpec::Outdated => {
                args.push(OsString::from("list"));
                args.push(OsString::from("--outdated"));
                args.push(OsString::from("--format=json"));
                args.push(OsString::from("--python"));
                args.push(python_path.as_os_str().to_os_string());
            }
        }
        return (uv.to_path_buf(), args);
    }

    args.push(OsString::from("-m"));
    args.push(OsString::from("pip"));
    match spec {
        PackageCommandSpec::Install { specs, upgrade } => {
            args.push(OsString::from("install"));
            if *upgrade {
                args.push(OsString::from("--upgrade"));
            }
            for s in specs {
                args.push(OsString::from(s));
            }
        }
        PackageCommandSpec::Uninstall { packages } => {
            args.push(OsString::from("uninstall"));
            args.push(OsString::from("-y"));
            for p in packages {
                args.push(OsString::from(p));
            }
        }
        PackageCommandSpec::InstallRequirements { req_file } => {
            args.push(OsString::from("install"));
            args.push(OsString::from("-r"));
            args.push(req_file.as_os_str().to_os_string());
        }
        PackageCommandSpec::FreezeRequirements => {
            args.push(OsString::from("freeze"));
        }
        PackageCommandSpec::Outdated => {
            args.push(OsString::from("list"));
            args.push(OsString::from("--outdated"));
            args.push(OsString::from("--format=json"));
        }
    }
    (python_path.to_path_buf(), args)
}

/// Lists installed packages rapidly via stdlib `importlib.metadata.distributions()`.
pub fn list_installed_packages(python_path: &Path) -> Result<Vec<InstalledPackage>, String> {
    let output = hidden_command(python_path)
        .args(["-c", LIST_PACKAGES_SCRIPT])
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .env("PYTHONUNBUFFERED", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Failed to launch Python for package listing: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(if stderr.is_empty() {
            format!("Package listing exited with {}", output.status)
        } else {
            stderr
        });
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_installed_packages_json(&stdout)
}

pub fn list_installed_packages_async(
    python_path: PathBuf,
    tx: Sender<RuntimeEvent>,
    repaint: RepaintFn,
) {
    let _ = thread::Builder::new()
        .name("ide-pkg-list".to_owned())
        .spawn(move || {
            let result = list_installed_packages(&python_path);
            let _ = tx.send(RuntimeEvent::PackagesListed {
                python_path,
                result,
            });
            repaint();
        });
}

/// Explicit on-demand outdated package check (never triggered automatically).
pub fn check_outdated_packages_async(
    python_path: PathBuf,
    use_uv: bool,
    tx: Sender<RuntimeEvent>,
    repaint: RepaintFn,
) {
    let _ = thread::Builder::new()
        .name("ide-pkg-outdated".to_owned())
        .spawn(move || {
            let uv_path = if use_uv {
                detect_uv_executable()
            } else {
                None
            };
            let (program, args) =
                build_package_command_spec(&python_path, &PackageCommandSpec::Outdated, uv_path.as_deref());
            let mut cmd = hidden_command(&program);
            cmd.args(&args)
                .env("PYTHONUTF8", "1")
                .env("PYTHONIOENCODING", "utf-8")
                .env("PYTHONUNBUFFERED", "1")
                .env("PIP_DISABLE_PIP_VERSION_CHECK", "1")
                .env("UV_NO_PROGRESS", "1")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());

            let result = match cmd.output() {
                Ok(out) if out.status.success() => {
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    parse_outdated_packages_json(&stdout)
                }
                Ok(out) => {
                    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                    Err(if stderr.is_empty() {
                        format!("Outdated check exited with {}", out.status)
                    } else {
                        stderr
                    })
                }
                Err(e) => Err(format!("Failed to run outdated check: {e}")),
            };
            let _ = tx.send(RuntimeEvent::OutdatedPackagesChecked {
                python_path,
                result,
            });
            repaint();
        });
}

/// Streaming cancellable runner for `uv pip` / `python -m pip` operations.
pub struct PackageManager {
    active_child: Arc<Mutex<Option<Child>>>,
}

impl Default for PackageManager {
    fn default() -> Self {
        Self::new()
    }
}

impl PackageManager {
    pub fn new() -> Self {
        Self {
            active_child: Arc::new(Mutex::new(None)),
        }
    }

    pub fn is_running(&self) -> bool {
        self.active_child
            .lock()
            .map(|guard| guard.is_some())
            .unwrap_or(false)
    }

    pub fn stop(&self) {
        if let Ok(mut guard) = self.active_child.lock() {
            if let Some(child) = guard.as_mut() {
                #[cfg(windows)]
                {
                    let pid = child.id();
                    let _ = hidden_command("taskkill")
                        .args(["/PID", &pid.to_string(), "/T", "/F"])
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                }
                let _ = child.kill();
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn install(
        &self,
        python_path: PathBuf,
        specs: Vec<String>,
        upgrade: bool,
        use_uv: bool,
        cwd: PathBuf,
        tx: Sender<RuntimeEvent>,
        repaint: RepaintFn,
    ) {
        let action = if upgrade {
            PackageActionKind::Upgrade
        } else {
            PackageActionKind::Install
        };
        let label = if upgrade {
            format!("Upgraded {}", specs.join(", "))
        } else {
            format!("Installed {}", specs.join(", "))
        };
        self.spawn_streaming(
            python_path,
            PackageCommandSpec::Install { specs, upgrade },
            action,
            label,
            true,
            use_uv,
            cwd,
            None,
            tx,
            repaint,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn uninstall(
        &self,
        python_path: PathBuf,
        packages: Vec<String>,
        use_uv: bool,
        cwd: PathBuf,
        tx: Sender<RuntimeEvent>,
        repaint: RepaintFn,
    ) {
        let label = format!("Uninstalled {}", packages.join(", "));
        self.spawn_streaming(
            python_path,
            PackageCommandSpec::Uninstall { packages },
            PackageActionKind::Uninstall,
            label,
            true,
            use_uv,
            cwd,
            None,
            tx,
            repaint,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn install_requirements(
        &self,
        python_path: PathBuf,
        req_file: PathBuf,
        use_uv: bool,
        cwd: PathBuf,
        tx: Sender<RuntimeEvent>,
        repaint: RepaintFn,
    ) {
        let label = format!("Installed from {}", req_file.display());
        self.spawn_streaming(
            python_path,
            PackageCommandSpec::InstallRequirements { req_file },
            PackageActionKind::InstallRequirements,
            label,
            true,
            use_uv,
            cwd,
            None,
            tx,
            repaint,
        );
    }

    pub fn freeze_requirements(
        &self,
        python_path: PathBuf,
        output_path: PathBuf,
        use_uv: bool,
        cwd: PathBuf,
        tx: Sender<RuntimeEvent>,
        repaint: RepaintFn,
    ) {
        let label = format!("Exported {}", output_path.display());
        self.spawn_streaming(
            python_path,
            PackageCommandSpec::FreezeRequirements,
            PackageActionKind::FreezeRequirements,
            label,
            false,
            use_uv,
            cwd,
            Some(output_path),
            tx,
            repaint,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_streaming(
        &self,
        python_path: PathBuf,
        spec: PackageCommandSpec,
        action: PackageActionKind,
        success_summary: String,
        mutates_env: bool,
        use_uv: bool,
        cwd: PathBuf,
        capture_stdout_to_file: Option<PathBuf>,
        tx: Sender<RuntimeEvent>,
        repaint: RepaintFn,
    ) {
        self.stop();

        let uv_path = if use_uv {
            detect_uv_executable()
        } else {
            None
        };
        let (program, args) =
            build_package_command_spec(&python_path, &spec, uv_path.as_deref());
        let header = format!(
            "> {} {}",
            program.display(),
            args.iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(" ")
        );
        let _ = tx.send(RuntimeEvent::PackageLogLine {
            kind: TerminalLineKind::System,
            text: header,
        });
        repaint();

        let mut cmd = hidden_command(&program);
        cmd.args(&args)
            .current_dir(&cwd)
            .env("PYTHONUTF8", "1")
            .env("PYTHONUNBUFFERED", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .env("PIP_DISABLE_PIP_VERSION_CHECK", "1")
            .env("UV_NO_PROGRESS", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let err_msg = format!("Failed to start package command: {e}");
                let _ = tx.send(RuntimeEvent::PackageLogLine {
                    kind: TerminalLineKind::Stderr,
                    text: err_msg.clone(),
                });
                let _ = tx.send(RuntimeEvent::PackageOperationFinished(
                    PackageOperationResult {
                        action,
                        ok: false,
                        summary: err_msg,
                        mutates_env: false,
                    },
                ));
                repaint();
                return;
            }
        };

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        if let Ok(mut guard) = self.active_child.lock() {
            *guard = Some(child);
        }

        let active_slot = Arc::clone(&self.active_child);
        let _ = thread::Builder::new()
            .name("ide-pkg-runner".to_owned())
            .spawn(move || {
                let capture_mode = capture_stdout_to_file.is_some();
                let captured_lines = Arc::new(Mutex::new(Vec::<String>::new()));

                let out_handle = stdout.map(|pipe| {
                    let tx = tx.clone();
                    let repaint = Arc::clone(&repaint);
                    let captured = Arc::clone(&captured_lines);
                    thread::spawn(move || {
                        let reader = BufReader::new(pipe);
                        for line in reader.lines().map_while(Result::ok) {
                            if capture_mode {
                                if let Ok(mut buf) = captured.lock() {
                                    buf.push(line);
                                }
                            } else {
                                let _ = tx.send(RuntimeEvent::PackageLogLine {
                                    kind: TerminalLineKind::Stdout,
                                    text: line,
                                });
                                repaint();
                            }
                        }
                    })
                });

                let err_handle = stderr.map(|pipe| {
                    let tx = tx.clone();
                    let repaint = Arc::clone(&repaint);
                    thread::spawn(move || {
                        let reader = BufReader::new(pipe);
                        for line in reader.lines().map_while(Result::ok) {
                            let _ = tx.send(RuntimeEvent::PackageLogLine {
                                kind: TerminalLineKind::Stderr,
                                text: line,
                            });
                            repaint();
                        }
                    })
                });

                let status = loop {
                    let done = {
                        let mut guard = match active_slot.lock() {
                            Ok(g) => g,
                            Err(poisoned) => poisoned.into_inner(),
                        };
                        match guard.as_mut() {
                            Some(child) => match child.try_wait() {
                                Ok(Some(st)) => {
                                    *guard = None;
                                    Some(Some(st))
                                }
                                Ok(None) => None,
                                Err(_) => {
                                    *guard = None;
                                    Some(None)
                                }
                            },
                            None => Some(None),
                        }
                    };
                    if let Some(res) = done {
                        break res;
                    }
                    thread::sleep(std::time::Duration::from_millis(40));
                };

                if let Some(h) = out_handle {
                    let _ = h.join();
                }
                if let Some(h) = err_handle {
                    let _ = h.join();
                }

                let mut ok = status.is_some_and(|st| st.success());
                let mut summary = if ok {
                    success_summary
                } else {
                    match status.and_then(|s| s.code()) {
                        Some(code) => format!("Package operation failed (exit code {code})."),
                        None => "Package operation stopped.".to_owned(),
                    }
                };

                if ok {
                    if let Some(out_path) = capture_stdout_to_file {
                        let content = captured_lines
                            .lock()
                            .map(|lines| {
                                if lines.is_empty() {
                                    String::new()
                                } else {
                                    let mut s = lines.join("\n");
                                    s.push('\n');
                                    s
                                }
                            })
                            .unwrap_or_default();
                        if let Err(err) = write_text_atomic(&out_path, &content) {
                            ok = false;
                            summary = format!("Failed to write '{}': {err}", out_path.display());
                        } else {
                            let _ = tx.send(RuntimeEvent::PackageLogLine {
                                kind: TerminalLineKind::System,
                                text: format!("Wrote {}", out_path.display()),
                            });
                        }
                    }
                }

                let _ = tx.send(RuntimeEvent::PackageOperationFinished(
                    PackageOperationResult {
                        action,
                        ok,
                        summary,
                        mutates_env: ok && mutates_env,
                    },
                ));
                repaint();
            });
    }
}

fn write_text_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("requirements.txt");
    let tmp_path = parent.join(format!(".{file_name}.{}.tmp", std::process::id()));
    fs::write(&tmp_path, content.as_bytes())?;
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::discover_interpreters;

    #[test]
    fn parses_package_specs_and_rejects_flag_injection() {
        assert_eq!(parse_package_specs("requests").unwrap(), vec!["requests"]);
        assert_eq!(
            parse_package_specs("requests, django>=5.0  uvicorn[standard]>=0.30").unwrap(),
            vec!["requests", "django>=5.0", "uvicorn[standard]>=0.30"]
        );
        assert!(parse_package_specs("").is_err());
        assert!(parse_package_specs("  ,  ").is_err());
        assert!(parse_package_specs("-r requirements.txt").is_err());
        assert!(parse_package_specs("requests --index-url http://bad").is_err());
        assert!(parse_package_specs("requests\n--bad").is_err());
    }

    #[test]
    fn parses_installed_and_outdated_json_cleanly() {
        let installed_json = r#"[
            {"name": "Requests", "version": "2.32.3", "summary": "Python HTTP", "editable": false},
            {"name": "my_pkg", "version": "0.1.0", "summary": "Local", "editable": true},
            {"name": "my-pkg", "version": "0.1.0", "summary": "Dup", "editable": false}
        ]"#;
        let pkgs = parse_installed_packages_json(installed_json).unwrap();
        assert_eq!(pkgs.len(), 2);
        assert_eq!(pkgs[0].name, "my_pkg");
        assert!(pkgs[0].is_editable);
        assert_eq!(pkgs[1].name, "Requests");
        assert_eq!(pkgs[1].version, "2.32.3");

        let outdated_json = r#"[
            {"name": "requests", "version": "2.32.3", "latest_version": "2.33.0"},
            {"name": "my_pkg", "version": "0.1.0", "latest_version": "0.2.0"}
        ]"#;
        let map = parse_outdated_packages_json(outdated_json).unwrap();
        assert_eq!(map.get("requests").map(String::as_str), Some("2.33.0"));
        assert_eq!(map.get("my-pkg").map(String::as_str), Some("0.2.0"));
    }

    #[test]
    fn builds_uv_and_pip_commands_for_all_operations() {
        let py = Path::new("/ws/.venv/bin/python");
        let uv = Path::new("/usr/bin/uv");

        let (prog, args) = build_package_command_spec(
            py,
            &PackageCommandSpec::Install {
                specs: vec!["django>=5.0".to_owned()],
                upgrade: true,
            },
            Some(uv),
        );
        assert_eq!(prog, PathBuf::from(uv));
        assert_eq!(
            args,
            vec!["pip", "install", "--python", "/ws/.venv/bin/python", "--upgrade", "django>=5.0"]
                .into_iter()
                .map(OsString::from)
                .collect::<Vec<_>>()
        );

        let (prog, args) = build_package_command_spec(
            py,
            &PackageCommandSpec::Uninstall {
                packages: vec!["requests".to_owned()],
            },
            None,
        );
        assert_eq!(prog, PathBuf::from(py));
        assert_eq!(
            args,
            vec!["-m", "pip", "uninstall", "-y", "requests"]
                .into_iter()
                .map(OsString::from)
                .collect::<Vec<_>>()
        );

        let (_, req_args) = build_package_command_spec(
            py,
            &PackageCommandSpec::InstallRequirements {
                req_file: PathBuf::from("/ws/requirements.txt"),
            },
            Some(uv),
        );
        assert_eq!(
            req_args,
            vec!["pip", "install", "--python", "/ws/.venv/bin/python", "-r", "/ws/requirements.txt"]
                .into_iter()
                .map(OsString::from)
                .collect::<Vec<_>>()
        );

        let (_, freeze_args) =
            build_package_command_spec(py, &PackageCommandSpec::FreezeRequirements, None);
        assert_eq!(
            freeze_args,
            vec!["-m", "pip", "freeze"]
                .into_iter()
                .map(OsString::from)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn live_smoke_lists_installed_packages_when_python_exists() {
        let interpreters = discover_interpreters(Path::new("."));
        let Some(py) = interpreters.first() else {
            return;
        };
        let pkgs = list_installed_packages(&py.path).expect("list installed packages via stdlib");
        // Any real Python installation reports a valid list without panicking.
        assert!(pkgs.iter().all(|p| !p.name.is_empty()));
    }
}
