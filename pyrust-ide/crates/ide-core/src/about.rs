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
