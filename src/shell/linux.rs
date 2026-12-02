//! Linux commands that have no direct Windows equivalent, written in Rust so they behave
//! the same everywhere: checksums, `join`, `od`, `column`, `df`, `free`, `top`, `pgrep`,
//! `pkill`, `killall`, `id`, `groups`, `who`, `users`, `alias`, `read`, `man`, `nice`,
//! `renice`, `nohup`, `exec`, `source`, `eval` and the job-control names.

use std::collections::BTreeMap;
use std::fs;
use std::process::Command;

use md5::Md5;
use sha1_smol::Sha1;
use sha2::{Digest, Sha256};
use sysinfo::{Disks, Signal, System};

use super::State;
use super::builtins::{Io, Outcome, say, text_of};

/// What `help` says about each command here.
pub const COMMANDS: &[(&str, &str)] = &[
    ("alias", "alias [name=value...]  list or set command shortcuts"),
    ("bg", "bg [job]                 resume a job in the background"),
    (
        "column",
        "column [-t] [-s SEP] [file...]  lay text out in columns",
    ),
    ("df", "df [-h] [path...]       show disk space"),
    ("eval", "eval ARG...              run the arguments as a command"),
    (
        "exec",
        "exec command [args...]  run a command and close the shell",
    ),
    ("fg", "fg [job]                 bring a job to the foreground"),
    ("free", "free [-h]                show memory"),
    ("groups", "groups [user]           the groups of a user"),
    ("id", "id [user]               the user and group ids"),
    (
        "join",
        "join [-t CHAR] [-1 N] [-2 N] file1 file2  join lines on a field",
    ),
    ("jobs", "jobs                    list background jobs"),
    (
        "killall",
        "killall [-9] name...     stop every program with a name",
    ),
    ("man", "man command...          show a command's manual"),
    ("md5sum", "md5sum [file...]        print MD5 checksums"),
    (
        "nice",
        "nice [-n N] command [args...]  run a command with a nice value",
    ),
    (
        "nohup",
        "nohup command [args...]  run a command immune to hangup",
    ),
    (
        "od",
        "od [-A d|o|x] [-t TYPE] [-N N] [file...]  dump bytes",
    ),
    ("pgrep", "pgrep [-f] [-x] [-l] pattern  find processes"),
    ("pkill", "pkill [-9] [-f] [-x] pattern  stop processes"),
    ("read", "read [-r] NAME...       read a line into variables"),
    ("renice", "renice [-n] N pid...     change a process's nice value"),
    ("sha1sum", "sha1sum [file...]       print SHA-1 checksums"),
    ("sha256sum", "sha256sum [file...]     print SHA-256 checksums"),
    ("source", "source FILE             run commands from a file"),
    ("top", "top [-n N]              show the busiest processes"),
    ("unalias", "unalias NAME... | -a    forget shortcuts"),
    ("users", "users                   the users logged in"),
    ("wait", "wait [pid...]           wait for a background job"),
    ("who", "who                     who is logged in"),
];

/// Run the built-in `name`, one of `COMMANDS`.
pub fn run(name: &str, args: &[String], io: Io, state: &mut State) -> Outcome {
    match name {
        "alias" => alias(args, io, state),
        "bg" => Err("no such job".to_owned()),
        "column" => column(args, io, state),
        "df" => df(args, io, state),
        "eval" | "source" => Err(format!("{name}: run it from the command line")),
        "exec" => exec(args, io, state),
        "fg" => Err("no such job".to_owned()),
        "free" => free(args, io, state),
        "groups" => groups(args, io, state),
        "id" => id(args, io, state),
        "join" => join(args, io, state),
        "jobs" => Ok(0),
        "killall" => killall(args, io, state),
        "man" => man(args, io, state),
        "md5sum" => checksum(args, io, state, Hash::Md5),
        "nice" => nice(args, io, state),
        "nohup" => nohup(args, io, state),
        "od" => od(args, io, state),
        "pgrep" => pgrep(args, io, state),
        "pkill" => pkill(args, io, state),
        "read" => read(args, io, state),
        "renice" => renice(args, io, state),
        "sha1sum" => checksum(args, io, state, Hash::Sha1),
        "sha256sum" => checksum(args, io, state, Hash::Sha256),
        "top" => top(args, io, state),
        "unalias" => unalias(args, io, state),
        "users" => users(args, io, state),
        "wait" => wait(args),
        "who" => who(args, io, state),
        _ => Err(format!("unknown built-in {name}")),
    }
}

// ---------------------------------------------------------------- checksums

enum Hash {
    Md5,
    Sha1,
    Sha256,
}

