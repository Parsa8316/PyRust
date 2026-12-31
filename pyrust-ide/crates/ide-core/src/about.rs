//! Centralized application metadata, author credits, and GitHub links.
//! `PROJECT_GITHUB_URL` matches `git remote get-url origin` (`https://github.com/Parsa8316/PyRust.git`).

pub const APP_NAME: &str = "PyRust IDE";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

pub const AUTHOR_NAME: &str = "Parsa Ashrafi";
pub const AUTHOR_GITHUB_HANDLE: &str = "Parsa8316";
pub const AUTHOR_GITHUB_URL: &str = "https://github.com/Parsa8316";

pub const PROJECT_GITHUB_URL: &str = "https://github.com/Parsa8316/PyRust";
pub const GITHUB_RELEASES_API_URL: &str =
    "https://api.github.com/repos/Parsa8316/PyRust/releases/latest";

// Third-party inspiration credit (clean-room native Rust implementation).
pub const COPY4AI_NAME: &str = "Copy for AI (Copy4AI)";
pub const COPY4AI_AUTHOR: &str = "Leon Kohli";
pub const COPY4AI_URL: &str = "https://github.com/LeonKohli/copy4ai";
pub const COPY4AI_LICENSE_SUMMARY: &str = "GNU GPL v3.0 (MIT up to v2.0.0)";

// Optional external LSP integration credit.
pub const PYREFLY_NAME: &str = "Pyrefly";
pub const PYREFLY_AUTHOR: &str = "Meta Platforms, Inc. and affiliates";
pub const PYREFLY_URL: &str = "https://pyrefly.org/";
pub const PYREFLY_REPO_URL: &str = "https://github.com/facebook/pyrefly";
pub const PYREFLY_LICENSE_SUMMARY: &str = "MIT License";
