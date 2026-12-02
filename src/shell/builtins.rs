//! The commands written into GodShell itself: files, text and the shell's own state.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::{State, clean, home};

/// Every built-in command, with what `help` says about it.
pub const COMMANDS: [(&str, &str); 24] = [
    (
        "cat",
        "cat [file...]            show files, or pass the input through",
    ),
    ("cd", "cd [folder | - | ~]      change the current folder"),
    ("clear", "clear                    clear the screen"),
    ("cp", "cp [-r] from... to       copy files or folders"),
    ("echo", "echo [-n] [text...]      print text"),
    ("env", "env                      list the variables"),
    ("exit", "exit [code]              close this tab"),
    ("export", "export NAME=value        set a variable"),
    (
        "grep",
        "grep [-i -v -n -c] text [file...]  lines containing text",
    ),
    ("head", "head [-n N] [file...]    first lines"),
    ("help", "help                     this list"),
    (
        "history",
        "history                  the commands typed before",
    ),
    ("ls", "ls [-a -l] [path...]     list a folder"),
    ("mkdir", "mkdir [-p] folder...     make folders"),
    ("mv", "mv from... to            move or rename"),
    ("pwd", "pwd                      the current folder"),
    (
        "rm",
        "rm [-r -f] path...       delete files or folders, for good",
    ),
    ("sort", "sort [-r -n] [file...]   sort lines"),
    ("tail", "tail [-n N] [file...]    last lines"),
    (
        "touch",
        "touch file...            create a file, or update its time",
    ),
    ("uniq", "uniq [file...]           drop repeated lines"),
    ("unset", "unset NAME               remove a variable"),
    (
        "wc",
        "wc [-l -w -c] [file...]  count lines, words and bytes",
    ),
    (
        "which",
        "which name...            where a command comes from",
    ),
];

/// Every built-in, the ones here, the ones in `extra` and the ones in `more`.
pub fn all() -> impl Iterator<Item = &'static (&'static str, &'static str)> {
    COMMANDS
        .iter()
        .chain(super::extra::COMMANDS.iter())
        .chain(super::more::COMMANDS.iter())
        .chain(super::linux::COMMANDS.iter())
}

pub fn is_builtin(name: &str) -> bool {
    all().any(|(command, _)| *command == name)
}

/// What a command asks of the window, beyond its output.
#[derive(Clone, Copy, Debug, Default)]
pub struct Effects {
    pub clear: bool,
    pub exit: Option<i32>,
}

/// Where a built-in command reads and writes.
pub struct Io<'a> {
    pub input: Option<Vec<u8>>,
    pub out: &'a mut Vec<u8>,
    pub effects: &'a mut Effects,
}

pub(super) type Outcome = Result<i32, String>;