fn checksum(args: &[String], mut io: Io, state: &State, kind: Hash) -> Outcome {
    let mut files: Vec<&String> = Vec::new();
    for arg in args {
        if arg.starts_with('-') && arg.len() > 1 {
            return Err(format!("{arg}: unknown option"));
        }
        files.push(arg);
    }
    let mut targets: Vec<(String, Vec<u8>)> = Vec::new();
    if files.is_empty() {
        targets.push(("-".to_owned(), io.input.take().unwrap_or_default()));
    } else {
        for file in files {
            if file == "-" {
                targets.push(("-".to_owned(), io.input.take().unwrap_or_default()));
            } else {
                let bytes = fs::read(state.resolve(file)).map_err(|err| format!("{file}: {err}"))?;
                targets.push((file.clone(), bytes));
            }
        }
    }
    for (name, bytes) in targets {
        say(io.out, &format!("{}  {name}", digest(&kind, &bytes)));
    }
    Ok(0)
}

fn digest(kind: &Hash, bytes: &[u8]) -> String {
    match kind {
        Hash::Md5 => {
            let mut hasher = Md5::new();
            hasher.update(bytes);
            hex(hasher.finalize().as_slice())
        }
        Hash::Sha1 => {
            let mut hasher = Sha1::new();
            hasher.update(bytes);
            hasher.digest().to_string()
        }
        Hash::Sha256 => {
            let mut hasher = Sha256::new();
            hasher.update(bytes);
            hex(hasher.finalize().as_slice())
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

// ---------------------------------------------------------------- text

fn join(args: &[String], io: Io, state: &State) -> Outcome {
    let mut separator: Option<char> = None;
    let mut field1 = 1usize;
    let mut field2 = 1usize;
    let mut files: Vec<&String> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "-t" => {
                index += 1;
                separator = args.get(index).and_then(|value| value.chars().next());
            }
            "-1" => {
                index += 1;
                field1 = args
                    .get(index)
                    .and_then(|value| value.parse().ok())
                    .ok_or("expected a field after -1")?;
            }
            "-2" => {
                index += 1;
                field2 = args
                    .get(index)
                    .and_then(|value| value.parse().ok())
                    .ok_or("expected a field after -2")?;
            }
            option if option.starts_with('-') && option.len() > 1 => {
                return Err(format!("{option}: unknown option"));
            }
            _ => files.push(&args[index]),
        }
        index += 1;
    }
    if field1 == 0 || field2 == 0 {
        return Err("fields start at 1".to_owned());
    }
    if files.len() != 2 {
        return Err("expected two files".to_owned());
    }
    let left_text = text_of(&files[..1], None, state)?;
    let right_text = text_of(&files[1..], None, state)?;
    let split = |line: &str| -> Vec<String> {
        match separator {
            Some(sep) => line.split(sep).map(str::to_owned).collect(),
            None => line.split_whitespace().map(str::to_owned).collect(),
        }
    };
    let joined = separator
        .map(|sep| sep.to_string())
        .unwrap_or_else(|| " ".to_owned());
    let mut right: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for line in right_text.lines() {
        let fields = split(line);
        let Some(key) = fields.get(field2 - 1) else {
            continue;
        };
        let rest: Vec<String> = fields
            .iter()
            .enumerate()
            .filter(|(at, _)| *at != field2 - 1)
            .map(|(_, field)| field.clone())
            .collect();
        right
            .entry(key.clone())
            .or_default()
            .push(rest.join(&joined));
    }
    for line in left_text.lines() {
        let fields = split(line);
        let Some(key) = fields.get(field1 - 1) else {
            continue;
        };
        let Some(matches) = right.get(key) else {
            continue;
        };
        let rest: Vec<String> = fields
            .iter()
            .enumerate()
            .filter(|(at, _)| *at != field1 - 1)
            .map(|(_, field)| field.clone())
            .collect();
        let rest = rest.join(&joined);
        for match_line in matches {
            if rest.is_empty() {
                say(io.out, &format!("{key}{joined}{match_line}"));
            } else {
                say(io.out, &format!("{key}{joined}{rest}{joined}{match_line}"));
            }
        }
    }
    Ok(0)
}

fn od(args: &[String], mut io: Io, state: &State) -> Outcome {
    let mut offset_base = 'o';
    let mut kind = "o2";
    let mut limit: Option<usize> = None;
    let mut files: Vec<&String> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "-A" => {
                index += 1;
                offset_base = args
                    .get(index)
                    .and_then(|value| value.chars().next())
                    .unwrap_or('o');
            }
            "-t" => {
                index += 1;
                kind = args.get(index).map(String::as_str).unwrap_or("o2");
            }
            "-N" => {
                index += 1;
                limit = Some(
                    args.get(index)
                        .and_then(|value| value.parse().ok())
                        .ok_or("expected a number after -N")?,
                );
            }
            "-c" => kind = "c",
            "-v" => {}
            option if option.starts_with('-') && option.len() > 1 => {
                return Err(format!("{option}: unknown option"));
            }
            _ => files.push(&args[index]),
        }
        index += 1;
    }
    let mut bytes = Vec::new();
    if files.is_empty() {
        bytes = io.input.take().unwrap_or_default();
    } else {
        for file in files {
            let part = fs::read(state.resolve(file)).map_err(|err| format!("{file}: {err}"))?;
            bytes.extend(part);
        }
    }
    if let Some(limit) = limit {
        bytes.truncate(limit);
    }
    let width = match kind {
        "x1" | "o1" | "c" => 16,
        _ => 8,
    };
    for (line, chunk) in bytes.chunks(width).enumerate() {
        let offset = line * width;
        let mut cells = Vec::new();
        match kind {
            "c" => {
                for byte in chunk {
                    cells.push(display_byte(*byte));
                }
            }
            "x1" => {
                for byte in chunk {
                    cells.push(format!("{byte:02x}"));
                }
            }
            "o1" => {
                for byte in chunk {
                    cells.push(format!("{byte:03o}"));
                }
            }
            "x2" => {
                for pair in chunk.chunks(2) {
                    let value = u16::from_le_bytes([pair[0], *pair.get(1).unwrap_or(&0)]);
                    cells.push(format!("{value:04x}"));
                }
            }
            "o2" => {
                for pair in chunk.chunks(2) {
                    let value = u16::from_le_bytes([pair[0], *pair.get(1).unwrap_or(&0)]);
                    cells.push(format!("{value:06o}"));
                }
            }
            other => return Err(format!("{other}: unknown type")),
        }
        say(io.out, &format!("{} {}", offset_text(offset, offset_base), cells.join(" ")));
    }
    say(io.out, &offset_text(bytes.len(), offset_base));
    Ok(0)
}

