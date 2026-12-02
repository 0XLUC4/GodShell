//! More built-ins, under their Linux names, for what Windows `cmd` has and GodShell lacked:
//! `rd` is `rmdir`, `mklink` is `ln -s`, `fc` and `comp` are `diff` and `cmp`, `ver` is `uname`,
//! `pushd` and `popd` keep their names, `timeout` is `sleep`, `tree` is `tree`...
//! They are written in Rust, so they behave the same on Windows, Linux and macOS.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::builtins::{
    Io, Outcome, civil_date, go, human_size, is_builtin, say, split_flags, styled_name, text_of,
};
use super::{State, wildcard};

/// What `help` says about each command here.
pub const COMMANDS: &[(&str, &str)] = &[
    ("basename", "basename path [suffix]  last part of a path"),
    (
        "chmod",
        "chmod [-R] mode path...  change permissions (755, +x, u-w)",
    ),
    ("cmp", "cmp file1 file2          first byte that differs"),
    (
        "cut",
        "cut -d C -f N[,M-K] [file...]  pick fields (or -c characters)",
    ),
    ("date", "date [+format]           the date and time, in UTC"),
    ("diff", "diff file1 file2         lines that differ"),
    (
        "dirname",
        "dirname path...          the folder part of a path",
    ),
    ("dirs", "dirs                     the pushd stack"),
    ("du", "du [-s -h] [path...]     size of folders"),
    ("false", "false                    do nothing, fail"),
    (
        "find",
        "find [path...] [-name p -iname p -type f|d|l -maxdepth N -mindepth N]",
    ),
    ("hostname", "hostname                 name of this computer"),
    #[cfg(windows)]
    ("kill", "kill pid...              stop programs by number"),
    (
        "less",
        "less [file...]           show files (the window scrolls)",
    ),
    ("ln", "ln [-s] target [link]    link a file or folder"),
    (
        "more",
        "more [file...]           show files (the window scrolls)",
    ),
    (
        "popd",
        "popd                     go back to the folder pushd left",
    ),
    ("printenv", "printenv [NAME...]       show variables"),
    #[cfg(windows)]
    ("ps", "ps                       list running programs"),
    (
        "pushd",
        "pushd [folder]           change folder, remembering this one",
    ),
    ("readlink", "readlink link...         where a link points"),
    ("realpath", "realpath path...         the full, real path"),
    ("rmdir", "rmdir [-p] folder...     remove empty folders"),
    ("sleep", "sleep seconds            wait (2, 0.5, 1m)"),
    ("stat", "stat path...             size, type, mode and time"),
    (
        "tee",
        "tee [-a] file...         copy the input to files too",
    ),
    (
        "tr",
        "tr [-d -s] set1 [set2]   replace or delete characters",
    ),
    ("tree", "tree [-a] [-L N] [path]  folders drawn as a tree"),
    ("true", "true                     do nothing, succeed"),
    ("type", "type name...             how a name is read"),
    ("uname", "uname [-a -s -n -r -m]   system name and kind"),
    ("whoami", "whoami                   the user name"),
];

/// Run the built-in `name`, one of `COMMANDS`.
pub fn run(name: &str, args: &[String], io: Io, state: &mut State) -> Outcome {
    match name {
        "basename" => basename(args, io),
        "chmod" => chmod(args, state),
        "cmp" => cmp(args, io, state),
        "cut" => cut(args, io, state),
        "date" => date(args, io),
        "diff" => diff(args, io, state),
        "dirname" => dirname(args, io),
        "dirs" => {
            say(io.out, &stack_line(state));
            Ok(0)
        }
        "du" => du(args, io, state),
        "false" => Ok(1),
        "find" => find(args, io, state),
        "hostname" => {
            say(io.out, &hostname());
            Ok(0)
        }
        "less" | "more" => pager(args, io, state),
        "ln" => ln(args, state),
        "popd" => popd(io, state),
        "printenv" => printenv(args, io, state),
        "pushd" => pushd(args, io, state),
        "readlink" => readlink(args, io, state),
        "realpath" => realpath(args, io, state),
        "rmdir" => rmdir(args, state),
        "sleep" => sleep(args),
        "stat" => stat(args, io, state),
        "tee" => tee(args, io, state),
        "tr" => tr(args, io),
        "tree" => tree(args, io, state),
        "true" => Ok(0),
        "type" => type_of(args, io, state),
        "uname" => uname(args, io),
        "whoami" => {
            say(io.out, &whoami(state));
            Ok(0)
        }
        #[cfg(windows)]
        "kill" => windows::kill(args, io, state),
        #[cfg(windows)]
        "ps" => windows::ps(args, io, state),
        _ => super::more::run(name, args, io, state),
    }
}

// ---------------------------------------------------------------- paths

const SEPARATORS: [char; 2] = ['/', '\\'];

/// The last part of `path`: `a/b/` is `b`.
fn last_part(path: &str) -> &str {
    let trimmed = path.trim_end_matches(SEPARATORS);
    if trimmed.is_empty() && !path.is_empty() {
        return "/";
    }
    trimmed.rsplit(SEPARATORS).next().unwrap_or(trimmed)
}

/// Everything before the last part of `path`: `a/b/` is `a`, `b` is `.`.
fn parent_of(path: &str) -> String {
    let trimmed = path.trim_end_matches(SEPARATORS);
    if trimmed.is_empty() {
        return if path.is_empty() { "." } else { "/" }.to_owned();
    }
    match trimmed.rfind(SEPARATORS) {
        None => ".".to_owned(),
        Some(at) => {
            let head = trimmed[..at].trim_end_matches(SEPARATORS);
            if head.is_empty() { "/" } else { head }.to_owned()
        }
    }
}

fn basename(args: &[String], io: Io) -> Outcome {
    let (path, suffix) = match args {
        [path] => (path, None),
        [path, suffix] => (path, Some(suffix)),
        _ => return Err("expected a path and maybe a suffix".to_owned()),
    };
    let mut part = last_part(path).to_owned();
    if let Some(suffix) = suffix
        && part != *suffix
        && let Some(stripped) = part.strip_suffix(suffix.as_str()).map(str::to_owned)
    {
        part = stripped;
    }
    say(io.out, &part);
    Ok(0)
}

fn dirname(args: &[String], io: Io) -> Outcome {
    if args.is_empty() {
        return Err("expected a path".to_owned());
    }
    for path in args {
        say(io.out, &parent_of(path));
    }
    Ok(0)
}

fn realpath(args: &[String], io: Io, state: &State) -> Outcome {
    if args.is_empty() {
        return Err("expected a path".to_owned());
    }
    for typed in args {
        let path = state
            .resolve(typed)
            .canonicalize()
            .map_err(|err| format!("{typed}: {err}"))?;
        say(io.out, &super::clean(path).to_string_lossy());
    }
    Ok(0)
}