/// Run the built-in `args[0]`; errors go to `err`, the exit status comes back.
pub fn run(args: &[String], io: Io, err: &mut Vec<u8>, state: &mut State) -> i32 {
    let name = args[0].as_str();
    let rest = &args[1..];
    let outcome = match name {
        "cat" => cat(rest, io, state),
        "cd" => cd(rest, state),
        "clear" => {
            io.effects.clear = true;
            Ok(0)
        }
        "cp" => copy_or_move(rest, state, false),
        "echo" => echo(rest, io),
        "env" => {
            for (key, value) in &state.vars {
                say(io.out, &format!("{key}={value}"));
            }
            Ok(0)
        }
        "exit" => {
            let code = rest
                .first()
                .and_then(|code| code.parse().ok())
                .unwrap_or(state.status);
            io.effects.exit = Some(code);
            Ok(code)
        }
        "export" => export(rest, io, state),
        "grep" => grep(rest, io, state),
        "head" | "tail" => head_tail(rest, io, state, name == "head"),
        "help" => {
            say(io.out, "\x1b[1mGodShell commands\x1b[0m");
            let mut commands: Vec<_> = all().collect();
            commands.sort_by_key(|(name, _)| *name);
            for (_, usage) in commands {
                say(io.out, &format!("  {usage}"));
            }
            say(io.out, "\nAny other name runs the program found in PATH.");
            say(
                io.out,
                "Join commands with | && || ; and send output with > >> 2> 2>&1 <.",
            );
            say(io.out, "Press F7 to type a random word from the TempleOS vocabulary.");
            Ok(0)
        }
        "history" => {
            for (index, line) in state.history.iter().enumerate() {
                say(io.out, &format!("{:>5}  {line}", index + 1));
            }
            Ok(0)
        }
        "ls" => ls(rest, io, state),
        "mkdir" => mkdir(rest, state),
        "mv" => copy_or_move(rest, state, true),
        "pwd" => {
            say(io.out, &state.cwd.to_string_lossy());
            Ok(0)
        }
        "rm" => remove(rest, state),
        "sort" => sort(rest, io, state),
        "touch" => touch(rest, state),
        "uniq" => uniq(rest, io, state),
        "unset" => {
            for name in rest {
                let key = state.var_key(name);
                state.vars.remove(&key);
            }
            Ok(0)
        }
        "wc" => wc(rest, io, state),
        "which" => which(rest, io, state),
        _ => super::extra::run(name, rest, io, state),
    };
    outcome.unwrap_or_else(|message| {
        let _ = writeln!(err, "{name}: {message}");
        1
    })
}

pub(super) fn say(out: &mut Vec<u8>, line: &str) {
    out.extend_from_slice(line.as_bytes());
    out.push(b'\n');
}

/// Single-letter flags (`-la` is `l` and `a`), then the other arguments.
pub(super) fn split_flags(args: &[String]) -> (String, Vec<&String>) {
    let mut flags = String::new();
    let mut rest = Vec::new();
    let mut ended = false;
    for arg in args {
        let is_flag = arg.len() > 1
            && arg.starts_with('-')
            && !arg[1..].starts_with(|c: char| c.is_ascii_digit());
        if !ended && arg == "--" {
            ended = true;
        } else if !ended && is_flag {
            flags.push_str(&arg[1..]);
        } else {
            rest.push(arg);
        }
    }
    (flags, rest)
}

/// The text of the files named, or the input when there are none.
pub(super) fn text_of(files: &[&String], input: Option<Vec<u8>>, state: &State) -> Result<String, String> {
    if files.is_empty() {
        return Ok(String::from_utf8_lossy(&input.unwrap_or_default()).into_owned());
    }
    let mut text = String::new();
    for file in files {
        let bytes = fs::read(state.resolve(file)).map_err(|err| format!("{file}: {err}"))?;
        text.push_str(&String::from_utf8_lossy(&bytes));
    }
    Ok(text)
}

fn cat(args: &[String], io: Io, state: &State) -> Outcome {
    if args.is_empty() {
        io.out.extend(io.input.unwrap_or_default());
        return Ok(0);
    }
    for file in args {
        let bytes = fs::read(state.resolve(file)).map_err(|err| format!("{file}: {err}"))?;
        io.out.extend(bytes);
    }
    Ok(0)
}

fn cd(args: &[String], state: &mut State) -> Outcome {
    let target = match args.first().map(String::as_str) {
        None | Some("~") => home().ok_or("no home folder")?,
        Some("-") => PathBuf::from(state.var("OLDPWD").ok_or("no previous folder")?),
        Some(path) => state.resolve(path),
    };
    go(state, target)?;
    Ok(0)
}

/// Make `target` the current folder, remembering the old one as `OLDPWD`.
pub(super) fn go(state: &mut State, target: PathBuf) -> Result<(), String> {
    let target = target
        .canonicalize()
        .map_err(|err| format!("{}: {err}", target.display()))?;
    if !target.is_dir() {
        return Err(format!("{}: not a folder", target.display()));
    }
    let old = state.cwd.to_string_lossy().into_owned();
    state.vars.insert("OLDPWD".to_owned(), old);
    state.cwd = clean(target);
    Ok(())
}