fn offset_text(offset: usize, base: char) -> String {
    match base {
        'd' => format!("{offset:07}"),
        'x' => format!("{offset:06x}"),
        _ => format!("{offset:07o}"),
    }
}

fn display_byte(byte: u8) -> String {
    match byte {
        b'\n' => "\\n".to_owned(),
        b'\t' => "\\t".to_owned(),
        b'\r' => "\\r".to_owned(),
        0x20..=0x7e => format!(" {}", byte as char),
        _ => format!("{byte:03o}"),
    }
}

fn column(args: &[String], mut io: Io, state: &State) -> Outcome {
    let mut table = false;
    let mut separator: Option<String> = None;
    let mut files: Vec<&String> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "-t" | "--table" => table = true,
            "-s" | "--separator" => {
                index += 1;
                separator = Some(
                    args.get(index)
                        .cloned()
                        .ok_or("expected a separator after -s")?,
                );
            }
            option if option.starts_with('-') && option.len() > 1 => {
                return Err(format!("{option}: unknown option"));
            }
            _ => files.push(&args[index]),
        }
        index += 1;
    }
    let text = text_of(&files, io.input.take(), state)?;
    let lines: Vec<&str> = text.lines().filter(|line| !line.is_empty()).collect();
    let split = |line: &str| -> Vec<String> {
        match &separator {
            Some(sep) => line.split(sep.as_str()).map(str::to_owned).collect(),
            None => line.split_whitespace().map(str::to_owned).collect(),
        }
    };
    if table {
        let rows: Vec<Vec<String>> = lines.iter().map(|line| split(line)).collect();
        let count = rows.iter().map(Vec::len).max().unwrap_or(0);
        let mut widths = vec![0usize; count];
        for row in &rows {
            for (at, cell) in row.iter().enumerate() {
                widths[at] = widths[at].max(cell.chars().count());
            }
        }
        for row in &rows {
            let mut line = String::new();
            for (at, cell) in row.iter().enumerate() {
                if at > 0 {
                    line.push_str("  ");
                }
                line.push_str(cell);
                if at + 1 < row.len() {
                    let pad = widths[at].saturating_sub(cell.chars().count());
                    line.push_str(&" ".repeat(pad));
                }
            }
            say(io.out, &line);
        }
    } else {
        let width = state.columns.max(20);
        let cell = lines.iter().map(|line| line.chars().count()).max().unwrap_or(0) + 2;
        let per_row = (width / cell.max(1)).max(1);
        let rows = lines.len().div_ceil(per_row);
        for row in 0..rows {
            let mut line = String::new();
            for at in 0..per_row {
                let index = at * rows + row;
                let Some(item) = lines.get(index) else {
                    continue;
                };
                line.push_str(item);
                if at + 1 < per_row && index + rows < lines.len() {
                    let pad = cell.saturating_sub(item.chars().count());
                    line.push_str(&" ".repeat(pad));
                }
            }
            say(io.out, &line);
        }
    }
    Ok(0)
}

// ---------------------------------------------------------------- system