fn readlink(args: &[String], io: Io, state: &State) -> Outcome {
    if args.is_empty() {
        return Err("expected a link".to_owned());
    }
    for typed in args {
        let target =
            fs::read_link(state.resolve(typed)).map_err(|err| format!("{typed}: {err}"))?;
        say(io.out, &target.to_string_lossy());
    }
    Ok(0)
}

// ---------------------------------------------------------------- folders

fn rmdir(args: &[String], state: &State) -> Outcome {
    let (flags, folders) = split_flags(args);
    if folders.is_empty() {
        return Err("expected a folder name".to_owned());
    }
    for typed in folders {
        fs::remove_dir(state.resolve(typed)).map_err(|err| format!("{typed}: {err}"))?;
        if flags.contains('p') {
            // `a/b/c` takes `a/b` and `a` with it, as long as they are left empty.
            let mut path = PathBuf::from(typed);
            while let Some(parent) = path.parent().map(Path::to_path_buf) {
                let named = parent.to_string_lossy().into_owned();
                if named.is_empty() || fs::remove_dir(state.resolve(&named)).is_err() {
                    break;
                }
                path = parent;
            }
        }
    }
    Ok(0)
}

fn stack_line(state: &State) -> String {
    let mut folders = vec![state.cwd.to_string_lossy().into_owned()];
    folders.extend(
        state
            .dir_stack
            .iter()
            .rev()
            .map(|folder| folder.to_string_lossy().into_owned()),
    );
    folders.join("  ")
}

fn pushd(args: &[String], io: Io, state: &mut State) -> Outcome {
    let here = state.cwd.clone();
    match args.first() {
        Some(folder) => {
            let target = state.resolve(folder);
            go(state, target)?;
            state.dir_stack.push(here);
        }
        None => {
            // No folder: swap this one with the last one left behind.
            let top = state.dir_stack.pop().ok_or("no other folder")?;
            if let Err(message) = go(state, top.clone()) {
                state.dir_stack.push(top);
                return Err(message);
            }
            state.dir_stack.push(here);
        }
    }
    say(io.out, &stack_line(state));
    Ok(0)
}

fn popd(io: Io, state: &mut State) -> Outcome {
    let top = state.dir_stack.pop().ok_or("directory stack empty")?;
    go(state, top)?;
    say(io.out, &stack_line(state));
    Ok(0)
}

// ---------------------------------------------------------------- links, permissions, info

#[cfg(unix)]
fn symlink(target: &str, _resolved: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn symlink(target: &str, resolved: &Path, link: &Path) -> std::io::Result<()> {
    if resolved.is_dir() {
        std::os::windows::fs::symlink_dir(target, link)
    } else {
        std::os::windows::fs::symlink_file(target, link)
    }
}

#[cfg(not(any(unix, windows)))]
fn symlink(_target: &str, _resolved: &Path, _link: &Path) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

fn ln(args: &[String], state: &State) -> Outcome {
    let (flags, paths) = split_flags(args);
    let (target, link) = match paths.as_slice() {
        [target, link] => (target.as_str(), state.resolve(link)),
        [target] => (target.as_str(), state.cwd.join(last_part(target))),
        _ => return Err("expected a target and a link name".to_owned()),
    };
    // A link named after a folder goes inside it, under the target's name.
    let link = if link.is_dir() {
        link.join(last_part(target))
    } else {
        link
    };
    let made = if flags.contains('s') {
        symlink(target, &state.resolve(target), &link)
    } else {
        fs::hard_link(state.resolve(target), &link)
    };
    made.map_err(|err| format!("{}: {err}", link.display()))?;
    Ok(0)
}

/// The permission bits that `spec` (`755`, `+x`, `u=rw,go-w`) makes out of `old`.
fn new_mode(spec: &str, old: u32, dir: bool) -> Result<u32, String> {
    let bad = || format!("{spec}: not a mode");
    if !spec.is_empty() && spec.chars().all(|digit| digit.is_digit(8)) {
        return u32::from_str_radix(spec, 8)
            .map(|mode| mode & 0o7777)
            .map_err(|_| bad());
    }
    let mut mode = old;
    for clause in spec.split(',') {
        let at = clause.find(['+', '-', '=']).ok_or_else(bad)?;
        let (who, rest) = clause.split_at(at);
        let op = rest.chars().next().unwrap_or('+');
        let mut who_mask = 0;
        for letter in who.chars() {
            who_mask |= match letter {
                'u' => 0o700,
                'g' => 0o070,
                'o' => 0o007,
                'a' => 0o777,
                _ => return Err(bad()),
            };
        }
        if who_mask == 0 {
            who_mask = 0o777;
        }
        let mut bits = 0;
        for letter in rest[1..].chars() {
            bits |= match letter {
                'r' => 0o444,
                'w' => 0o222,
                'x' => 0o111,
                'X' if dir || old & 0o111 != 0 => 0o111,
                'X' => 0,
                _ => return Err(bad()),
            };
        }
        bits &= who_mask;
        mode = match op {
            '+' => mode | bits,
            '-' => mode & !bits,
            _ => (mode & !who_mask) | bits,
        };
    }
    Ok(mode)
}

#[cfg(unix)]
fn set_mode(path: &Path, meta: &fs::Metadata, spec: &str) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let old = meta.permissions().mode() & 0o7777;
    let mode = new_mode(spec, old, meta.is_dir())?;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .map_err(|err| format!("{}: {err}", path.display()))
}

/// Windows only knows read-only: the owner's write bit is what is kept.
#[cfg(not(unix))]
fn set_mode(path: &Path, meta: &fs::Metadata, spec: &str) -> Result<(), String> {
    let old = if meta.permissions().readonly() {
        0o444
    } else {
        0o666
    };
    let mode = new_mode(spec, old, meta.is_dir())?;
    let mut permissions = meta.permissions();
    permissions.set_readonly(mode & 0o200 == 0);
    fs::set_permissions(path, permissions).map_err(|err| format!("{}: {err}", path.display()))
}

fn chmod_path(path: &Path, spec: &str, recursive: bool) -> Result<(), String> {
    let meta = fs::metadata(path).map_err(|err| format!("{}: {err}", path.display()))?;
    set_mode(path, &meta, spec)?;
    if recursive && meta.is_dir() {
        let read = fs::read_dir(path).map_err(|err| format!("{}: {err}", path.display()))?;
        for entry in read.flatten() {
            if entry.file_type().is_ok_and(|kind| !kind.is_symlink()) {
                chmod_path(&entry.path(), spec, true)?;
            }
        }
    }
    Ok(())
}

fn chmod(args: &[String], state: &State) -> Outcome {
    // The mode may start with `-` (`-w`), so only a lone `-R` before it is a flag.
    let recursive = args.first().is_some_and(|arg| arg == "-R");
    let args = if recursive { &args[1..] } else { args };
    let (spec, files) = args
        .split_first()
        .filter(|(_, files)| !files.is_empty())
        .ok_or("expected a mode and the files")?;
    for typed in files {
        chmod_path(&state.resolve(typed), spec, recursive)?;
    }
    Ok(0)
}