fn echo(args: &[String], io: Io) -> Outcome {
    let newline = args.first().is_none_or(|first| first != "-n");
    let words = if newline { args } else { &args[1..] };
    io.out.extend_from_slice(words.join(" ").as_bytes());
    if newline {
        io.out.push(b'\n');
    }
    Ok(0)
}

fn export(args: &[String], io: Io, state: &mut State) -> Outcome {
    if args.is_empty() {
        for (key, value) in &state.vars {
            say(io.out, &format!("{key}={value}"));
        }
    }
    for arg in args {
        let (name, value) = arg
            .split_once('=')
            .ok_or_else(|| format!("{arg}: expected NAME=value"))?;
        let key = state.var_key(name);
        state.vars.insert(key, value.to_owned());
    }
    Ok(0)
}

fn grep(args: &[String], io: Io, state: &State) -> Outcome {
    let (flags, rest) = split_flags(args);
    let (pattern, files) = rest.split_first().ok_or("expected the text to look for")?;
    let ignore_case = flags.contains('i');
    let fold = |text: &str| {
        if ignore_case {
            text.to_ascii_lowercase()
        } else {
            text.to_owned()
        }
    };
    let needle = fold(pattern);
    let mut sources: Vec<(String, String)> = Vec::new();
    if files.is_empty() {
        sources.push((String::new(), text_of(&[], io.input, state)?));
    }
    for file in files {
        sources.push(((*file).clone(), text_of(&[file], None, state)?));
    }
    let named = sources.len() > 1;
    let mut count = 0;
    for (name, text) in &sources {
        for (number, line) in text.lines().enumerate() {
            let found = fold(line).find(&needle);
            if found.is_some() == flags.contains('v') {
                continue;
            }
            count += 1;
            if flags.contains('c') {
                continue;
            }
            let mut shown = String::new();
            if named {
                shown.push_str(&format!("\x1b[35m{name}\x1b[0m:"));
            }
            if flags.contains('n') {
                shown.push_str(&format!("\x1b[32m{}\x1b[0m:", number + 1));
            }
            match found {
                // ASCII folding keeps byte offsets, so the match can be lit up in place.
                Some(at) if !needle.is_empty() => {
                    let end = at + needle.len();
                    let (before, hit, after) = (&line[..at], &line[at..end], &line[end..]);
                    shown.push_str(&format!("{before}\x1b[1;31m{hit}\x1b[0m{after}"));
                }
                _ => shown.push_str(line),
            }
            say(io.out, &shown);
        }
    }
    if flags.contains('c') {
        say(io.out, &count.to_string());
    }
    Ok(if count > 0 { 0 } else { 1 })
}

fn head_tail(args: &[String], io: Io, state: &State, head: bool) -> Outcome {
    let mut count = 10;
    let mut files = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "-n" {
            let value = args.next().ok_or("expected a number after -n")?;
            count = value
                .parse()
                .map_err(|_| format!("{value}: not a number"))?;
        } else if let Some(number) = arg.strip_prefix('-').and_then(|number| number.parse().ok()) {
            count = number;
        } else {
            files.push(arg);
        }
    }
    let text = text_of(&files, io.input, state)?;
    let lines: Vec<&str> = text.lines().collect();
    let shown = if head {
        &lines[..count.min(lines.len())]
    } else {
        &lines[lines.len().saturating_sub(count)..]
    };
    for line in shown {
        say(io.out, line);
    }
    Ok(0)
}

/// How a file name shows in a listing, and its width: folders bold blue, programs green.
pub(super) fn styled_name(path: &Path, name: &str) -> (String, usize) {
    let meta = fs::symlink_metadata(path);
    let link = meta
        .as_ref()
        .is_ok_and(|meta| meta.file_type().is_symlink());
    let dir = path.is_dir();
    let program = !dir && is_program(path, meta.ok().as_ref());
    let width = name.chars().count() + usize::from(dir);
    let styled = if link {
        format!("\x1b[36m{name}\x1b[0m{}", if dir { "/" } else { "" })
    } else if dir {
        format!("\x1b[1;34m{name}\x1b[0m/")
    } else if program {
        format!("\x1b[32m{name}\x1b[0m")
    } else {
        name.to_owned()
    };
    (styled, width)
}