fn df(args: &[String], io: Io, _state: &State) -> Outcome {
    let mut human = false;
    for arg in args {
        match arg.as_str() {
            "-h" | "--human-readable" => human = true,
            "-k" | "-m" | "-g" | "-b" => {}
            other if other.starts_with('-') => return Err(format!("{other}: unknown option")),
            _ => {}
        }
    }
    let disks = Disks::new_with_refreshed_list();
    say(
        io.out,
        "Filesystem        1K-blocks       Used  Available Use% Mounted on",
    );
    let mut list: Vec<_> = disks.list().iter().collect();
    list.sort_by_key(|disk| disk.mount_point().to_path_buf());
    for disk in list {
        let total = disk.total_space();
        let available = disk.available_space();
        let used = total.saturating_sub(available);
        let percent = if total == 0 { 0 } else { used * 100 / total };
        let (total, used, available) = if human {
            (human_size(total), human_size(used), human_size(available))
        } else {
            (
                (total / 1024).to_string(),
                (used / 1024).to_string(),
                (available / 1024).to_string(),
            )
        };
        say(
            io.out,
            &format!(
                "{:<16} {:>10} {:>10} {:>10} {:>3}% {}",
                disk.name().to_string_lossy(),
                total,
                used,
                available,
                percent,
                disk.mount_point().display()
            ),
        );
    }
    Ok(0)
}

fn free(args: &[String], io: Io, _state: &State) -> Outcome {
    let mut human = false;
    let mut divisor = 1024u64;
    for arg in args {
        match arg.as_str() {
            "-h" | "--human" => human = true,
            "-b" => divisor = 1,
            "-k" => divisor = 1024,
            "-m" => divisor = 1024 * 1024,
            "-g" => divisor = 1024 * 1024 * 1024,
            other if other.starts_with('-') => return Err(format!("{other}: unknown option")),
            _ => {}
        }
    }
    let mut system = System::new();
    system.refresh_memory();
    let show = |bytes: u64| {
        if human {
            human_size(bytes)
        } else {
            (bytes / divisor).to_string()
        }
    };
    say(
        io.out,
        &format!(
            "{:>8} {:>12} {:>12} {:>12} {:>12} {:>12} {:>12}",
            "", "total", "used", "free", "shared", "buff/cache", "available"
        ),
    );
    say(
        io.out,
        &format!(
            "{:>8} {:>12} {:>12} {:>12} {:>12} {:>12} {:>12}",
            "Mem:",
            show(system.total_memory()),
            show(system.used_memory()),
            show(system.free_memory()),
            show(0),
            show(0),
            show(system.available_memory())
        ),
    );
    say(
        io.out,
        &format!(
            "{:>8} {:>12} {:>12} {:>12}",
            "Swap:",
            show(system.total_swap()),
            show(system.used_swap()),
            show(system.free_swap())
        ),
    );
    Ok(0)
}

fn top(args: &[String], io: Io, _state: &State) -> Outcome {
    let mut count = 20usize;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "-n" => {
                index += 1;
                count = args
                    .get(index)
                    .and_then(|value| value.parse().ok())
                    .ok_or("expected a number after -n")?;
            }
            "-b" => {}
            "-d" => {
                index += 1;
            }
            other if other.starts_with('-') => return Err(format!("{other}: unknown option")),
            _ => {}
        }
        index += 1;
    }
    let system = System::new_all();
    say(
        io.out,
        &format!(
            "top - {} processes, {} seconds up",
            system.processes().len(),
            System::uptime()
        ),
    );
    say(
        io.out,
        &format!(
            "Mem: {} used of {}, {} free",
            human_size(system.used_memory()),
            human_size(system.total_memory()),
            human_size(system.free_memory())
        ),
    );
    say(io.out, "");
    say(
        io.out,
        &format!("{:>7} {:>10} {:>5} {}", "PID", "MEM", "CPU%", "COMMAND"),
    );
    let mut processes: Vec<&sysinfo::Process> = system.processes().values().collect();
    processes.sort_by_key(|process| std::cmp::Reverse(process.memory()));
    for process in processes.into_iter().take(count) {
        let command = if process.cmd().is_empty() {
            process.name().to_string_lossy().into_owned()
        } else {
            process
                .cmd()
                .iter()
                .map(|part| part.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" ")
        };
        say(
            io.out,
            &format!(
                "{:>7} {:>10} {:>5.1} {}",
                process.pid().as_u32(),
                human_size(process.memory()),
                process.cpu_usage(),
                command
            ),
        );
    }
    Ok(0)
}

fn pgrep(args: &[String], io: Io, _state: &State) -> Outcome {
    let mut full = false;
    let mut exact = false;
    let mut list = false;
    let mut pattern = None;
    for arg in args {
        match arg.as_str() {
            "-f" | "--full" => full = true,
            "-x" | "--exact" => exact = true,
            "-l" | "--list-name" => list = true,
            option if option.starts_with('-') => return Err(format!("{option}: unknown option")),
            _ => pattern = Some(arg.clone()),
        }
    }
    let pattern = pattern.ok_or("expected a pattern")?;
    let system = System::new_all();
    let found = matching(&system, &pattern, full, exact);
    for (pid, name) in &found {
        if list {
            say(io.out, &format!("{pid} {name}"));
        } else {
            say(io.out, &pid.to_string());
        }
    }
    Ok(if found.is_empty() { 1 } else { 0 })
}

