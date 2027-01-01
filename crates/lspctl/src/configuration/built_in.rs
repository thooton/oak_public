//! The language servers that work without any configuration, and how the
//! folder of a project is found for them (Oak's).
//!
//! They are the lowest layer: a user's or project's file can change any field
//! of them by name, and its routes come before theirs. Nothing of a project
//! chooses what is run here, so they need no Trust.

use std::{
    env,
    path::{Path, PathBuf},
};

pub(crate) struct BuiltIn {
    pub(crate) name: &'static str,
    pub(crate) executable: &'static str,
    pub(crate) args: &'static [&'static str],
    /// (language ID, extensions)
    pub(crate) routes: &'static [(&'static str, &'static [&'static str])],
    /// Files that mark the folder of a project.
    roots: &'static [&'static str],
    /// How to get it, for when it isn't installed.
    pub(crate) install: &'static str,
}

pub(crate) const SERVERS: &[BuiltIn] = &[
    BuiltIn {
        name: "rust-analyzer",
        executable: "rust-analyzer",
        args: &[],
        routes: &[("rust", &[".rs"])],
        roots: &["Cargo.toml", "rust-project.json"],
        install: "rustup component add rust-analyzer",
    },
    BuiltIn {
        name: "gopls",
        executable: "gopls",
        args: &[],
        routes: &[("go", &[".go"])],
        roots: &["go.work", "go.mod"],
        install: "go install golang.org/x/tools/gopls@latest",
    },
    BuiltIn {
        name: "pyright",
        executable: "pyright-langserver",
        args: &["--stdio"],
        routes: &[("python", &[".py", ".pyi"])],
        roots: &[
            "pyrightconfig.json",
            "pyproject.toml",
            "setup.py",
            "setup.cfg",
            "requirements.txt",
        ],
        install: "npm install -g pyright",
    },
    BuiltIn {
        name: "clangd",
        executable: "clangd",
        args: &[],
        routes: &[
            ("c", &[".c"]),
            (
                "cpp",
                &[".cc", ".cpp", ".cxx", ".h", ".hh", ".hpp", ".hxx"],
            ),
        ],
        roots: &["compile_commands.json", "compile_flags.txt", ".clangd"],
        install: "install LLVM",
    },
    BuiltIn {
        name: "typescript",
        executable: "typescript-language-server",
        args: &["--stdio"],
        routes: &[
            ("typescript", &[".ts", ".mts", ".cts"]),
            ("typescriptreact", &[".tsx"]),
            ("javascript", &[".js", ".mjs", ".cjs"]),
            ("javascriptreact", &[".jsx"]),
        ],
        roots: &["tsconfig.json", "jsconfig.json", "package.json"],
        install: "npm install -g typescript-language-server typescript",
    },
];

pub(crate) fn named(name: &str) -> Option<&'static BuiltIn> {
    SERVERS.iter().find(|server| server.name == name)
}

/// Every extension they take, for a message.
pub(crate) fn extensions() -> String {
    SERVERS
        .iter()
        .flat_map(|server| server.routes)
        .flat_map(|(_, extensions)| extensions.iter().copied())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Files besides sources whose change a server of a project must hear of.
pub(crate) fn is_project_file(name: &str) -> bool {
    SERVERS.iter().any(|server| server.roots.contains(&name))
        || matches!(name, "Cargo.lock" | "go.sum" | "go.work.sum")
}

/// The one server whose project `folder` is.
pub(crate) fn of_folder(folder: &Path) -> Option<&'static BuiltIn> {
    let mut found = SERVERS.iter().filter(|server| is_root(folder, server.roots));
    found.next().filter(|_| found.next().is_none())
}

/// The folder of the project `file` (canonical) is in: by its language's
/// project files, else its Git repository.
pub(crate) fn project_of_file(file: &Path) -> Option<PathBuf> {
    let name = file.file_name()?.to_string_lossy().to_ascii_lowercase();
    let server = SERVERS.iter().find(|server| {
        server
            .routes
            .iter()
            .any(|(_, extensions)| extensions.iter().any(|extension| name.ends_with(extension)))
    });
    let above = || below_home(file.parent().unwrap_or(file));
    server
        .and_then(|server| {
            let nearest = above().find(|folder| is_root(folder, server.roots))?;
            let whole = match server.name {
                // A member of a workspace is loaded as part of it.
                "rust-analyzer" => above().find(|folder| {
                    std::fs::read_to_string(folder.join("Cargo.toml"))
                        .is_ok_and(|text| text.lines().any(|line| line.starts_with("[workspace")))
                }),
                "gopls" => above().find(|folder| folder.join("go.work").is_file()),
                _ => None,
            };
            Some(whole.unwrap_or(nearest))
        })
        .or_else(|| above().find(|folder| folder.join(".git").exists()))
        .map(Path::to_path_buf)
}

/// The project `folder` (canonical) is in, of any language.
pub(crate) fn project_of_folder(folder: &Path) -> Option<PathBuf> {
    below_home(folder)
        .find(|folder| SERVERS.iter().any(|server| is_root(folder, server.roots)))
        .or_else(|| below_home(folder).find(|folder| folder.join(".git").exists()))
        .map(Path::to_path_buf)
}

fn is_root(folder: &Path, roots: &[&str]) -> bool {
    roots.iter().any(|root| folder.join(root).is_file())
}

/// `folder` and those above it, up to the user's own folder: a stray
/// package.json there doesn't make a project of everything they have.
fn below_home(folder: &Path) -> impl Iterator<Item = &Path> {
    let home = env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .and_then(|home| dunce::canonicalize(home).ok());
    folder
        .ancestors()
        .take_while(move |folder| home.as_deref() != Some(*folder))
}