fn unix_seconds(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(since) => since.as_secs() as i64,
        Err(before) => -(before.duration().as_secs() as i64),
    }
}

#[cfg(unix)]
fn mode_text(meta: &fs::Metadata) -> String {
    use std::os::unix::fs::PermissionsExt;
    format!("{:04o}", meta.permissions().mode() & 0o7777)
}

#[cfg(not(unix))]
fn mode_text(meta: &fs::Metadata) -> String {
    if meta.permissions().readonly() {
        "read-only"
    } else {
        "read-write"
    }
    .to_owned()
}

fn stat(args: &[String], io: Io, state: &State) -> Outcome {
    if args.is_empty() {
        return Err("expected a path".to_owned());
    }
    for (index, typed) in args.iter().enumerate() {
        let meta =
            fs::symlink_metadata(state.resolve(typed)).map_err(|err| format!("{typed}: {err}"))?;
        let kind = if meta.is_symlink() {
            "symbolic link"
        } else if meta.is_dir() {
            "directory"
        } else {
            "regular file"
        };
        if index > 0 {
            io.out.push(b'\n');
        }
        say(io.out, &format!("    File: {typed}"));
        say(io.out, &format!("    Type: {kind}"));
        say(io.out, &format!("    Size: {} bytes", meta.len()));
        say(io.out, &format!("    Mode: {}", mode_text(&meta)));
        if let Ok(modified) = meta.modified() {
            let when = format_time(unix_seconds(modified), "%F %T UTC");
            say(io.out, &format!("Modified: {when}"));
        }
    }
    Ok(0)
}

