//! The shell of GodShell: its own language and commands, no other shell underneath.

pub mod builtins;
pub mod extra;
pub mod install;
pub mod linux;
pub mod more;
pub mod parse;
pub mod pty;
pub mod run;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use parse::{Piece, Word};

/// What a shell carries from one command to the next.
#[derive(Clone, Debug)]
pub struct State {
    pub cwd: PathBuf,
    pub vars: BTreeMap<String, String>,
    /// Exit status of the last command, `$?`.
    pub status: i32,
    pub history: Vec<String>,
    /// Folders `pushd` left behind, the last one first to come back with `popd`.
    pub dir_stack: Vec<PathBuf>,
    /// Names typed instead of a command, with the words they stand for.
    pub aliases: BTreeMap<String, String>,
    /// Width of the output, in characters, for `ls` to lay out its columns.
    pub columns: usize,
}

impl State {
    pub fn new() -> Self {
        Self {
            cwd: home().unwrap_or_else(|| PathBuf::from(".")),
            vars: std::env::vars().collect(),
            status: 0,
            history: Vec::new(),
            dir_stack: Vec::new(),
            aliases: BTreeMap::new(),
            columns: 100,
        }
    }

    /// The value of a variable; Windows names ignore case (`Path` is `PATH`).
    pub fn var(&self, name: &str) -> Option<&str> {
        self.vars.get(name).map(String::as_str).or_else(|| {
            cfg!(windows)
                .then(|| {
                    self.vars
                        .iter()
                        .find(|(key, _)| key.eq_ignore_ascii_case(name))
                })
                .flatten()
                .map(|(_, value)| value.as_str())
        })
    }

    /// The key a variable is stored under, keeping the case it already has on Windows.
    pub fn var_key(&self, name: &str) -> String {
        if cfg!(windows)
            && let Some(key) = self.vars.keys().find(|key| key.eq_ignore_ascii_case(name))
        {
            return key.clone();
        }
        name.to_owned()
    }

    /// `path` as typed, made absolute from the current folder.
    pub fn resolve(&self, path: &str) -> PathBuf {
        let path = Path::new(path);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.cwd.join(path)
        }
    }

    /// The words of `word` once variables, `~` and wildcards are filled in.
    pub fn expand(&self, word: &Word) -> Vec<String> {
        let mut text = String::new();
        let mut glob = false;
        for piece in word {
            match piece {
                Piece::Text { text: part, quoted } => {
                    glob |= !quoted && part.contains(['*', '?']);
                    text.push_str(part);
                }
                Piece::Var(name) if name == "?" => text.push_str(&self.status.to_string()),
                Piece::Var(name) => text.push_str(self.var(name).unwrap_or_default()),
                Piece::Tilde => text.push_str(&home().unwrap_or_default().to_string_lossy()),
            }
        }
        if glob {
            let matches = self.glob(&text);
            if !matches.is_empty() {
                return matches;
            }
        }
        vec![text]
    }

    /// Files matching `pattern`, wildcards in its last part only.
    // shortcut: no wildcards in folder names (`src/*/mod.rs`); add a walk if it is missed.
    fn glob(&self, pattern: &str) -> Vec<String> {
        let split = pattern.rfind(['/', '\\']).map_or(0, |at| at + 1);
        let (folder, name) = pattern.split_at(split);
        if folder.contains(['*', '?']) {
            return Vec::new();
        }
        let look = self.resolve(if folder.is_empty() { "." } else { folder });
        let Ok(entries) = std::fs::read_dir(look) else {
            return Vec::new();
        };
        let mut found: Vec<String> = entries
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|file| {
                (name.starts_with('.') || !file.starts_with('.')) && wildcard(name, file)
            })
            .map(|file| format!("{folder}{file}"))
            .collect();
        found.sort();
        found
    }

    /// Where the program `name` lives, searched in `PATH` as the system would.
    pub fn find_program(&self, name: &str) -> Option<PathBuf> {
        let extensions = extensions(self);
        let candidates = |base: PathBuf| {
            let mut paths = vec![base.clone()];
            paths.extend(extensions.iter().map(|ext| {
                let mut path = base.clone().into_os_string();
                path.push(ext);
                PathBuf::from(path)
            }));
            paths
        };
        if name.contains(['/', '\\']) {
            return candidates(self.resolve(name))
                .into_iter()
                .find(|path| path.is_file());
        }
        std::env::split_paths(self.var("PATH").unwrap_or_default())
            .flat_map(|folder| candidates(folder.join(name)))
            // Windows only runs files with a program ending.
            .find(|path| path.is_file() && (cfg!(not(windows)) || path.extension().is_some()))
            .or_else(|| installed_program(name, &extensions))
    }
}