fn pkill(args: &[String], mut _io: Io, _state: &State) -> Outcome {
    let (force, full, exact, pattern) = kill_options(args)?;
    let system = System::new_all();
    let mut killed = 0;
    for process in system.processes().values() {
        if !matches(process, &pattern, full, exact) {
            continue;
        }
        let result = if force {
            process.kill_with(Signal::Kill)
        } else {
            process.kill_with(Signal::Term)
        };
        if result.unwrap_or_else(|| process.kill()) {
            killed += 1;
        }
    }
    Ok(if killed == 0 { 1 } else { 0 })
}

fn killall(args: &[String], mut _io: Io, _state: &State) -> Outcome {
    let mut force = false;
    let mut names: Vec<&String> = Vec::new();
    for arg in args {
        match arg.as_str() {
            "-9" | "-KILL" | "--signal=KILL" => force = true,
            "-TERM" | "--signal=TERM" => force = false,
            option if option.starts_with('-') => return Err(format!("{option}: unknown option")),
            _ => names.push(arg),
        }
    }
    if names.is_empty() {
        return Err("expected a name".to_owned());
    }
    let system = System::new_all();
    let mut killed = 0;
    for process in system.processes().values() {
        let name = process.name().to_string_lossy();
        if !names.iter().any(|wanted| **wanted == *name) {
            continue;
        }
        let result = if force {
            process.kill_with(Signal::Kill)
        } else {
            process.kill_with(Signal::Term)
        };
        if result.unwrap_or_else(|| process.kill()) {
            killed += 1;
        }
    }
    Ok(if killed == 0 { 1 } else { 0 })
}

fn kill_options(args: &[String]) -> Result<(bool, bool, bool, String), String> {
    let mut force = false;
    let mut full = false;
    let mut exact = false;
    let mut pattern = None;
    for arg in args {
        match arg.as_str() {
            "-9" | "-KILL" | "--signal=KILL" => force = true,
            "-TERM" | "--signal=TERM" => force = false,
            "-f" | "--full" => full = true,
            "-x" | "--exact" => exact = true,
            option if option.starts_with('-') => return Err(format!("{option}: unknown option")),
            _ => pattern = Some(arg.clone()),
        }
    }
    let pattern = pattern.ok_or("expected a pattern")?;
    Ok((force, full, exact, pattern))
}

fn matching(system: &System, pattern: &str, full: bool, exact: bool) -> Vec<(u32, String)> {
    let mut found: Vec<(u32, String)> = system
        .processes()
        .values()
        .filter(|process| matches(process, pattern, full, exact))
        .map(|process| {
            (
                process.pid().as_u32(),
                process.name().to_string_lossy().into_owned(),
            )
        })
        .collect();
    found.sort();
    found
}

fn matches(process: &sysinfo::Process, pattern: &str, full: bool, exact: bool) -> bool {
    let haystack = if full {
        process
            .cmd()
            .iter()
            .map(|part| part.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        process.name().to_string_lossy().into_owned()
    };
    if exact {
        haystack == pattern
    } else {
        haystack.contains(pattern)
    }
}

// ---------------------------------------------------------------- user and group

#[cfg(unix)]
fn id(_args: &[String], io: Io, _state: &State) -> Outcome {
    let uid = unsafe { libc::getuid() };
    let gid = unsafe { libc::getgid() };
    let users = sysinfo::Users::new_with_refreshed_list();
    let groups = sysinfo::Groups::new_with_refreshed_list();
    let user_name = users
        .list()
        .iter()
        .find(|user| *user.id() == uid)
        .map(|user| user.name().to_owned())
        .unwrap_or_else(|| uid.to_string());
    let group_name = |id: u32| {
        groups
            .list()
            .iter()
            .find(|group| *group.id() == id)
            .map(|group| group.name().to_owned())
            .unwrap_or_else(|| id.to_string())
    };
    let mut gids = vec![0 as libc::gid_t; 32];
    let count = unsafe { libc::getgroups(gids.len() as i32, gids.as_mut_ptr()) };
    if count >= 0 {
        gids.truncate(count as usize);
    } else {
        gids = vec![gid];
    }
    let list: Vec<String> = gids
        .iter()
        .map(|id| format!("{id}({})", group_name(*id)))
        .collect();
    say(
        io.out,
        &format!(
            "uid={uid}({user_name}) gid={gid}({}) groups={}",
            group_name(gid),
            list.join(",")
        ),
    );
    Ok(0)
}

#[cfg(windows)]
fn id(_args: &[String], io: Io, _state: &State) -> Outcome {
    let user = std::env::var("USERNAME").unwrap_or_default();
    let domain = std::env::var("USERDOMAIN").unwrap_or_default();
    say(io.out, &format!("{domain}\\{user}"));
    Ok(0)
}

#[cfg(unix)]
fn groups(_args: &[String], io: Io, _state: &State) -> Outcome {
    let groups = sysinfo::Groups::new_with_refreshed_list();
    let mut gids = vec![0 as libc::gid_t; 32];
    let count = unsafe { libc::getgroups(gids.len() as i32, gids.as_mut_ptr()) };
    if count >= 0 {
        gids.truncate(count as usize);
    } else {
        gids = vec![unsafe { libc::getgid() }];
    }
    let names: Vec<String> = gids
        .iter()
        .map(|id| {
            groups
                .list()
                .iter()
                .find(|group| *group.id() == *id)
                .map(|group| group.name().to_owned())
                .unwrap_or_else(|| id.to_string())
        })
        .collect();
    say(io.out, &names.join(" "));
    Ok(0)
}

#[cfg(windows)]
fn groups(_args: &[String], io: Io, _state: &State) -> Outcome {
    let output = Command::new("whoami")
        .arg("/groups")
        .output()
        .map_err(|err| format!("whoami: {err}"))?;
    io.out
        .extend_from_slice(String::from_utf8_lossy(&output.stdout).as_bytes());
    Ok(output.status.code().unwrap_or(1))
}

fn who(_args: &[String], io: Io, _state: &State) -> Outcome {
    let mut command = Command::new(if cfg!(windows) { "query" } else { "who" });
    if cfg!(windows) {
        command.arg("user");
    }
    let output = command.output().map_err(|err| format!("who: {err}"))?;
    io.out
        .extend_from_slice(String::from_utf8_lossy(&output.stdout).as_bytes());
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(if message.is_empty() {
            "no one is logged in".to_owned()
        } else {
            message
        });
    }
    Ok(0)
}