fn disk_use(path: &Path, label: &str, print: bool, human: bool, out: &mut Vec<u8>) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if !meta.is_dir() {
        return meta.len();
    }
    let mut entries: Vec<(String, PathBuf)> = fs::read_dir(path)
        .map(|read| {
            read.flatten()
                .map(|entry| {
                    (
                        entry.file_name().to_string_lossy().into_owned(),
                        entry.path(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    entries.sort();
    let mut total = 0;
    for (name, child) in &entries {
        let shown = format!("{}/{name}", label.trim_end_matches(SEPARATORS));
        total += disk_use(child, &shown, print, human, out);
    }
    if print {
        say(out, &size_line(total, label, human));
    }
    total
}

fn size_line(bytes: u64, label: &str, human: bool) -> String {
    if human {
        format!("{}\t{label}", human_size(bytes))
    } else {
        // Like `du`, in blocks of 1024 bytes.
        format!("{}\t{label}", bytes.div_ceil(1024))
    }
}

fn du(args: &[String], io: Io, state: &State) -> Outcome {
    let (flags, paths) = split_flags(args);
    let (summary, human) = (flags.contains('s'), flags.contains('h'));
    let dot = ".".to_owned();
    let paths = if paths.is_empty() { vec![&dot] } else { paths };
    for typed in paths {
        let path = state.resolve(typed);
        if fs::symlink_metadata(&path).is_err() {
            return Err(format!("{typed}: no such file or folder"));
        }
        let total = disk_use(&path, typed, !summary, human, io.out);
        if summary || !path.is_dir() {
            say(io.out, &size_line(total, typed, human));
        }
    }
    Ok(0)
}

fn tree_walk(
    path: &Path,
    prefix: &str,
    depth: usize,
    limit: Option<usize>,
    all: bool,
    out: &mut Vec<u8>,
    counts: &mut (usize, usize),
) {
    if limit.is_some_and(|limit| depth >= limit) {
        return;
    }
    let Ok(read) = fs::read_dir(path) else {
        return;
    };
    let mut entries: Vec<(String, PathBuf)> = read
        .flatten()
        .map(|entry| {
            (
                entry.file_name().to_string_lossy().into_owned(),
                entry.path(),
            )
        })
        .filter(|(name, _)| all || !name.starts_with('.'))
        .collect();
    entries.sort_by_key(|(name, _)| name.to_lowercase());
    let last = entries.len().saturating_sub(1);
    for (index, (name, child)) in entries.iter().enumerate() {
        let (branch, next) = if index == last {
            ("└── ", "    ")
        } else {
            ("├── ", "│   ")
        };
        let (styled, _) = styled_name(child, name);
        say(out, &format!("{prefix}{branch}{styled}"));
        // A link to a folder is shown, not entered: it could lead back up.
        let link = fs::symlink_metadata(child).is_ok_and(|meta| meta.is_symlink());
        if child.is_dir() && !link {
            counts.0 += 1;
            tree_walk(
                child,
                &format!("{prefix}{next}"),
                depth + 1,
                limit,
                all,
                out,
                counts,
            );
        } else {
            counts.1 += 1;
        }
    }
}

fn tree(args: &[String], io: Io, state: &State) -> Outcome {
    let (mut all, mut limit, mut root) = (false, None, None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-a" => all = true,
            "-L" => {
                let value = args.next().ok_or("expected a number after -L")?;
                limit = Some(
                    value
                        .parse::<usize>()
                        .map_err(|_| format!("{value}: not a number"))?,
                );
            }
            _ if arg.starts_with('-') && arg.len() > 1 => {
                return Err(format!("{arg}: unknown option"));
            }
            _ => root = Some(arg),
        }
    }
    let typed = root.map_or(".", String::as_str);
    let path = state.resolve(typed);
    if !path.is_dir() {
        return Err(format!("{typed}: not a folder"));
    }
    say(io.out, typed);
    let mut counts = (0, 0);
    tree_walk(&path, "", 0, limit, all, io.out, &mut counts);
    let (folders, files) = counts;
    let folder_word = if folders == 1 {
        "directory"
    } else {
        "directories"
    };
    let file_word = if files == 1 { "file" } else { "files" };
    say(
        io.out,
        &format!("\n{folders} {folder_word}, {files} {file_word}"),
    );
    Ok(0)
}

// ---------------------------------------------------------------- find

struct Test {
    name: Option<(String, bool)>,
    kind: Option<char>,
    min: usize,
    max: usize,
}

impl Test {
    fn matches(&self, name: &str, meta: &fs::Metadata) -> bool {
        let named = self.name.as_ref().is_none_or(|(pattern, fold)| {
            if *fold {
                wildcard(&pattern.to_lowercase(), &name.to_lowercase())
            } else {
                wildcard(pattern, name)
            }
        });
        let kinded = self.kind.is_none_or(|kind| match kind {
            'f' => meta.is_file(),
            'd' => meta.is_dir(),
            _ => meta.is_symlink(),
        });
        named && kinded
    }
}

fn find_walk(path: &Path, shown: &str, depth: usize, test: &Test, out: &mut Vec<u8>) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if depth >= test.min && test.matches(last_part(shown), &meta) {
        say(out, shown);
    }
    if !meta.is_dir() || depth >= test.max {
        return;
    }
    let Ok(read) = fs::read_dir(path) else {
        return;
    };
    let mut names: Vec<String> = read
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    for name in names {
        let child = if shown.ends_with(SEPARATORS) {
            format!("{shown}{name}")
        } else {
            format!("{shown}/{name}")
        };
        find_walk(&path.join(&name), &child, depth + 1, test, out);
    }
}

fn find(args: &[String], io: Io, state: &State) -> Outcome {
    let split = args
        .iter()
        .position(|arg| arg.starts_with('-'))
        .unwrap_or(args.len());
    let (starts, tests) = args.split_at(split);
    let mut test = Test {
        name: None,
        kind: None,
        min: 0,
        max: usize::MAX,
    };
    let mut tests = tests.iter();
    while let Some(arg) = tests.next() {
        let mut value = || {
            tests
                .next()
                .ok_or_else(|| format!("expected a value after {arg}"))
        };
        match arg.as_str() {
            "-name" => test.name = Some((value()?.clone(), false)),
            "-iname" => test.name = Some((value()?.clone(), true)),
            "-type" => {
                let kind = value()?;
                test.kind = match kind.as_str() {
                    "f" | "d" | "l" => kind.chars().next(),
                    _ => return Err(format!("{kind}: type is f, d or l")),
                };
            }
            "-maxdepth" | "-mindepth" => {
                let number = value()?;
                let number = number
                    .parse::<usize>()
                    .map_err(|_| format!("{number}: not a number"))?;
                if arg == "-maxdepth" {
                    test.max = number;
                } else {
                    test.min = number;
                }
            }
            "-print" => {}
            _ => return Err(format!("{arg}: unknown test")),
        }
    }
    let dot = ".".to_owned();
    let starts: Vec<&String> = if starts.is_empty() {
        vec![&dot]
    } else {
        starts.iter().collect()
    };
    for typed in starts {
        let path = state.resolve(typed);
        if fs::symlink_metadata(&path).is_err() {
            return Err(format!("{typed}: no such file or folder"));
        }
        find_walk(&path, typed, 0, &test, io.out);
    }
    Ok(0)
}

// ---------------------------------------------------------------- comparing

fn read_two(args: &[String], state: &State) -> Result<[(String, Vec<u8>); 2], String> {
    let [first, second] = args else {
        return Err("expected two files".to_owned());
    };
    let read = |typed: &String| {
        fs::read(state.resolve(typed))
            .map(|bytes| (typed.clone(), bytes))
            .map_err(|err| format!("{typed}: {err}"))
    };
    Ok([read(first)?, read(second)?])
}

fn cmp(args: &[String], io: Io, state: &State) -> Outcome {
    let [(a_name, a), (b_name, b)] = read_two(args, state)?;
    let common = a.len().min(b.len());
    if let Some(at) = (0..common).find(|&at| a[at] != b[at]) {
        let line = a[..at].iter().filter(|&&byte| byte == b'\n').count() + 1;
        say(
            io.out,
            &format!("{a_name} {b_name} differ: byte {}, line {line}", at + 1),
        );
        return Ok(1);
    }
    if a.len() != b.len() {
        let shorter = if a.len() < b.len() { &a_name } else { &b_name };
        say(io.out, &format!("cmp: EOF on {shorter}"));
        return Ok(1);
    }
    Ok(0)
}

/// `1`, `3,5` or `3,5` as `diff` writes the lines of a change.
fn line_range(start: usize, count: usize) -> String {
    if count <= 1 {
        start.to_string()
    } else {
        format!("{start},{}", start + count - 1)
    }
}

fn diff(args: &[String], io: Io, state: &State) -> Outcome {
    let [(_, a), (_, b)] = read_two(args, state)?;
    let (a, b) = (String::from_utf8_lossy(&a), String::from_utf8_lossy(&b));
    let (a, b): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
    let (n, m) = (a.len(), b.len());
    if n.saturating_mul(m) > 25_000_000 {
        return Err("the files are too big to compare".to_owned());
    }
    // `table[i][j]` is how many lines `a[i..]` and `b[j..]` have in common, in order.
    let mut table = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[i][j] = if a[i] == b[j] {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut differs = false;
    // The change being collected: where it starts in each file, and the lines it removes and adds.
    let mut hunk: Option<(usize, usize, Vec<&str>, Vec<&str>)> = None;
    let flush = |hunk: &mut Option<(usize, usize, Vec<&str>, Vec<&str>)>, out: &mut Vec<u8>| {
        let Some((from, to, removed, added)) = hunk.take() else {
            return;
        };
        let header = match (removed.len(), added.len()) {
            (_, 0) => format!("{}d{to}", line_range(from + 1, removed.len())),
            (0, _) => format!("{from}a{}", line_range(to + 1, added.len())),
            _ => format!(
                "{}c{}",
                line_range(from + 1, removed.len()),
                line_range(to + 1, added.len())
            ),
        };
        say(out, &header);
        for line in &removed {
            say(out, &format!("\x1b[31m< {line}\x1b[0m"));
        }
        if !removed.is_empty() && !added.is_empty() {
            say(out, "---");
        }
        for line in &added {
            say(out, &format!("\x1b[32m> {line}\x1b[0m"));
        }
    };
    while i < n || j < m {
        if i < n && j < m && a[i] == b[j] {
            flush(&mut hunk, io.out);
            i += 1;
            j += 1;
            continue;
        }
        differs = true;
        let current = hunk.get_or_insert((i, j, Vec::new(), Vec::new()));
        if i < n && (j == m || table[i + 1][j] >= table[i][j + 1]) {
            current.2.push(a[i]);
            i += 1;
        } else {
            current.3.push(b[j]);
            j += 1;
        }
    }
    flush(&mut hunk, io.out);
    Ok(i32::from(differs))
}

// ---------------------------------------------------------------- text

/// `1`, `2-4`, `3-` and `-2` lists, as 1-based inclusive ranges.
fn parse_list(list: &str) -> Result<Vec<(usize, usize)>, String> {
    let bad = || format!("{list}: not a list of numbers");
    list.split(',')
        .map(|part| match part.split_once('-') {
            None => match part.parse::<usize>() {
                Ok(number) if number > 0 => Ok((number, number)),
                _ => Err(bad()),
            },
            Some((start, end)) => {
                let start = if start.is_empty() {
                    1
                } else {
                    start.parse().map_err(|_| bad())?
                };
                let end = if end.is_empty() {
                    usize::MAX
                } else {
                    end.parse().map_err(|_| bad())?
                };
                if start == 0 || end < start {
                    Err(bad())
                } else {
                    Ok((start, end))
                }
            }
        })
        .collect()
}

fn picked(ranges: &[(usize, usize)], number: usize) -> bool {
    ranges
        .iter()
        .any(|(start, end)| (*start..=*end).contains(&number))
}

fn cut(args: &[String], io: Io, state: &State) -> Outcome {
    let mut delimiter = '\t';
    let (mut fields, mut characters) = (None, None);
    let mut files = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let bytes = arg.as_bytes();
        let (flag, value) = if matches!(arg.as_str(), "-d" | "-f" | "-c") {
            let value = args
                .next()
                .ok_or_else(|| format!("expected a value after {arg}"))?;
            (bytes[1], value.clone())
        } else if arg.len() > 2 && matches!(bytes[..2], [b'-', b'd' | b'f' | b'c']) {
            (bytes[1], arg[2..].to_owned())
        } else {
            files.push(arg);
            continue;
        };
        match flag {
            b'd' => delimiter = value.chars().next().ok_or("the delimiter is empty")?,
            b'f' => fields = Some(parse_list(&value)?),
            _ => characters = Some(parse_list(&value)?),
        }
    }
    if fields.is_none() && characters.is_none() {
        return Err("expected the fields (-f) or characters (-c) to pick".to_owned());
    }
    let text = text_of(&files, io.input, state)?;
    for line in text.lines() {
        if let Some(ranges) = &characters {
            let kept: String = line
                .chars()
                .enumerate()
                .filter(|(index, _)| picked(ranges, index + 1))
                .map(|(_, character)| character)
                .collect();
            say(io.out, &kept);
        } else if let Some(ranges) = &fields {
            if line.contains(delimiter) {
                let kept: Vec<&str> = line
                    .split(delimiter)
                    .enumerate()
                    .filter(|(index, _)| picked(ranges, index + 1))
                    .map(|(_, field)| field)
                    .collect();
                say(io.out, &kept.join(&delimiter.to_string()));
            } else {
                say(io.out, line);
            }
        }
    }
    Ok(0)
}

/// The characters a `tr` set names: `a-c` is `abc`, `\n` is a new line.
fn expand_set(set: &str) -> Vec<char> {
    let mut plain = Vec::new();
    let mut characters = set.chars();
    while let Some(character) = characters.next() {
        plain.push(if character == '\\' {
            match characters.next() {
                Some('n') => '\n',
                Some('t') => '\t',
                Some('r') => '\r',
                Some(other) => other,
                None => '\\',
            }
        } else {
            character
        });
    }
    let mut chars = Vec::new();
    let mut at = 0;
    while at < plain.len() {
        if at + 2 < plain.len() && plain[at + 1] == '-' && plain[at] <= plain[at + 2] {
            chars.extend(plain[at]..=plain[at + 2]);
            at += 3;
        } else {
            chars.push(plain[at]);
            at += 1;
        }
    }
    chars
}

fn tr(args: &[String], io: Io) -> Outcome {
    let (flags, sets) = split_flags(args);
    let (delete, squeeze) = (flags.contains('d'), flags.contains('s'));
    let (from, to) = match (sets.as_slice(), delete) {
        ([from], true) => (expand_set(from), Vec::new()),
        ([from], false) if squeeze => (expand_set(from), Vec::new()),
        ([from, to], false) => (expand_set(from), expand_set(to)),
        _ => return Err("expected the characters to replace and what to put there".to_owned()),
    };
    let text = String::from_utf8_lossy(&io.input.unwrap_or_default()).into_owned();
    let mut done = String::new();
    let mut last = None;
    for character in text.chars() {
        let mut character = character;
        if delete {
            if from.contains(&character) {
                continue;
            }
        } else if let Some(at) = from.iter().position(|member| *member == character)
            && let Some(last_of_to) = to.last()
        {
            character = to.get(at).unwrap_or(last_of_to).to_owned();
        }
        // Squeezing works on the characters of the last set: the new ones, or the only one.
        let squeezed = if to.is_empty() { &from } else { &to };
        if squeeze && last == Some(character) && squeezed.contains(&character) {
            continue;
        }
        last = Some(character);
        done.push(character);
    }
    io.out.extend_from_slice(done.as_bytes());
    Ok(0)
}

fn tee(args: &[String], io: Io, state: &State) -> Outcome {
    let (flags, files) = split_flags(args);
    let data = io.input.unwrap_or_default();
    for typed in files {
        let mut options = fs::OpenOptions::new();
        options.create(true);
        if flags.contains('a') {
            options.append(true);
        } else {
            options.write(true).truncate(true);
        }
        options
            .open(state.resolve(typed))
            .and_then(|mut file| file.write_all(&data))
            .map_err(|err| format!("{typed}: {err}"))?;
    }
    io.out.extend(data);
    Ok(0)
}

/// `less` and `more`: the window keeps what scrolled by, so they show the text and are done.
fn pager(args: &[String], io: Io, state: &State) -> Outcome {
    let (_, files) = split_flags(args);
    let text = text_of(&files, io.input, state)?;
    io.out.extend_from_slice(text.as_bytes());
    Ok(0)
}

// ---------------------------------------------------------------- the system

const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// Days since 1970-01-01 of a date; the other way round from `civil_date`.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let shifted_month = (month + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// `seconds` since 1970 written as `format`: `%Y-%m-%d %H:%M:%S`, `%F`, `%T`, `%s`, `%a`, `%b`...
// shortcut: UTC only, std has no time zones; read the zone from the system if it matters.
fn format_time(seconds: i64, format: &str) -> String {
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_date(days);
    let (hour, minute, second) = (rest / 3600, rest % 3600 / 60, rest % 60);
    let weekday = (days + 4).rem_euclid(7) as usize;
    let year_day = days - days_from_civil(year, 1, 1) + 1;
    let (weekday_name, month_name) = (WEEKDAYS[weekday], MONTHS[month as usize - 1]);
    let short_year = year.rem_euclid(100);
    let mut out = String::new();
    let mut characters = format.chars();
    while let Some(character) = characters.next() {
        if character != '%' {
            out.push(character);
            continue;
        }
        let Some(code) = characters.next() else {
            out.push('%');
            break;
        };
        match code {
            'Y' => out.push_str(&year.to_string()),
            'y' => out.push_str(&format!("{short_year:02}")),
            'm' => out.push_str(&format!("{month:02}")),
            'd' => out.push_str(&format!("{day:02}")),
            'e' => out.push_str(&format!("{day:>2}")),
            'H' => out.push_str(&format!("{hour:02}")),
            'I' => out.push_str(&format!(
                "{:02}",
                if hour % 12 == 0 { 12 } else { hour % 12 }
            )),
            'M' => out.push_str(&format!("{minute:02}")),
            'S' => out.push_str(&format!("{second:02}")),
            'p' => out.push_str(if hour < 12 { "AM" } else { "PM" }),
            'F' => out.push_str(&format!("{year}-{month:02}-{day:02}")),
            'T' => out.push_str(&format!("{hour:02}:{minute:02}:{second:02}")),
            'R' => out.push_str(&format!("{hour:02}:{minute:02}")),
            'D' => out.push_str(&format!("{month:02}/{day:02}/{short_year:02}")),
            's' => out.push_str(&seconds.to_string()),
            'A' => out.push_str(weekday_name),
            'a' => out.push_str(&weekday_name[..3]),
            'B' => out.push_str(month_name),
            'b' | 'h' => out.push_str(&month_name[..3]),
            'j' => out.push_str(&format!("{year_day:03}")),
            'u' => out.push_str(&(if weekday == 0 { 7 } else { weekday }).to_string()),
            'w' => out.push_str(&weekday.to_string()),
            'Z' => out.push_str("UTC"),
            'z' => out.push_str("+0000"),
            'n' => out.push('\n'),
            't' => out.push('\t'),
            '%' => out.push('%'),
            other => {
                out.push('%');
                out.push(other);
            }
        }
    }
    out
}

fn date(args: &[String], io: Io) -> Outcome {
    let mut format = "%a %b %e %H:%M:%S UTC %Y";
    for arg in args {
        match arg.strip_prefix('+') {
            Some(wanted) => format = wanted,
            None if matches!(arg.as_str(), "-u" | "--utc" | "--universal") => {}
            None => {
                return Err(format!(
                    "{arg}: not supported, the time is UTC (try date +%F)"
                ));
            }
        }
    }
    say(
        io.out,
        &format_time(unix_seconds(SystemTime::now()), format),
    );
    Ok(0)
}

fn sleep(args: &[String]) -> Outcome {
    if args.is_empty() {
        return Err("expected how long to wait".to_owned());
    }
    let mut seconds = 0.0;
    for arg in args {
        let (number, unit) = match arg.chars().last() {
            Some('s') => (&arg[..arg.len() - 1], 1.0),
            Some('m') => (&arg[..arg.len() - 1], 60.0),
            Some('h') => (&arg[..arg.len() - 1], 3600.0),
            Some('d') => (&arg[..arg.len() - 1], 86_400.0),
            _ => (arg.as_str(), 1.0),
        };
        let value: f64 = number.parse().map_err(|_| format!("{arg}: not a time"))?;
        if !value.is_finite() || value < 0.0 {
            return Err(format!("{arg}: not a time"));
        }
        seconds += value * unit;
    }
    let wait = Duration::try_from_secs_f64(seconds).map_err(|_| "that is too long to wait")?;
    std::thread::sleep(wait);
    Ok(0)
}

fn printenv(args: &[String], io: Io, state: &State) -> Outcome {
    if args.is_empty() {
        for (key, value) in &state.vars {
            say(io.out, &format!("{key}={value}"));
        }
        return Ok(0);
    }
    let mut missing = false;
    for name in args {
        match state.var(name) {
            Some(value) => say(io.out, value),
            None => missing = true,
        }
    }
    Ok(i32::from(missing))
}

fn type_of(args: &[String], io: Io, state: &State) -> Outcome {
    if args.is_empty() {
        return Err("expected a name".to_owned());
    }
    let mut missing = false;
    for name in args {
        if is_builtin(name) {
            say(io.out, &format!("{name} is built into GodShell"));
        } else if let Some(path) = state.find_program(name) {
            say(io.out, &format!("{name} is {}", path.to_string_lossy()));
        } else {
            say(io.out, &format!("{name}: not found"));
            missing = true;
        }
    }
    Ok(i32::from(missing))
}

fn hostname() -> String {
    for file in ["/proc/sys/kernel/hostname", "/etc/hostname"] {
        if let Ok(name) = fs::read_to_string(file)
            && !name.trim().is_empty()
        {
            return name.trim().to_owned();
        }
    }
    for variable in ["COMPUTERNAME", "HOSTNAME"] {
        if let Ok(name) = std::env::var(variable)
            && !name.is_empty()
        {
            return name;
        }
    }
    // macOS keeps it nowhere a plain read can reach.
    std::process::Command::new("hostname")
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "localhost".to_owned())
}

fn whoami(state: &State) -> String {
    ["USER", "USERNAME", "LOGNAME"]
        .iter()
        .find_map(|name| state.var(name).filter(|value| !value.is_empty()))
        .unwrap_or("unknown")
        .to_owned()
}

fn uname(args: &[String], io: Io) -> Outcome {
    let (flags, rest) = split_flags(args);
    if let Some(extra) = rest.first() {
        return Err(format!("{extra}: unexpected argument"));
    }
    let system = match std::env::consts::OS {
        "linux" => "Linux",
        "windows" => "Windows",
        "macos" => "Darwin",
        other => other,
    };
    let release = fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|release| release.trim().to_owned())
        .unwrap_or_else(|_| "unknown".to_owned());
    let all = flags.contains('a');
    let mut parts = Vec::new();
    if all || flags.contains('s') || flags.is_empty() {
        parts.push(system.to_owned());
    }
    if all || flags.contains('n') {
        parts.push(hostname());
    }
    if all || flags.contains('r') {
        parts.push(release);
    }
    if all || flags.contains('m') {
        parts.push(std::env::consts::ARCH.to_owned());
    }
    say(io.out, &parts.join(" "));
    Ok(0)
}

/// `ps` and `kill` only exist here on Windows, where they hand over to `tasklist` and `taskkill`.
#[cfg(windows)]
mod windows {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    use super::{Io, Outcome, State};

    /// No console window flashing up.
    const NO_WINDOW: u32 = 0x0800_0000;

    fn call(program: &str, args: &[String], io: &mut Io, state: &State) -> Outcome {
        let output = Command::new(program)
            .args(args)
            .current_dir(&state.cwd)
            .creation_flags(NO_WINDOW)
            .output()
            .map_err(|err| format!("{program}: {err}"))?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        io.out.extend_from_slice(stdout.as_bytes());
        let status = output.status.code().unwrap_or(1);
        let errors = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        if status != 0 && !errors.is_empty() {
            return Err(errors);
        }
        Ok(status)
    }

    pub fn ps(args: &[String], mut io: Io, state: &State) -> Outcome {
        call("tasklist", args, &mut io, state)
    }

    pub fn kill(args: &[String], mut io: Io, state: &State) -> Outcome {
        // `kill -9 1234` and `kill 1234` both end the program for good, as taskkill /F does.
        let pids: Vec<&String> = args.iter().filter(|arg| !arg.starts_with('-')).collect();
        if pids.is_empty() {
            return Err("expected the numbers of the programs to stop".to_owned());
        }
        let mut status = 0;
        for pid in pids {
            let args = ["/F".to_owned(), "/PID".to_owned(), pid.clone()];
            status = call("taskkill", &args, &mut io, state)?.max(status);
        }
        Ok(status)
    }
}

#[cfg(test)]
mod tests {
    use super::super::builtins::{self, Effects};
    use super::*;

    fn run_args(args: &[&str], input: &str, state: &mut State) -> (i32, String) {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let (mut out, mut err, mut effects) = (Vec::new(), Vec::new(), Effects::default());
        let io = Io {
            input: Some(input.as_bytes().to_vec()),
            out: &mut out,
            effects: &mut effects,
        };
        let status = builtins::run(&args, io, &mut err, state);
        out.extend(err);
        (status, String::from_utf8(out).unwrap())
    }

    fn scratch(name: &str) -> (PathBuf, State) {
        let root = std::env::temp_dir().join(format!("godshell-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let mut state = State::new();
        state.cwd = root.clone();
        (root, state)
    }

    #[test]
    fn every_command_is_wired_up() {
        let (root, mut state) = scratch("wired");
        for (name, _) in COMMANDS {
            let (_, text) = run_args(&[name], "", &mut state);
            assert!(!text.contains("unknown built-in"), "{name} is not wired up");
            assert!(builtins::is_builtin(name));
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn paths() {
        let mut state = State::new();
        assert_eq!(
            run_args(&["basename", "/a/b.txt"], "", &mut state).1,
            "b.txt\n"
        );
        assert_eq!(
            run_args(&["basename", "a/b.txt", ".txt"], "", &mut state).1,
            "b\n"
        );
        assert_eq!(run_args(&["basename", "/a/b/"], "", &mut state).1, "b\n");
        assert_eq!(run_args(&["dirname", "/a/b.txt"], "", &mut state).1, "/a\n");
        assert_eq!(run_args(&["dirname", "b.txt"], "", &mut state).1, ".\n");
        assert_eq!(run_args(&["dirname", "/b"], "", &mut state).1, "/\n");
    }

    #[test]
    fn text() {
        let mut state = State::new();
        let cut = |args: &[&str], input: &str, state: &mut State| run_args(args, input, state).1;
        assert_eq!(
            cut(
                &["cut", "-d", ",", "-f", "1,3"],
                "a,b,c\nd,e,f\n",
                &mut state
            ),
            "a,c\nd,f\n"
        );
        assert_eq!(cut(&["cut", "-d,", "-f2-"], "a,b,c\n", &mut state), "b,c\n");
        assert_eq!(cut(&["cut", "-c", "2-3"], "abcd\n", &mut state), "bc\n");
        assert_eq!(
            cut(&["cut", "-f", "2"], "no tabs here\n", &mut state),
            "no tabs here\n"
        );
        assert_eq!(run_args(&["cut"], "x", &mut state).0, 1);
        assert_eq!(
            run_args(&["tr", "a-c", "A-C"], "abcd\n", &mut state).1,
            "ABCd\n"
        );
        assert_eq!(
            run_args(&["tr", "a-z", "X"], "ab1\n", &mut state).1,
            "XX1\n"
        );
        assert_eq!(
            run_args(&["tr", "-d", "\\r"], "a\r\nb\r\n", &mut state).1,
            "a\nb\n"
        );
        assert_eq!(
            run_args(&["tr", "-s", " "], "a   b  c\n", &mut state).1,
            "a b c\n"
        );
        assert_eq!(run_args(&["printenv", "NOPE_NOT_SET"], "", &mut state).0, 1);
        assert_eq!(run_args(&["true"], "", &mut state).0, 0);
        assert_eq!(run_args(&["false"], "", &mut state).0, 1);
    }

    #[test]
    fn comparing() {
        let (root, mut state) = scratch("compare");
        fs::write(root.join("a"), "one\ntwo\nthree\nfour\n").unwrap();
        fs::write(root.join("b"), "one\n2\nthree\nfour\nfive\n").unwrap();
        fs::write(root.join("same"), "one\ntwo\nthree\nfour\n").unwrap();
        assert_eq!(
            run_args(&["diff", "a", "same"], "", &mut state),
            (0, String::new())
        );
        let (status, shown) = run_args(&["diff", "a", "b"], "", &mut state);
        assert_eq!(status, 1);
        let plain = shown
            .replace("\x1b[31m", "")
            .replace("\x1b[32m", "")
            .replace("\x1b[0m", "");
        assert_eq!(plain, "2c2\n< two\n---\n> 2\n4a5\n> five\n");
        let (_, shown) = run_args(&["diff", "b", "a"], "", &mut state);
        assert!(shown.contains("5d4"), "{shown}");
        assert_eq!(
            run_args(&["cmp", "a", "same"], "", &mut state),
            (0, String::new())
        );
        assert_eq!(
            run_args(&["cmp", "a", "b"], "", &mut state),
            (1, "a b differ: byte 5, line 2\n".into())
        );
        assert_eq!(run_args(&["cmp", "a", "nope"], "", &mut state).0, 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn folders_and_links() {
        let (root, mut state) = scratch("folders");
        assert_eq!(run_args(&["mkdir", "-p", "a/b/c"], "", &mut state).0, 0);
        fs::write(root.join("a/b/f.txt"), "hello").unwrap();
        fs::write(root.join("a/top.rs"), "fn main() {}").unwrap();
        assert_eq!(
            run_args(&["rmdir", "a/b"], "", &mut state).0,
            1,
            "not empty"
        );
        assert_eq!(run_args(&["rmdir", "-p", "a/b/c"], "", &mut state).0, 0);
        assert!(!root.join("a/b/c").exists() && root.join("a/b").exists());
        // `-p` stops at the first folder that still has something in it.
        assert_eq!(run_args(&["mkdir", "x/y"], "", &mut state).0, 1);
        assert_eq!(run_args(&["mkdir", "-p", "x/y"], "", &mut state).0, 0);
        assert_eq!(run_args(&["rmdir", "-p", "x/y"], "", &mut state).0, 0);
        assert!(!root.join("x").exists());

        assert_eq!(
            run_args(&["ln", "a/top.rs", "hard.rs"], "", &mut state).0,
            0
        );
        assert_eq!(
            fs::read_to_string(root.join("hard.rs")).unwrap(),
            "fn main() {}"
        );
        #[cfg(unix)]
        {
            assert_eq!(
                run_args(&["ln", "-s", "a/top.rs", "soft.rs"], "", &mut state).0,
                0
            );
            assert_eq!(
                run_args(&["readlink", "soft.rs"], "", &mut state).1,
                "a/top.rs\n"
            );
            assert_eq!(
                run_args(&["cat", "soft.rs"], "", &mut state).1,
                "fn main() {}"
            );
        }
        let real = run_args(&["realpath", "a/../a/top.rs"], "", &mut state).1;
        assert!(
            real.trim_end().ends_with("top.rs") && !real.contains(".."),
            "{real}"
        );

        let (_, found) = run_args(&["find", "a", "-name", "*.txt"], "", &mut state);
        assert_eq!(found, "a/b/f.txt\n");
        let (_, found) = run_args(&["find", "a", "-type", "d"], "", &mut state);
        assert_eq!(found, "a\na/b\n");
        let (_, found) = run_args(
            &["find", "a", "-maxdepth", "1", "-iname", "TOP.RS"],
            "",
            &mut state,
        );
        assert_eq!(found, "a/top.rs\n");
        assert_eq!(run_args(&["find", "nope"], "", &mut state).0, 1);
        assert_eq!(run_args(&["find", "a", "-bogus"], "", &mut state).0, 1);

        let (_, shown) = run_args(&["tree", "a"], "", &mut state);
        let plain: String = {
            let mut text = shown.clone();
            while let Some(start) = text.find('\x1b') {
                let end = text[start..].find('m').unwrap() + start;
                text.replace_range(start..=end, "");
            }
            text
        };
        assert_eq!(
            plain,
            "a\n├── b/\n│   └── f.txt\n└── top.rs\n\n1 directory, 2 files\n"
        );
        let (_, shown) = run_args(&["tree", "-L", "1", "a"], "", &mut state);
        assert!(shown.ends_with("1 directory, 1 file\n"), "{shown}");

        let (_, size) = run_args(&["du", "-s", "a"], "", &mut state);
        assert_eq!(size, "1\ta\n");
        let (_, size) = run_args(&["du", "a"], "", &mut state);
        assert_eq!(size, "1\ta/b\n1\ta\n");
        let (_, size) = run_args(&["du", "-sh", "a/b/f.txt"], "", &mut state);
        assert_eq!(size, "5B\ta/b/f.txt\n");

        let (_, info) = run_args(&["stat", "a/b/f.txt"], "", &mut state);
        assert!(
            info.contains("Size: 5 bytes") && info.contains("regular file"),
            "{info}"
        );
        assert_eq!(run_args(&["stat", "nope"], "", &mut state).0, 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_folder_stack() {
        let (root, mut state) = scratch("stack");
        fs::create_dir_all(root.join("one/two")).unwrap();
        let root = super::super::clean(root.canonicalize().unwrap());
        state.cwd = root.clone();
        assert_eq!(run_args(&["popd"], "", &mut state).0, 1);
        assert_eq!(run_args(&["pushd", "one"], "", &mut state).0, 0);
        assert_eq!(state.cwd, root.join("one"));
        assert_eq!(run_args(&["pushd", "two"], "", &mut state).0, 0);
        assert_eq!(state.cwd, root.join("one/two"));
        assert_eq!(state.dir_stack.len(), 2);
        let (_, shown) = run_args(&["dirs"], "", &mut state);
        assert!(shown.starts_with(&*root.join("one").join("two").to_string_lossy()));
        // With no folder, pushd swaps with the last one.
        assert_eq!(run_args(&["pushd"], "", &mut state).0, 0);
        assert_eq!(state.cwd, root.join("one"));
        assert_eq!(run_args(&["popd"], "", &mut state).0, 0);
        assert_eq!(state.cwd, root.join("one/two"));
        assert_eq!(run_args(&["popd"], "", &mut state).0, 0);
        assert_eq!(state.cwd, root);
        assert_eq!(run_args(&["pushd", "missing"], "", &mut state).0, 1);
        assert!(state.dir_stack.is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn permissions() {
        use std::os::unix::fs::PermissionsExt;
        let (root, mut state) = scratch("chmod");
        fs::write(root.join("f"), "x").unwrap();
        let mode = |root: &Path| fs::metadata(root.join("f")).unwrap().permissions().mode() & 0o777;
        assert_eq!(run_args(&["chmod", "640", "f"], "", &mut state).0, 0);
        assert_eq!(mode(&root), 0o640);
        assert_eq!(run_args(&["chmod", "+x", "f"], "", &mut state).0, 0);
        assert_eq!(mode(&root), 0o751);
        assert_eq!(run_args(&["chmod", "go-rx", "f"], "", &mut state).0, 0);
        assert_eq!(mode(&root), 0o700);
        assert_eq!(run_args(&["chmod", "-x", "f"], "", &mut state).0, 0);
        assert_eq!(mode(&root), 0o600);
        assert_eq!(run_args(&["chmod", "u=rwx,g=r", "f"], "", &mut state).0, 0);
        assert_eq!(mode(&root), 0o740);
        assert_eq!(run_args(&["chmod", "banana", "f"], "", &mut state).0, 1);
        assert_eq!(run_args(&["chmod", "755"], "", &mut state).0, 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn tee_writes_and_passes_on() {
        let (root, mut state) = scratch("tee");
        let (status, shown) = run_args(&["tee", "out.txt"], "a\nb\n", &mut state);
        assert_eq!((status, shown.as_str()), (0, "a\nb\n"));
        run_args(&["tee", "-a", "out.txt"], "c\n", &mut state);
        assert_eq!(
            fs::read_to_string(root.join("out.txt")).unwrap(),
            "a\nb\nc\n"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn dates_and_system() {
        assert_eq!(format_time(0, "%F %T %a %j"), "1970-01-01 00:00:00 Thu 001");
        assert_eq!(
            format_time(1_700_000_000, "%F %T %A %B %j %y %I%p"),
            "2023-11-14 22:13:20 Tuesday November 318 23 10PM"
        );
        assert_eq!(format_time(-1, "%F %T"), "1969-12-31 23:59:59");
        assert_eq!(
            format_time(86_400 * 3, "%e|%b|%s|%%|%q"),
            " 4|Jan|259200|%|%q"
        );
        assert_eq!(days_from_civil(2023, 11, 14), 19_675);
        let mut state = State::new();
        let (status, shown) = run_args(&["date", "+%Y"], "", &mut state);
        assert_eq!(status, 0);
        assert!(shown.trim().parse::<i64>().unwrap() >= 2025);
        assert_eq!(run_args(&["date", "-d", "yesterday"], "", &mut state).0, 1);
        let (_, shown) = run_args(&["uname"], "", &mut state);
        assert_eq!(
            shown.trim(),
            if cfg!(target_os = "linux") {
                "Linux"
            } else {
                shown.trim()
            }
        );
        let (_, shown) = run_args(&["uname", "-a"], "", &mut state);
        assert!(shown.trim().ends_with(std::env::consts::ARCH), "{shown}");
        assert!(!run_args(&["hostname"], "", &mut state).1.trim().is_empty());
        state.vars.insert("USER".into(), "luca".into());
        assert_eq!(run_args(&["whoami"], "", &mut state).1, "luca\n");
        assert_eq!(
            run_args(&["type", "ls", "no-such-thing-here"], "", &mut state).0,
            1
        );
        assert_eq!(
            run_args(&["type", "ls"], "", &mut state).1,
            "ls is built into GodShell\n"
        );
    }

    #[test]
    fn sleeping() {
        let mut state = State::new();
        let start = std::time::Instant::now();
        assert_eq!(run_args(&["sleep", "0.05"], "", &mut state).0, 0);
        assert!(start.elapsed() >= Duration::from_millis(50));
        assert_eq!(run_args(&["sleep"], "", &mut state).0, 1);
        assert_eq!(run_args(&["sleep", "soon"], "", &mut state).0, 1);
        assert_eq!(run_args(&["sleep", "-1"], "", &mut state).0, 1);
    }
}