#[cfg(unix)]
fn is_program(_path: &Path, meta: Option<&fs::Metadata>) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.is_some_and(|meta| meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_program(path: &Path, _meta: Option<&fs::Metadata>) -> bool {
    let ext = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_lowercase());
    matches!(ext.as_deref(), Some("exe" | "bat" | "cmd" | "com" | "ps1"))
}

pub(super) fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "K", "M", "G", "T"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes}B")
    } else {
        format!("{size:.1}{}", UNITS[unit])
    }
}

/// Year, month and day of a number of days since 1970-01-01 (Howard Hinnant's algorithm).
pub(super) fn civil_date(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * shifted_month + 2) / 5 + 1) as u32;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

// shortcut: dates are UTC, std has no time zones; read the zone from the system if it matters.
fn date(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64);
    let (year, month, day) = civil_date(seconds.div_euclid(86_400));
    format!("{year}-{month:02}-{day:02}")
}

fn ls(args: &[String], io: Io, state: &State) -> Outcome {
    let (flags, paths) = split_flags(args);
    let (all, long) = (flags.contains('a'), flags.contains('l'));
    let dot = ".".to_owned();
    let paths = if paths.is_empty() { vec![&dot] } else { paths };
    let mut failed = false;
    for (index, typed) in paths.iter().enumerate() {
        let path = state.resolve(typed);
        let mut entries: Vec<(String, PathBuf)> = if path.is_dir() {
            match fs::read_dir(&path) {
                Ok(read) => read
                    .flatten()
                    .map(|entry| {
                        (
                            entry.file_name().to_string_lossy().into_owned(),
                            entry.path(),
                        )
                    })
                    .filter(|(name, _)| all || !name.starts_with('.'))
                    .collect(),
                Err(err) => {
                    let _ = writeln!(io.out, "ls: {typed}: {err}");
                    failed = true;
                    continue;
                }
            }
        } else if path.exists() {
            vec![((*typed).clone(), path.clone())]
        } else {
            let _ = writeln!(io.out, "ls: {typed}: no such file or folder");
            failed = true;
            continue;
        };
        entries.sort_by_key(|(name, _)| name.to_lowercase());
        if paths.len() > 1 {
            if index > 0 {
                io.out.push(b'\n');
            }
            say(io.out, &format!("\x1b[1m{typed}:\x1b[0m"));
        }
        let shown: Vec<(String, usize)> = entries
            .iter()
            .map(|(name, path)| styled_name(path, name))
            .collect();
        if long {
            for ((_, path), (styled, _)) in entries.iter().zip(&shown) {
                let meta = fs::metadata(path).ok();
                let kind = if path.is_dir() { "d" } else { "-" };
                let size = meta
                    .as_ref()
                    .filter(|meta| meta.is_file())
                    .map_or("-".to_owned(), |meta| human_size(meta.len()));
                let modified = meta
                    .and_then(|meta| meta.modified().ok())
                    .map_or("-".to_owned(), date);
                say(
                    io.out,
                    &format!("{kind}  {size:>7}  \x1b[2m{modified}\x1b[0m  {styled}"),
                );
            }
            continue;
        }
        // Columns filled top to bottom, as wide as the longest name.
        let width = shown.iter().map(|(_, width)| *width).max().unwrap_or(0) + 2;
        let per_row = (state.columns / width).max(1);
        let rows = shown.len().div_ceil(per_row);
        for row in 0..rows {
            let mut line = String::new();
            for column in 0..per_row {
                let Some((styled, visible)) = shown.get(column * rows + row) else {
                    break;
                };
                line.push_str(styled);
                if (column + 1) * rows + row < shown.len() {
                    line.push_str(&" ".repeat(width - visible));
                }
            }
            say(io.out, &line);
        }
    }
    Ok(i32::from(failed))
}