/// Git and editors can be installed before the running shell sees an updated PATH.
#[cfg(windows)]
fn installed_program(name: &str, extensions: &[String]) -> Option<PathBuf> {
    windows_program(name, extensions, windows_program_folders())
}

#[cfg(windows)]
fn windows_program(
    name: &str,
    extensions: &[String],
    program_folders: impl IntoIterator<Item = PathBuf>,
) -> Option<PathBuf> {
    // `vi` is the same editor under another name; Git only ships `vim.exe`.
    let lower = name.to_ascii_lowercase();
    if lower == "git" {
        return program_folders
            .into_iter()
            .map(|folder| folder.join("Git").join("cmd").join("git.exe"))
            .find(|path| path.is_file());
    }
    let names: &[&str] = match lower.as_str() {
        "vim" | "vi" => &["vim"],
        "nvim" => &["nvim"],
        _ => return None,
    };
    let mut folders: Vec<PathBuf> = Vec::new();
    fn add(folders: &mut Vec<PathBuf>, folder: Option<PathBuf>) {
        if let Some(folder) = folder {
            folders.push(folder);
        }
    }
    for programs in program_folders {
        add(
            &mut folders,
            Some(programs.join("Git").join("usr").join("bin")),
        );
        add(&mut folders, Some(programs.join("Git").join("bin")));
        add(&mut folders, Some(programs.join("Neovim").join("bin")));
        // Recent Vim installers put vim.exe directly in the installation directory.
        add(&mut folders, Some(programs.join("Vim")));
        add(&mut folders, Some(programs.join("Vim").join("vim91")));
        add(&mut folders, Some(programs.join("Vim").join("vim90")));
        // Any other Vim version folder.
        if let Ok(entries) = std::fs::read_dir(programs.join("Vim")) {
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    folders.push(entry.path());
                }
            }
        }
    }
    add(
        &mut folders,
        std::env::var_os("LOCALAPPDATA").map(|dir| {
            PathBuf::from(dir)
                .join("Programs")
                .join("Neovim")
                .join("bin")
        }),
    );
    add(
        &mut folders,
        std::env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("nvim").join("bin")),
    );
    add(
        &mut folders,
        std::env::var_os("USERPROFILE").map(|dir| PathBuf::from(dir).join("scoop").join("shims")),
    );
    add(
        &mut folders,
        std::env::var_os("ProgramData")
            .map(|dir| PathBuf::from(dir).join("chocolatey").join("bin")),
    );
    add(&mut folders, Some(PathBuf::from("C:\\msys64\\usr\\bin")));
    for folder in folders {
        for name in names {
            for extension in std::iter::once("").chain(extensions.iter().map(String::as_str)) {
                let path = folder.join(format!("{name}{extension}"));
                if path.is_file() {
                    return Some(path);
                }
            }
        }
    }
    None
}

#[cfg(not(windows))]
fn installed_program(_: &str, _: &[String]) -> Option<PathBuf> {
    None
}

#[cfg(windows)]
fn windows_program_folders() -> impl Iterator<Item = PathBuf> {
    ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"]
        .into_iter()
        .filter_map(|key| std::env::var_os(key).map(PathBuf::from))
        .chain(std::env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("Programs")))
}

#[cfg(all(test, windows))]
#[test]
fn finds_vim_at_the_installation_root() {
    let root = std::env::temp_dir().join(format!("godshell-vim-{}", std::process::id()));
    let vim = root.join("Vim").join("vim.exe");
    std::fs::create_dir_all(vim.parent().unwrap()).unwrap();
    std::fs::write(&vim, []).unwrap();
    let found = windows_program("vim", &[".exe".into()], [root.clone()]);
    std::fs::remove_file(&vim).unwrap();
    std::fs::remove_dir(vim.parent().unwrap()).unwrap();
    std::fs::remove_dir(&root).unwrap();
    assert_eq!(found, Some(vim));
}

/// Endings Windows tries after a program name (`git` is `git.exe`); none elsewhere.
fn extensions(state: &State) -> Vec<String> {
    if !cfg!(windows) {
        return Vec::new();
    }
    state
        .var("PATHEXT")
        .unwrap_or(".COM;.EXE;.BAT;.CMD")
        .split(';')
        .filter(|ext| !ext.is_empty())
        .map(str::to_lowercase)
        .collect()
}