#[cfg(not(windows))]
fn users(_args: &[String], io: Io, _state: &State) -> Outcome {
    let output = Command::new("users")
        .output()
        .map_err(|err| format!("users: {err}"))?;
    io.out.extend_from_slice(&output.stdout);
    Ok(output.status.code().unwrap_or(1))
}

#[cfg(windows)]
fn users(_args: &[String], io: Io, _state: &State) -> Outcome {
    let output = Command::new("query")
        .arg("user")
        .output()
        .map_err(|err| format!("query: {err}"))?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut names: Vec<&str> = Vec::new();
    for line in text.lines().skip(1) {
        let Some(name) = line.split_whitespace().next() else {
            continue;
        };
        let name = name.trim_start_matches('>');
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    say(io.out, &names.join(" "));
    Ok(if names.is_empty() { 1 } else { 0 })
}

// ---------------------------------------------------------------- processes

fn nice(args: &[String], io: Io, state: &State) -> Outcome {
    let mut amount = 10i32;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "-n" {
            index += 1;
            amount = args
                .get(index)
                .and_then(|value| value.parse().ok())
                .ok_or("expected a number after -n")?;
        } else if arg.starts_with('-')
            && arg.len() > 1
            && arg[1..].chars().all(|c| c.is_ascii_digit())
        {
            amount = arg[1..].parse().map_err(|_| format!("{arg}: not a number"))?;
        } else {
            break;
        }
        index += 1;
    }
    let Some(program) = args.get(index) else {
        return Err("expected a command".to_owned());
    };
    let path = state
        .find_program(program)
        .ok_or_else(|| format!("{program}: not found"))?;
    let mut command = Command::new(path);
    command
        .args(&args[index + 1..])
        .current_dir(&state.cwd)
        .env_clear()
        .envs(&state.vars);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            command.pre_exec(move || {
                libc::setpriority(libc::PRIO_PROCESS, 0, amount);
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let class = if amount > 0 {
            0x0000_4000
        } else if amount < 0 {
            0x0000_8000
        } else {
            0x0000_0020
        };
        command.creation_flags(class | 0x0800_0000);
    }
    run_capture(command, program, io)
}

fn renice(args: &[String], io: Io, _state: &State) -> Outcome {
    let mut index = 0;
    if args.first().map(String::as_str) == Some("-n") {
        index = 1;
    }
    let Some(amount) = args.get(index).and_then(|value| value.parse::<i32>().ok()) else {
        return Err("expected a priority".to_owned());
    };
    index += 1;
    let pids: Vec<u32> = args[index..]
        .iter()
        .filter_map(|value| value.parse().ok())
        .collect();
    if pids.is_empty() {
        return Err("expected a process id".to_owned());
    }
    #[cfg(unix)]
    for pid in &pids {
        let result = unsafe { libc::setpriority(libc::PRIO_PROCESS, *pid, amount) };
        if result != 0 {
            return Err(format!("{pid}: cannot change the priority"));
        }
    }
    #[cfg(windows)]
    for pid in &pids {
        set_windows_priority(*pid, amount)?;
    }
    say(
        io.out,
        &format!(
            "{}: priority set to {amount}",
            pids.iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ),
    );
    Ok(0)
}

#[cfg(windows)]
fn set_windows_priority(pid: u32, amount: i32) -> Result<(), String> {
    use std::ffi::c_void;

    type Handle = *mut c_void;

    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
        fn SetPriorityClass(handle: Handle, class: u32) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
    }

    const PROCESS_SET_INFORMATION: u32 = 0x0200;
    let class = if amount <= -15 {
        0x0000_0080
    } else if amount < 0 {
        0x0000_8000
    } else if amount == 0 {
        0x0000_0020
    } else if amount < 10 {
        0x0000_4000
    } else {
        0x0000_0040
    };
    unsafe {
        let handle = OpenProcess(PROCESS_SET_INFORMATION, 0, pid);
        if handle.is_null() {
            return Err(format!("{pid}: cannot open the process"));
        }
        let ok = SetPriorityClass(handle, class) != 0;
        CloseHandle(handle);
        if ok {
            Ok(())
        } else {
            Err(format!("{pid}: cannot change the priority"))
        }
    }
}