fn mkdir(args: &[String], state: &State) -> Outcome {
    let (flags, folders) = split_flags(args);
    if folders.is_empty() {
        return Err("expected a folder name".to_owned());
    }
    for folder in folders {
        let path = state.resolve(folder);
        let made = if flags.contains('p') {
            fs::create_dir_all(&path)
        } else {
            fs::create_dir(&path)
        };
        made.map_err(|err| format!("{folder}: {err}"))?;
    }
    Ok(0)
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    if from.is_dir() {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        fs::copy(from, to).map(|_| ())
    }
}

fn copy_or_move(args: &[String], state: &State, moving: bool) -> Outcome {
    let (flags, paths) = split_flags(args);
    let Some((target, sources)) = paths
        .split_last()
        .filter(|(_, sources)| !sources.is_empty())
    else {
        return Err("expected what to take and where to put it".to_owned());
    };
    let target = state.resolve(target);
    if sources.len() > 1 && !target.is_dir() {
        return Err(format!("{}: not a folder", target.display()));
    }
    for source in sources {
        let from = state.resolve(source);
        if !from.exists() {
            return Err(format!("{source}: no such file or folder"));
        }
        let to = if target.is_dir() {
            target.join(from.file_name().unwrap_or_default())
        } else {
            target.clone()
        };
        let done = if moving {
            // A move to another drive cannot rename: copy, then delete the original.
            fs::rename(&from, &to).or_else(|_| {
                copy_tree(&from, &to)?;
                if from.is_dir() {
                    fs::remove_dir_all(&from)
                } else {
                    fs::remove_file(&from)
                }
            })
        } else if from.is_dir() && !flags.contains('r') {
            return Err(format!("{source}: is a folder (use -r)"));
        } else {
            copy_tree(&from, &to)
        };
        done.map_err(|err| format!("{source}: {err}"))?;
    }
    Ok(0)
}

fn remove(args: &[String], state: &State) -> Outcome {
    let (flags, paths) = split_flags(args);
    let (recursive, force) = (
        flags.contains('r') || flags.contains('R'),
        flags.contains('f'),
    );
    if paths.is_empty() && !force {
        return Err("expected what to delete".to_owned());
    }
    for typed in paths {
        let path = state.resolve(typed);
        // Deleting a whole drive or the home folder is never what was meant.
        if let Ok(canonical) = path.canonicalize().map(clean)
            && (canonical.parent().is_none() || Some(&canonical) == home().as_ref())
        {
            return Err(format!("{typed}: refusing to delete this folder"));
        }
        let removed = if path.is_dir() {
            if !recursive {
                return Err(format!("{typed}: is a folder (use -r)"));
            }
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        };
        match removed {
            Err(err) if !(force && err.kind() == std::io::ErrorKind::NotFound) => {
                return Err(format!("{typed}: {err}"));
            }
            _ => {}
        }
    }
    Ok(0)
}

fn sort(args: &[String], io: Io, state: &State) -> Outcome {
    let (flags, files) = split_flags(args);
    let text = text_of(&files, io.input, state)?;
    let mut lines: Vec<&str> = text.lines().collect();
    if flags.contains('n') {
        let number = |line: &str| {
            line.split_whitespace()
                .next()
                .and_then(|first| first.parse::<f64>().ok())
                .unwrap_or(0.0)
        };
        lines.sort_by(|a, b| number(a).total_cmp(&number(b)));
    } else {
        lines.sort_unstable();
    }
    if flags.contains('r') {
        lines.reverse();
    }
    for line in lines {
        say(io.out, line);
    }
    Ok(0)
}

fn touch(args: &[String], state: &State) -> Outcome {
    if args.is_empty() {
        return Err("expected a file name".to_owned());
    }
    for typed in args {
        let file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(state.resolve(typed))
            .map_err(|err| format!("{typed}: {err}"))?;
        file.set_modified(SystemTime::now())
            .map_err(|err| format!("{typed}: {err}"))?;
    }
    Ok(0)
}