pub fn home() -> Option<PathBuf> {
    std::env::home_dir()
}

/// Does `name` match `pattern`, where `*` is any run of characters and `?` one character.
pub fn wildcard(pattern: &str, name: &str) -> bool {
    let fold = |text: &str| -> Vec<char> {
        if cfg!(windows) {
            text.to_lowercase().chars().collect()
        } else {
            text.chars().collect()
        }
    };
    let (pattern, name) = (fold(pattern), fold(name));
    // Two cursors; on a mismatch, go back to the last `*` and let it take one more character.
    let (mut p, mut n, mut star, mut mark) = (0, 0, None, 0);
    while n < name.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == name[n]) {
            p += 1;
            n += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            mark = n;
            p += 1;
        } else if let Some(at) = star {
            p = at + 1;
            mark += 1;
            n = mark;
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|character| *character == '*')
}

/// Drop the `\\?\` prefix that canonical paths get on Windows.
pub fn clean(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|text| text.strip_prefix(r"\\?\")) {
        Some(stripped) if !stripped.starts_with("UNC") => PathBuf::from(stripped),
        _ => path,
    }
}

/// The git branch checked out around `folder`, read from `.git/HEAD`.
pub fn git_branch(folder: &Path) -> Option<String> {
    let root = folder.ancestors().find(|dir| dir.join(".git").exists())?;
    let head = std::fs::read_to_string(root.join(".git").join("HEAD")).ok()?;
    let head = head.trim();
    Some(match head.strip_prefix("ref: refs/heads/") {
        Some(branch) => branch.to_owned(),
        None => head.chars().take(7).collect(),
    })
}

/// The result of pressing Tab: the new line, and the choices when there is more than one.
pub struct Completion {
    pub line: String,
    pub choices: Vec<String>,
}

/// Complete the last word of `line`: a command name first, file names after.
pub fn complete(line: &str, state: &State) -> Completion {
    let start = line
        .rfind([' ', '|', ';', '&', '>', '<', '"'])
        .map_or(0, |at| at + 1);
    let (head, word) = line.split_at(start);
    let before = head.trim_end_matches([' ', '"']);
    let first = before.is_empty() || before.ends_with(['|', ';', '&']);
    let mut choices = if first && !word.contains(['/', '\\']) {
        commands(word, state)
    } else {
        files(word, state)
    };
    choices.sort();
    choices.dedup();
    match choices.len() {
        0 => Completion {
            line: line.to_owned(),
            choices: Vec::new(),
        },
        1 => {
            let choice = &choices[0];
            let ending = if choice.ends_with(['/', '\\']) {
                ""
            } else {
                " "
            };
            let choice = if choice.contains(' ') && !head.ends_with('"') {
                format!("\"{choice}\"")
            } else {
                choice.clone()
            };
            Completion {
                line: format!("{head}{choice}{ending}"),
                choices: Vec::new(),
            }
        }
        _ => {
            let common = common_prefix(&choices);
            let word = if common.len() > word.len() {
                common.as_str()
            } else {
                word
            };
            let shown = choices
                .iter()
                .map(|choice| {
                    // Only the last part, a folder keeping its separator.
                    let path = choice.trim_end_matches(['/', '\\']);
                    let start = path.rfind(['/', '\\']).map_or(0, |at| at + 1);
                    choice[start..].to_owned()
                })
                .collect();
            Completion {
                line: format!("{head}{word}"),
                choices: shown,
            }
        }
    }
}

fn starts_with(text: &str, prefix: &str) -> bool {
    if cfg!(windows) {
        text.to_lowercase().starts_with(&prefix.to_lowercase())
    } else {
        text.starts_with(prefix)
    }
}

fn common_prefix(choices: &[String]) -> String {
    let mut common: Vec<char> = choices[0].chars().collect();
    for choice in &choices[1..] {
        let same = common
            .iter()
            .zip(choice.chars())
            .take_while(|(a, b)| {
                if cfg!(windows) {
                    a.eq_ignore_ascii_case(b)
                } else {
                    **a == *b
                }
            })
            .count();
        common.truncate(same);
    }
    common.into_iter().collect()
}