fn nohup(args: &[String], io: Io, state: &State) -> Outcome {
    let Some(program) = args.first() else {
        return Err("expected a command".to_owned());
    };
    let path = state
        .find_program(program)
        .ok_or_else(|| format!("{program}: not found"))?;
    let mut command = Command::new(path);
    command
        .args(&args[1..])
        .current_dir(&state.cwd)
        .env_clear()
        .envs(&state.vars);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            command.pre_exec(|| {
                libc::signal(libc::SIGHUP, libc::SIG_IGN);
                Ok(())
            });
        }
    }
    run_capture(command, program, io)
}

fn exec(args: &[String], io: Io, state: &State) -> Outcome {
    let Some(program) = args.first() else {
        return Ok(0);
    };
    let path = state
        .find_program(program)
        .ok_or_else(|| format!("{program}: not found"))?;
    let mut command = Command::new(path);
    command
        .args(&args[1..])
        .current_dir(&state.cwd)
        .env_clear()
        .envs(&state.vars);
    hide(&mut command);
    let output = command
        .output()
        .map_err(|err| format!("{program}: {err}"))?;
    io.out
        .extend_from_slice(String::from_utf8_lossy(&output.stdout).as_bytes());
    io.out
        .extend_from_slice(String::from_utf8_lossy(&output.stderr).as_bytes());
    let status = output.status.code().unwrap_or(1);
    io.effects.exit = Some(status);
    Ok(status)
}

fn wait(args: &[String]) -> Outcome {
    if args.is_empty() {
        Ok(0)
    } else {
        Err(format!("{}: no such job", args[0]))
    }
}

// ---------------------------------------------------------------- shell state

fn alias(args: &[String], io: Io, state: &mut State) -> Outcome {
    if args.is_empty() {
        for (name, value) in &state.aliases {
            say(io.out, &format!("alias {name}='{value}'"));
        }
        return Ok(0);
    }
    for arg in args {
        if let Some((name, value)) = arg.split_once('=') {
            state.aliases.insert(name.to_owned(), value.to_owned());
        } else if let Some(value) = state.aliases.get(arg) {
            say(io.out, &format!("alias {arg}='{value}'"));
        } else {
            return Err(format!("{arg}: not found"));
        }
    }
    Ok(0)
}

fn unalias(args: &[String], _io: Io, state: &mut State) -> Outcome {
    if args.is_empty() {
        return Err("expected a name".to_owned());
    }
    for arg in args {
        if arg == "-a" {
            state.aliases.clear();
        } else {
            state.aliases.remove(arg);
        }
    }
    Ok(0)
}

fn read(args: &[String], mut io: Io, state: &mut State) -> Outcome {
    let mut raw = false;
    let mut names: Vec<&String> = Vec::new();
    for arg in args {
        if arg == "-r" {
            raw = true;
        } else if arg.starts_with('-') && arg.len() > 1 {
            return Err(format!("{arg}: unknown option"));
        } else {
            names.push(arg);
        }
    }
    if names.is_empty() {
        return Err("expected a variable name".to_owned());
    }
    let input = io.input.take().unwrap_or_default();
    let text = String::from_utf8_lossy(&input);
    let Some(line) = text.lines().next() else {
        return Ok(1);
    };
    let line = if raw {
        line.to_owned()
    } else {
        unescape(line)
    };
    let mut rest = line.trim();
    for (at, name) in names.iter().enumerate() {
        let value = if at + 1 == names.len() {
            rest.to_owned()
        } else {
            let mut parts = rest.splitn(2, char::is_whitespace);
            let first = parts.next().unwrap_or_default().to_owned();
            rest = parts.next().unwrap_or_default().trim_start();
            first
        };
        state.vars.insert((*name).clone(), value);
    }
    Ok(0)
}

fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(character) = chars.next() {
        if character == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(character);
        }
    }
    out
}

fn man(args: &[String], io: Io, _state: &State) -> Outcome {
    if args.is_empty() {
        return Err("expected a command".to_owned());
    }
    let mut status = 0;
    for name in args {
        if let Some((_, usage)) = super::builtins::all().find(|(command, _)| *command == name.as_str())
        {
            say(io.out, usage);
            continue;
        }
        #[cfg(unix)]
        {
            let output = Command::new("man")
                .arg(name)
                .output()
                .map_err(|err| format!("man: {err}"))?;
            io.out
                .extend_from_slice(String::from_utf8_lossy(&output.stdout).as_bytes());
            if !output.status.success() {
                status = output.status.code().unwrap_or(1);
            }
        }
        #[cfg(windows)]
        {
            say(io.out, &format!("{name}: no manual entry"));
            status = 1;
        }
    }
    Ok(status)
}