fn uniq(args: &[String], io: Io, state: &State) -> Outcome {
    let files: Vec<&String> = args.iter().collect();
    let text = text_of(&files, io.input, state)?;
    let mut last = None;
    for line in text.lines() {
        if last != Some(line) {
            say(io.out, line);
        }
        last = Some(line);
    }
    Ok(0)
}

fn wc(args: &[String], io: Io, state: &State) -> Outcome {
    let (flags, files) = split_flags(args);
    let text = text_of(&files, io.input, state)?;
    let counts = [
        ('l', text.lines().count()),
        ('w', text.split_whitespace().count()),
        ('c', text.len()),
    ];
    let shown: Vec<String> = counts
        .iter()
        .filter(|(flag, _)| flags.is_empty() || flags.contains(*flag))
        .map(|(_, count)| count.to_string())
        .collect();
    say(io.out, &shown.join("  "));
    Ok(0)
}

fn which(args: &[String], io: Io, state: &State) -> Outcome {
    let mut missing = false;
    for name in args {
        if is_builtin(name) {
            say(io.out, &format!("{name}: built into GodShell"));
        } else if let Some(path) = state.find_program(name) {
            say(io.out, &path.to_string_lossy());
        } else {
            say(io.out, &format!("{name}: not found"));
            missing = true;
        }
    }
    Ok(i32::from(missing))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_args(args: &[&str], input: &str, state: &mut State) -> (i32, String) {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let (mut out, mut err, mut effects) = (Vec::new(), Vec::new(), Effects::default());
        let io = Io {
            input: Some(input.as_bytes().to_vec()),
            out: &mut out,
            effects: &mut effects,
        };
        let status = run(&args, io, &mut err, state);
        out.extend(err);
        (status, String::from_utf8(out).unwrap())
    }

    #[test]
    fn text_commands() {
        let mut state = State::new();
        assert_eq!(
            run_args(&["echo", "a", "b"], "", &mut state),
            (0, "a b\n".into())
        );
        assert_eq!(run_args(&["sort"], "b\na\nc\n", &mut state).1, "a\nb\nc\n");
        assert_eq!(run_args(&["uniq"], "a\na\nb\n", &mut state).1, "a\nb\n");
        assert_eq!(
            run_args(&["head", "-n", "1"], "a\nb\n", &mut state).1,
            "a\n"
        );
        assert_eq!(run_args(&["tail", "-1"], "a\nb\n", &mut state).1, "b\n");
        assert_eq!(run_args(&["wc", "-l"], "a\nb\n", &mut state).1, "2\n");
        assert_eq!(
            run_args(&["grep", "-c", "x"], "x\ny\nx\n", &mut state).1,
            "2\n"
        );
        assert_eq!(run_args(&["grep", "z"], "x\n", &mut state).0, 1);
    }

    #[test]
    fn files_and_folders() {
        let root = std::env::temp_dir().join(format!("godshell-test-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let mut state = State::new();
        state.cwd = root.clone();
        assert_eq!(run_args(&["mkdir", "-p", "a/b"], "", &mut state).0, 0);
        assert_eq!(run_args(&["touch", "a/b/f.txt"], "", &mut state).0, 0);
        assert_eq!(run_args(&["cp", "-r", "a", "c"], "", &mut state).0, 0);
        assert!(root.join("c/b/f.txt").is_file());
        assert_eq!(run_args(&["mv", "c", "d"], "", &mut state).0, 0);
        assert!(root.join("d/b/f.txt").is_file());
        assert_eq!(run_args(&["rm", "d"], "", &mut state).0, 1);
        assert_eq!(run_args(&["rm", "-r", "d"], "", &mut state).0, 0);
        assert!(!root.join("d").exists());
        assert_eq!(run_args(&["cd", "a"], "", &mut state).0, 0);
        assert!(state.cwd.ends_with("a"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn dates() {
        assert_eq!(civil_date(0), (1970, 1, 1));
        assert_eq!(civil_date(20_381), (2025, 10, 20));
        assert_eq!(civil_date(-1), (1969, 12, 31));
    }
}