/// Commands starting with `prefix`: the built-in ones, then the programs on `PATH`.
fn commands(prefix: &str, state: &State) -> Vec<String> {
    let mut found: Vec<String> = builtins::all()
        .filter(|(name, _)| starts_with(name, prefix))
        .map(|(name, _)| (*name).to_owned())
        .collect();
    found.extend(
        state
            .aliases
            .keys()
            .filter(|name| starts_with(name, prefix))
            .cloned(),
    );
    // Vim may come from outside PATH (Git for Windows); offer it all the same.
    for name in ["nvim", "vi", "vim"] {
        if starts_with(name, prefix) && state.find_program(name).is_some() {
            found.push(name.to_owned());
        }
    }
    found.extend(
        programs(state)
            .iter()
            .filter(|name| starts_with(name, prefix))
            .cloned(),
    );
    found
}

/// How long the list of programs on `PATH` is trusted before it is read again.
const PROGRAMS_FRESH: std::time::Duration = std::time::Duration::from_secs(30);

struct Programs {
    path: String,
    read: std::time::Instant,
    names: std::sync::Arc<Vec<String>>,
}

static PROGRAMS: std::sync::Mutex<Option<Programs>> = std::sync::Mutex::new(None);

/// The programs on `PATH`, read once and kept a while: reading every folder is slow on Windows.
fn programs(state: &State) -> std::sync::Arc<Vec<String>> {
    let path = state.var("PATH").unwrap_or_default().to_owned();
    let Ok(mut cache) = PROGRAMS.lock() else {
        return std::sync::Arc::new(read_programs(&path, state));
    };
    if let Some(cached) = cache.as_ref()
        && cached.path == path
        && cached.read.elapsed() < PROGRAMS_FRESH
    {
        return cached.names.clone();
    }
    let names = std::sync::Arc::new(read_programs(&path, state));
    *cache = Some(Programs {
        path,
        read: std::time::Instant::now(),
        names: names.clone(),
    });
    names
}

fn read_programs(path: &str, state: &State) -> Vec<String> {
    let extensions = extensions(state);
    let mut names = Vec::new();
    for folder in std::env::split_paths(path) {
        let Ok(entries) = std::fs::read_dir(folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            let name = if cfg!(windows) {
                let lower = file.to_lowercase();
                let Some(ext) = extensions.iter().find(|ext| lower.ends_with(ext.as_str())) else {
                    continue;
                };
                file[..file.len() - ext.len()].to_owned()
            } else {
                file
            };
            names.push(name);
        }
    }
    names.sort();
    names.dedup();
    names
}

/// Files and folders starting with `prefix`; folders end with a separator.
fn files(prefix: &str, state: &State) -> Vec<String> {
    let split = prefix.rfind(['/', '\\']).map_or(0, |at| at + 1);
    let (folder, name) = prefix.split_at(split);
    let look = match folder.strip_prefix('~') {
        Some(rest) => home()
            .unwrap_or_default()
            .join(rest.trim_start_matches(['/', '\\'])),
        None => state.resolve(if folder.is_empty() { "." } else { folder }),
    };
    let separator = if cfg!(windows) && !folder.contains('/') {
        "\\"
    } else {
        "/"
    };
    let Ok(entries) = std::fs::read_dir(look) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let file = entry.file_name().to_string_lossy().into_owned();
            let shown =
                (name.starts_with('.') || !file.starts_with('.')) && starts_with(&file, name);
            let dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            shown.then(|| format!("{folder}{file}{}", if dir { separator } else { "" }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards() {
        assert!(wildcard("*.rs", "main.rs"));
        assert!(wildcard("m?in.*", "main.rs"));
        assert!(wildcard("*", "anything"));
        assert!(!wildcard("*.rs", "main.rc"));
        assert!(wildcard("a*b*c", "aXXbYYc"));
        assert!(!wildcard("a*b*c", "aXXbYY"));
    }

    #[test]
    fn expands_variables() {
        let mut state = State::new();
        state.vars.insert("NAME".into(), "god".into());
        state.status = 3;
        let line = parse::parse("echo $NAME-$? '$NAME'").unwrap();
        let words = &line[0].1[0].words;
        assert_eq!(state.expand(&words[1]), vec!["god-3"]);
        assert_eq!(state.expand(&words[2]), vec!["$NAME"]);
    }

    #[test]
    fn prefixes() {
        let choices = vec![
            "cargo".to_owned(),
            "cargo-clippy".to_owned(),
            "carl".to_owned(),
        ];
        assert_eq!(common_prefix(&choices), "car");
    }
}