// ---------------------------------------------------------------- helpers

fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "K", "M", "G", "T", "P"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes}B")
    } else {
        format!("{value:.1}{}", UNITS[unit])
    }
}

fn run_capture(mut command: Command, program: &str, io: Io) -> Outcome {
    let output = command
        .output()
        .map_err(|err| format!("{program}: {err}"))?;
    io.out
        .extend_from_slice(String::from_utf8_lossy(&output.stdout).as_bytes());
    io.out
        .extend_from_slice(String::from_utf8_lossy(&output.stderr).as_bytes());
    Ok(output.status.code().unwrap_or(1))
}

fn hide(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = command;
    }
}

#[cfg(test)]
mod tests {
    use super::super::builtins::Effects;
    use super::*;

    fn run_args(args: &[&str], input: &str, state: &mut State) -> (i32, String) {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let (mut out, mut effects) = (Vec::new(), Effects::default());
        let io = Io {
            input: Some(input.as_bytes().to_vec()),
            out: &mut out,
            effects: &mut effects,
        };
        let status = run(&args[0], &args[1..], io, state).unwrap_or(1);
        (status, String::from_utf8_lossy(&out).into_owned())
    }

    #[test]
    fn checksums_match_the_known_vectors() {
        assert_eq!(
            digest(&Hash::Md5, b""),
            "d41d8cd98f00b204e9800998ecf8427e"
        );
        assert_eq!(
            digest(&Hash::Sha1, b"abc"),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            digest(&Hash::Sha256, b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn join_matches_lines_on_a_field() {
        let root = std::env::temp_dir().join(format!("godshell-join-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.txt"), "1 one\n2 two\n").unwrap();
        fs::write(root.join("b.txt"), "1 un\n2 deux\n").unwrap();
        let mut state = State::new();
        state.cwd = root.clone();
        let (status, text) = run_args(&["join", "a.txt", "b.txt"], "", &mut state);
        assert_eq!(status, 0);
        assert_eq!(text, "1 one un\n2 two deux\n");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn od_dumps_bytes() {
        let mut state = State::new();
        let (status, text) = run_args(&["od", "-A", "d", "-t", "x1"], "hi", &mut state);
        assert_eq!(status, 0);
        assert!(text.starts_with("0000000 68 69"), "{text}");
    }

    #[test]
    fn column_aligns_tables() {
        let mut state = State::new();
        let (status, text) = run_args(&["column", "-t"], "a bb\nccc d\n", &mut state);
        assert_eq!(status, 0);
        assert_eq!(text, "a    bb\nccc  d\n");
    }

    #[test]
    fn read_fills_variables() {
        let mut state = State::new();
        let (status, _) = run_args(&["read", "A", "B"], "one two three\n", &mut state);
        assert_eq!(status, 0);
        assert_eq!(state.vars.get("A").map(String::as_str), Some("one"));
        assert_eq!(state.vars.get("B").map(String::as_str), Some("two three"));
    }

    #[test]
    fn alias_remembers_and_lists() {
        let mut state = State::new();
        let (status, _) = run_args(&["alias", "ll=ls -l"], "", &mut state);
        assert_eq!(status, 0);
        assert_eq!(state.aliases.get("ll").map(String::as_str), Some("ls -l"));
        let (status, text) = run_args(&["alias"], "", &mut state);
        assert_eq!(status, 0);
        assert_eq!(text, "alias ll='ls -l'\n");
        let (status, _) = run_args(&["unalias", "ll"], "", &mut state);
        assert_eq!(status, 0);
        assert!(state.aliases.is_empty());
    }

    #[test]
    fn every_command_is_wired_up() {
        let mut state = State::new();
        for (name, _) in COMMANDS {
            let args = vec![(*name).to_owned()];
            let (mut out, mut effects) = (Vec::new(), Effects::default());
            let io = Io {
                input: Some(Vec::new()),
                out: &mut out,
                effects: &mut effects,
            };
            if let Err(message) = run(&args[0], &args[1..], io, &mut state) {
                assert!(!message.contains("unknown built-in"), "{name} is not wired up");
            }
            assert!(super::super::builtins::is_builtin(name));
        }
    }

    #[test]
    fn disk_and_memory_commands_answer() {
        let mut state = State::new();
        let (status, text) = run_args(&["df"], "", &mut state);
        assert_eq!(status, 0);
        assert!(text.contains("Filesystem"), "{text}");
        let (status, text) = run_args(&["free"], "", &mut state);
        assert_eq!(status, 0);
        assert!(text.contains("Mem:"), "{text}");
        let (status, text) = run_args(&["top", "-n", "3"], "", &mut state);
        assert_eq!(status, 0);
        assert!(text.contains("PID"), "{text}");
    }
}
