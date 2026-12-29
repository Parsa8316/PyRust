mod engine;
mod replace;
mod types;
mod worker;

pub use engine::{search_workspace, MAX_FILES, MAX_FILE_BYTES, MAX_MATCHES};
pub use replace::{replace_files_on_disk, replace_in_text, replace_single_range};
pub use types::{FileSearchResults, ReplaceReport, SearchMatch, SearchOptions, SearchSummary};
pub use worker::{RepaintFn, SearchCommand, SearchEvent, SearchWorker};

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicU64;
    use std::sync::Arc;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "pyrust_search_{label}_{}_{nonce}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp dir");
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn run_search(
        workspace: &PathBuf,
        opts: SearchOptions,
        overlay: HashMap<PathBuf, String>,
    ) -> SearchSummary {
        let req = Arc::new(AtomicU64::new(1));
        search_workspace(1, workspace, &opts, &overlay, req)
    }

    #[test]
    fn literal_case_word_and_regex_search_work() {
        let tmp = TempDir::new("modes");
        fs::write(
            tmp.path.join("app.py"),
            "alpha = 1\nAlpha = 2\nalphabet = 3\nuser_id_42 = 'ok'\n",
        )
        .unwrap();

        let ci = run_search(
            &tmp.path,
            SearchOptions {
                query: "alpha".to_owned(),
                ..Default::default()
            },
            HashMap::new(),
        );
        assert_eq!(ci.total_matches, 3);
        assert_eq!(ci.total_files, 1);

        let cs = run_search(
            &tmp.path,
            SearchOptions {
                query: "alpha".to_owned(),
                case_sensitive: true,
                ..Default::default()
            },
            HashMap::new(),
        );
        assert_eq!(cs.total_matches, 2);

        let ww = run_search(
            &tmp.path,
            SearchOptions {
                query: "alpha".to_owned(),
                case_sensitive: true,
                whole_word: true,
                ..Default::default()
            },
            HashMap::new(),
        );
        assert_eq!(ww.total_matches, 1);
        assert_eq!(ww.files[0].matches[0].line, 0);

        let rx = run_search(
            &tmp.path,
            SearchOptions {
                query: r"user_id_(\d+)".to_owned(),
                use_regex: true,
                ..Default::default()
            },
            HashMap::new(),
        );
        assert_eq!(rx.total_matches, 1);
        assert_eq!(rx.files[0].matches[0].line, 3);
    }

    #[test]
    fn respects_gitignore_venvs_binaries_and_globs() {
        let tmp = TempDir::new("filters");
        fs::create_dir_all(tmp.path.join(".git")).unwrap();
        fs::write(tmp.path.join(".gitignore"), "ignored_dir/\n").unwrap();
        fs::create_dir_all(tmp.path.join("ignored_dir")).unwrap();
        fs::write(tmp.path.join("ignored_dir/skip.py"), "needle\n").unwrap();

        fs::create_dir_all(tmp.path.join(".venv")).unwrap();
        fs::write(tmp.path.join(".venv/lib.py"), "needle\n").unwrap();

        fs::create_dir_all(tmp.path.join("custom_env")).unwrap();
        fs::write(tmp.path.join("custom_env/pyvenv.cfg"), "home = /usr/bin\n").unwrap();
        fs::write(tmp.path.join("custom_env/mod.py"), "needle\n").unwrap();

        fs::write(tmp.path.join("model.pt"), b"needle\0binary").unwrap();
        fs::write(tmp.path.join("blob.txt"), b"needle\0bytes").unwrap();
        fs::create_dir_all(tmp.path.join("tests")).unwrap();
        fs::write(tmp.path.join("tests/test_a.py"), "needle\n").unwrap();
        fs::write(tmp.path.join("main.py"), "needle\n").unwrap();
        fs::write(tmp.path.join("notes.md"), "needle\n").unwrap();

        let default_res = run_search(
            &tmp.path,
            SearchOptions {
                query: "needle".to_owned(),
                ..Default::default()
            },
            HashMap::new(),
        );
        let rels: Vec<&str> = default_res
            .files
            .iter()
            .map(|f| f.rel_path.as_str())
            .collect();
        assert_eq!(rels, vec!["main.py", "notes.md", "tests/test_a.py"]);

        let glob_res = run_search(
            &tmp.path,
            SearchOptions {
                query: "needle".to_owned(),
                include_glob: "*.py".to_owned(),
                exclude_glob: "tests/*".to_owned(),
                ..Default::default()
            },
            HashMap::new(),
        );
        let glob_rels: Vec<&str> = glob_res.files.iter().map(|f| f.rel_path.as_str()).collect();
        assert_eq!(glob_rels, vec!["main.py"]);
    }

    #[test]
    fn searches_open_buffer_overlay_and_reports_invalid_regex() {
        let tmp = TempDir::new("overlay");
        let file = tmp.path.join("live.py");
        fs::write(&file, "old_token = 1\n").unwrap();

        let mut overlay = HashMap::new();
        overlay.insert(file.clone(), "new_token = 2\n".to_owned());

        let old_res = run_search(
            &tmp.path,
            SearchOptions {
                query: "old_token".to_owned(),
                ..Default::default()
            },
            overlay.clone(),
        );
        assert_eq!(old_res.total_matches, 0);

        let new_res = run_search(
            &tmp.path,
            SearchOptions {
                query: "new_token".to_owned(),
                ..Default::default()
            },
            overlay,
        );
        assert_eq!(new_res.total_matches, 1);

        let bad_rx = run_search(
            &tmp.path,
            SearchOptions {
                query: "([unclosed".to_owned(),
                use_regex: true,
                ..Default::default()
            },
            HashMap::new(),
        );
        assert!(bad_rx.error.is_some());
        assert_eq!(bad_rx.total_matches, 0);
    }

    #[test]
    fn single_range_and_disk_replace_support_regex_captures_and_skip_open() {
        let tmp = TempDir::new("replace");
        let closed = tmp.path.join("a.py");
        let open = tmp.path.join("b.py");
        fs::write(&closed, "fn_alpha = 1\nfn_beta = 2\n").unwrap();
        fs::write(&open, "fn_gamma = 3\n").unwrap();

        let rx_opts = SearchOptions {
            query: r"fn_(\w+)".to_owned(),
            use_regex: true,
            ..Default::default()
        };

        let single = replace_single_range("fn_alpha = 1", (0, 8), &rx_opts, "new_$1")
            .expect("single regex replace");
        assert_eq!(single, "new_alpha = 1");

        let mut skip = HashSet::new();
        skip.insert(open.clone());
        let report = replace_files_on_disk(&[closed.clone(), open.clone()], &rx_opts, "m_$1", &skip);
        assert_eq!(report.files_changed, 1);
        assert_eq!(report.replacements, 2);
        assert!(report.errors.is_empty());
        assert_eq!(fs::read_to_string(&closed).unwrap(), "m_alpha = 1\nm_beta = 2\n");
        assert_eq!(fs::read_to_string(&open).unwrap(), "fn_gamma = 3\n");

        let literal_opts = SearchOptions {
            query: "m_alpha".to_owned(),
            use_regex: false,
            ..Default::default()
        };
        let (lit_out, lit_count) = replace_in_text("m_alpha = 1", &literal_opts, "$1_lit").unwrap();
        assert_eq!(lit_count, 1);
        assert_eq!(lit_out, "$1_lit = 1");
    }
}
