//! More built-ins, under their Linux names, written in Rust so they behave the same on
//! Windows, Linux and macOS: `seq`, `nl`, `tac`, `paste`, `fold`, `expand`, `truncate`,
//! `unlink`, `shred`, `mktemp`, `split`, `shuf`, `dd`, `printf`, `test`, `base64`, `file`,
//! `xxd`, `whereis`, `xargs`, `timeout`, `chown` and `chgrp`.

use std::fs;
use std::io::{Seek, SeekFrom, Write as _};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::State;
use super::builtins::{Io, Outcome, say, text_of};

/// What `help` says about each command here.
pub const COMMANDS: &[(&str, &str)] = &[
    (
        "base64",
        "base64 [-d] [-w N] [file...]  encode or decode base64",
    ),
    (
        "chgrp",
        "chgrp [-R] gid path...    change a group (numeric id)",
    ),
    (
        "chown",
        "chown [-R] uid[:gid] path...  change an owner (numeric ids)",
    ),
    (
        "dd",
        "dd [if=FILE] [of=FILE] [bs=N] [count=N] [skip=N] [seek=N]",
    ),
    ("expand", "expand [-t N] [file...]  turn tabs into spaces"),
    ("file", "file file...            guess what a file is"),
    ("fold", "fold [-w N] [file...]    wrap lines at a width"),
    (
        "mktemp",
        "mktemp [-d] [-p DIR] [template]  make a unique temp name",
    ),
    (
        "nl",
        "nl [-b a|t|n] [-w N] [-s STR] [file...]  number lines",
    ),
    (
        "paste",
        "paste [-d LIST] [-s] [file...]  merge lines of files",
    ),
    ("printf", "printf FORMAT [ARG...]  print a formatted string"),
    ("seq", "seq [FIRST [STEP]] LAST  print a sequence of numbers"),
    (
        "shred",
        "shred [-n N] [-u] file...  overwrite a file, then remove it",
    ),
    ("shuf", "shuf [-e] [-n N] [file...]  shuffle lines"),
    (
        "split",
        "split [-l N] [-b SIZE] [file [prefix]]  split a file",
    ),
    ("tac", "tac [file...]            print lines in reverse"),
    ("test", "test EXPR                check a condition"),
    ("[", "[ EXPR ]                 check a condition"),
    (
        "timeout",
        "timeout DURATION command [args...]  stop a command after a while",
    ),
    ("truncate", "truncate -s SIZE file...  set a file's size"),
    ("unlink", "unlink file              remove one file"),
    (
        "whereis",
        "whereis name...          where a command and its manual are",
    ),
    (
        "xargs",
        "xargs [-0] [-n N] [command [args...]]  run a command on input",
    ),
    ("xxd", "xxd [-l N] [file...]     hex dump"),
];

/// Run the built-in `name`, one of `COMMANDS`.
pub fn run(name: &str, args: &[String], io: Io, state: &mut State) -> Outcome {
    match name {
        "base64" => base64(args, io, state),
        "chgrp" => chown(args, state, true),
        "chown" => chown(args, state, false),
        "dd" => dd(args, io, state),
        "expand" => expand(args, io, state),
        "file" => file(args, io, state),
        "fold" => fold(args, io, state),
        "mktemp" => mktemp(args, io, state),
        "nl" => nl(args, io, state),
        "paste" => paste(args, io, state),
        "printf" => printf(args, io),
        "seq" => seq(args, io),
        "shred" => shred(args, state),
        "shuf" => shuf(args, io, state),
        "split" => split(args, io, state),
        "tac" => tac(args, io, state),
        "test" => test(args, state, false),
        "[" => test(args, state, true),
        "timeout" => timeout(args, state),
        "truncate" => truncate(args, state),
        "unlink" => unlink(args, state),
        "whereis" => whereis(args, io, state),
        "xargs" => xargs(args, io, state),
        "xxd" => xxd(args, io, state),
        _ => super::linux::run(name, args, io, state),
    }
}

// ---------------------------------------------------------------- numbers

fn seq(args: &[String], io: Io) -> Outcome {
    let numbers: Vec<f64> = args
        .iter()
        .map(|arg| arg.parse::<f64>().map_err(|_| format!("{arg}: not a number")))
        .collect::<Result<_, _>>()?;
    let (first, step, last) = match numbers.as_slice() {
        [last] => (1.0, 1.0, *last),
        [first, last] => (*first, 1.0, *last),
        [first, step, last] => (*first, *step, *last),
        _ => return Err("expected LAST, FIRST LAST or FIRST STEP LAST".to_owned()),
    };
    if !first.is_finite() || !step.is_finite() || !last.is_finite() {
        return Err("not a number".to_owned());
    }
    if step == 0.0 {
        return Err("the step is zero".to_owned());
    }
    let span = (last - first) / step;
    if span < 0.0 {
        return Ok(0);
    }
    let count = (span + 1e-9).floor() as i64;
    for index in 0..=count {
        let value = first + step * index as f64;
        say(io.out, &number_text(value));
    }
    Ok(0)
}

fn number_text(value: f64) -> String {
    if value == 0.0 {
        return "0".to_owned();
    }
    if value.fract() == 0.0 && value.abs() < 1e15 {
        return format!("{}", value as i64);
    }
    let text = format!("{value}");
    if text.contains('e') || text.contains('E') {
        format!("{value:.10}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    } else {
        text
    }
}

// ---------------------------------------------------------------- text

fn nl(args: &[String], io: Io, state: &State) -> Outcome {
    let mut body = 't';
    let mut width = 6usize;
    let mut separator = "\t".to_owned();
    let mut files: Vec<&String> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "-b" => {
                index += 1;
                body = args
                    .get(index)
                    .and_then(|value| value.chars().next())
                    .unwrap_or('t');
            }
            "-w" => {
                index += 1;
                width = args
                    .get(index)
                    .and_then(|value| value.parse().ok())
                    .ok_or("expected a width after -w")?;
            }
            "-s" => {
                index += 1;
                separator = args.get(index).ok_or("expected a separator after -s")?.clone();
            }
            option if option.starts_with('-') && option.len() > 1 => {
                return Err(format!("{option}: unknown option"));
            }
            _ => files.push(&args[index]),
        }
        index += 1;
    }
    let text = text_of(&files, io.input, state)?;
    let mut number = 1usize;
    for line in text.lines() {
        let numbered = match body {
            'a' => true,
            'n' => false,
            _ => !line.is_empty(),
        };
        if numbered {
            let padded = format!("{number:>width$}", width = width);
            say(io.out, &format!("{padded}{separator}{line}"));
            number += 1;
        } else {
            say(io.out, line);
        }
    }
    Ok(0)
}

fn tac(args: &[String], io: Io, state: &State) -> Outcome {
    let files: Vec<&String> = args.iter().filter(|arg| !arg.starts_with('-')).collect();
    let text = text_of(&files, io.input, state)?;
    for line in text.lines().rev() {
        say(io.out, line);
    }
    Ok(0)
}

fn paste(args: &[String], io: Io, state: &State) -> Outcome {
    let mut delimiters = vec!['\t'];
    let mut serial = false;
    let mut files: Vec<&String> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "-d" {
            index += 1;
            delimiters = delimiters_of(args.get(index).ok_or("expected a delimiter after -d")?);
        } else if let Some(rest) = arg.strip_prefix("-d") {
            delimiters = delimiters_of(rest);
        } else if arg == "-s" {
            serial = true;
        } else if arg.starts_with('-') && arg.len() > 1 {
            return Err(format!("{arg}: unknown option"));
        } else {
            files.push(arg);
        }
        index += 1;
    }
    let mut sources: Vec<Vec<String>> = Vec::new();
    if files.is_empty() {
        sources.push(
            text_of(&[], io.input, state)?
                .lines()
                .map(str::to_owned)
                .collect(),
        );
    } else {
        for file in &files {
            let text = text_of(std::slice::from_ref(file), None, state)?;
            sources.push(text.lines().map(str::to_owned).collect());
        }
    }
    let delimiter = |at: usize| delimiters[at % delimiters.len()];
    if serial {
        for source in &sources {
            let mut line = String::new();
            for (at, part) in source.iter().enumerate() {
                if at > 0 {
                    line.push(delimiter(at - 1));
                }
                line.push_str(part);
            }
            say(io.out, &line);
        }
    } else {
        let rows = sources.iter().map(Vec::len).max().unwrap_or(0);
        for row in 0..rows {
            let mut line = String::new();
            for (column, source) in sources.iter().enumerate() {
                if column > 0 {
                    line.push(delimiter(column - 1));
                }
                if let Some(part) = source.get(row) {
                    line.push_str(part);
                }
            }
            say(io.out, &line);
        }
    }
    Ok(0)
}

fn delimiters_of(text: &str) -> Vec<char> {
    let mut out = Vec::new();
    let mut chars = text.chars();
    while let Some(character) = chars.next() {
        if character == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('\\') => out.push('\\'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(character);
        }
    }
    if out.is_empty() {
        out.push('\t');
    }
    out
}

fn fold(args: &[String], io: Io, state: &State) -> Outcome {
    let mut width = 80usize;
    let mut files: Vec<&String> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        if args[index] == "-w" {
            index += 1;
            width = args
                .get(index)
                .and_then(|value| value.parse().ok())
                .ok_or("expected a width after -w")?;
        } else if let Some(value) = args[index].strip_prefix("-w") {
            width = value
                .parse()
                .map_err(|_| format!("{value}: not a number"))?;
        } else if args[index].starts_with('-') && args[index].len() > 1 {
            return Err(format!("{}: unknown option", args[index]));
        } else {
            files.push(&args[index]);
        }
        index += 1;
    }
    if width == 0 {
        return Err("the width must be at least 1".to_owned());
    }
    let text = text_of(&files, io.input, state)?;
    for line in text.lines() {
        if line.is_empty() {
            say(io.out, "");
            continue;
        }
        let characters: Vec<char> = line.chars().collect();
        for chunk in characters.chunks(width) {
            say(io.out, &chunk.iter().collect::<String>());
        }
    }
    Ok(0)
}

fn expand(args: &[String], io: Io, state: &State) -> Outcome {
    let mut tab = 8usize;
    let mut files: Vec<&String> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        if args[index] == "-t" {
            index += 1;
            tab = args
                .get(index)
                .and_then(|value| value.parse().ok())
                .ok_or("expected a number after -t")?;
        } else if let Some(value) = args[index].strip_prefix("-t") {
            tab = value
                .parse()
                .map_err(|_| format!("{value}: not a number"))?;
        } else if args[index].starts_with('-') && args[index].len() > 1 {
            return Err(format!("{}: unknown option", args[index]));
        } else {
            files.push(&args[index]);
        }
        index += 1;
    }
    if tab == 0 {
        return Err("the tab width must be at least 1".to_owned());
    }
    let text = text_of(&files, io.input, state)?;
    for line in text.lines() {
        let mut out = String::new();
        let mut column = 0usize;
        for character in line.chars() {
            if character == '\t' {
                let spaces = tab - (column % tab);
                out.push_str(&" ".repeat(spaces));
                column += spaces;
            } else {
                out.push(character);
                column += 1;
            }
        }
        say(io.out, &out);
    }
    Ok(0)
}

// ---------------------------------------------------------------- files

fn truncate(args: &[String], state: &State) -> Outcome {
    let mut size: Option<(i64, bool)> = None;
    let mut files: Vec<&String> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        if args[index] == "-s" {
            index += 1;
            let value = args.get(index).ok_or("expected a size after -s")?;
            size = Some(size_spec(value)?);
        } else if let Some(value) = args[index].strip_prefix("-s") {
            size = Some(size_spec(value)?);
        } else if args[index] == "-c" {
            // Files are never created here: they must exist already.
        } else if args[index].starts_with('-') && args[index].len() > 1 {
            return Err(format!("{}: unknown option", args[index]));
        } else {
            files.push(&args[index]);
        }
        index += 1;
    }
    let (value, relative) = size.ok_or("expected -s SIZE")?;
    if files.is_empty() {
        return Err("expected a file".to_owned());
    }
    for typed in files {
        let path = state.resolve(typed);
        let meta = fs::metadata(&path).map_err(|err| format!("{typed}: {err}"))?;
        let current = meta.len() as i64;
        let wanted = if relative { current + value } else { value };
        if wanted < 0 {
            return Err(format!("{typed}: the size cannot be negative"));
        }
        let file = fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .map_err(|err| format!("{typed}: {err}"))?;
        file.set_len(wanted as u64)
            .map_err(|err| format!("{typed}: {err}"))?;
    }
    Ok(0)
}

fn unlink(args: &[String], state: &State) -> Outcome {
    let [typed] = args else {
        return Err("expected exactly one file".to_owned());
    };
    fs::remove_file(state.resolve(typed)).map_err(|err| format!("{typed}: {err}"))?;
    Ok(0)
}

fn shred(args: &[String], state: &State) -> Outcome {
    let mut passes = 3usize;
    let mut remove = false;
    let mut files: Vec<&String> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "-n" => {
                index += 1;
                passes = args
                    .get(index)
                    .and_then(|value| value.parse().ok())
                    .ok_or("expected a number after -n")?;
            }
            "-u" => remove = true,
            "-z" | "-v" | "-f" => {}
            option if option.starts_with('-') && option.len() > 1 => {
                return Err(format!("{option}: unknown option"));
            }
            _ => files.push(&args[index]),
        }
        index += 1;
    }
    if files.is_empty() {
        return Err("expected a file".to_owned());
    }
    for typed in files {
        let path = state.resolve(typed);
        let length = fs::metadata(&path)
            .map_err(|err| format!("{typed}: {err}"))?
            .len();
        let mut file = fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .map_err(|err| format!("{typed}: {err}"))?;
        let zeros = vec![0_u8; 64 * 1024];
        for _ in 0..passes {
            file.seek(SeekFrom::Start(0))
                .map_err(|err| format!("{typed}: {err}"))?;
            let mut left = length;
            while left > 0 {
                let take = left.min(zeros.len() as u64) as usize;
                file.write_all(&zeros[..take])
                    .map_err(|err| format!("{typed}: {err}"))?;
                left -= take as u64;
            }
            file.flush().map_err(|err| format!("{typed}: {err}"))?;
        }
        drop(file);
        if remove {
            fs::remove_file(&path).map_err(|err| format!("{typed}: {err}"))?;
        }
    }
    Ok(0)
}

fn mktemp(args: &[String], io: Io, state: &State) -> Outcome {
    let mut directory = false;
    let mut parent: Option<String> = None;
    let mut template: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "-d" => directory = true,
            "-p" => {
                index += 1;
                parent = Some(args.get(index).ok_or("expected a folder after -p")?.clone());
            }
            "--tmpdir" => parent = Some(std::env::temp_dir().to_string_lossy().into_owned()),
            "-q" | "-u" => {}
            option if option.starts_with('-') && option.len() > 1 => {
                return Err(format!("{option}: unknown option"));
            }
            _ => template = Some(args[index].clone()),
        }
        index += 1;
    }
    let base = match parent {
        Some(folder) => state.resolve(&folder),
        None => std::env::temp_dir(),
    };
    let template = template.unwrap_or_else(|| "tmp.XXXXXXXXXX".to_owned());
    let (prefix, xs) = split_template(&template);
    let xs = xs.max(6);
    for _ in 0..100 {
        let name = format!("{prefix}{}", random_suffix(xs));
        let path = base.join(name);
        let made = if directory {
            fs::create_dir(&path)
        } else {
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .map(|_| ())
        };
        match made {
            Ok(()) => {
                say(io.out, &path.to_string_lossy());
                return Ok(0);
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(format!("{}: {err}", path.display())),
        }
    }
    Err("could not make a unique name".to_owned())
}

fn split_template(template: &str) -> (String, usize) {
    let xs = template
        .chars()
        .rev()
        .take_while(|character| *character == 'X')
        .count();
    if xs == 0 {
        (template.to_owned(), 10)
    } else {
        (template[..template.len() - xs].to_owned(), xs)
    }
}

fn random_u64() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_nanos() as u64)
        .unwrap_or(0);
    let mut value = nanos
        ^ (std::process::id() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ COUNTER
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value ^= value >> 30;
    value = value.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value ^= value >> 27;
    value = value.wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^ (value >> 31)
}

fn random_suffix(length: usize) -> String {
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut out = String::new();
    let mut value = random_u64();
    for _ in 0..length {
        out.push(ALPHABET[(value % ALPHABET.len() as u64) as usize] as char);
        value /= ALPHABET.len() as u64;
        if value == 0 {
            value = random_u64();
        }
    }
    out
}

fn split(args: &[String], io: Io, state: &State) -> Outcome {
    let mut lines: Option<usize> = None;
    let mut bytes: Option<u64> = None;
    let mut suffix = String::new();
    let mut files: Vec<String> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "-l" {
            index += 1;
            lines = Some(
                args.get(index)
                    .and_then(|value| value.parse().ok())
                    .ok_or("expected a number after -l")?,
            );
        } else if let Some(value) = arg.strip_prefix("-l") {
            lines = Some(value.parse().map_err(|_| format!("{value}: not a number"))?);
        } else if arg == "-b" {
            index += 1;
            bytes = Some(parse_size(args.get(index).ok_or("expected a size after -b")?)?);
        } else if let Some(value) = arg.strip_prefix("-b") {
            bytes = Some(parse_size(value)?);
        } else if let Some(value) = arg.strip_prefix("--additional-suffix=") {
            suffix = value.to_owned();
        } else if arg.starts_with('-') && arg.len() > 1 {
            return Err(format!("{arg}: unknown option"));
        } else {
            files.push(arg.clone());
        }
        index += 1;
    }
    let data = if files.is_empty() {
        io.input.unwrap_or_default()
    } else {
        let name = &files[0];
        fs::read(state.resolve(name)).map_err(|err| format!("{name}: {err}"))?
    };
    let prefix = files.get(1).cloned().unwrap_or_else(|| "x".to_owned());
    if let Some(size) = bytes {
        if size == 0 {
            return Err("the size must be at least 1".to_owned());
        }
        for (index, chunk) in data.chunks(size as usize).enumerate() {
            let name = format!("{prefix}{}{suffix}", letters(index));
            fs::write(state.resolve(&name), chunk).map_err(|err| format!("{name}: {err}"))?;
        }
        return Ok(0);
    }
    let per = lines.unwrap_or(1000).max(1);
    let text = String::from_utf8_lossy(&data);
    let mut chunks: Vec<Vec<u8>> = Vec::new();
    let mut current = String::new();
    let mut count = 0usize;
    for line in text.split_inclusive('\n') {
        if count == per {
            chunks.push(current.clone().into_bytes());
            current.clear();
            count = 0;
        }
        current.push_str(line);
        count += 1;
    }
    if !current.is_empty() || chunks.is_empty() {
        chunks.push(current.into_bytes());
    }
    for (index, chunk) in chunks.iter().enumerate() {
        let name = format!("{prefix}{}{suffix}", letters(index));
        fs::write(state.resolve(&name), chunk).map_err(|err| format!("{name}: {err}"))?;
    }
    Ok(0)
}

fn letters(mut number: usize) -> String {
    let mut length = 2usize;
    let mut capacity = 26usize * 26;
    while number >= capacity {
        number -= capacity;
        capacity *= 26;
        length += 1;
    }
    let mut out = vec![b'a'; length];
    for slot in (0..length).rev() {
        out[slot] = b'a' + (number % 26) as u8;
        number /= 26;
    }
    String::from_utf8(out).unwrap_or_default()
}

fn shuf(args: &[String], io: Io, state: &State) -> Outcome {
    let mut count: Option<usize> = None;
    let mut echo_arguments = false;
    let mut files: Vec<String> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "-n" {
            index += 1;
            count = Some(
                args.get(index)
                    .and_then(|value| value.parse().ok())
                    .ok_or("expected a number after -n")?,
            );
        } else if let Some(value) = arg.strip_prefix("-n") {
            count = Some(value.parse().map_err(|_| format!("{value}: not a number"))?);
        } else if arg == "-e" {
            echo_arguments = true;
        } else if arg.starts_with('-') && arg.len() > 1 {
            return Err(format!("{arg}: unknown option"));
        } else {
            files.push(arg.clone());
        }
        index += 1;
    }
    let mut items: Vec<String> = if echo_arguments {
        files
    } else if files.is_empty() {
        text_of(&[], io.input, state)?
            .lines()
            .map(str::to_owned)
            .collect()
    } else {
        let refs: Vec<&String> = files.iter().collect();
        text_of(&refs, None, state)?
            .lines()
            .map(str::to_owned)
            .collect()
    };
    let mut seed = random_u64();
    for index in (1..items.len()).rev() {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let pick = (seed % (index as u64 + 1)) as usize;
        items.swap(index, pick);
    }
    let limit = count.unwrap_or(items.len()).min(items.len());
    for item in &items[..limit] {
        say(io.out, item);
    }
    Ok(0)
}

// ---------------------------------------------------------------- blocks, bytes, formats

fn dd(args: &[String], io: Io, state: &State) -> Outcome {
    let mut input: Option<String> = None;
    let mut output: Option<String> = None;
    let mut block = 512u64;
    let mut count: Option<u64> = None;
    let mut skip = 0u64;
    let mut seek = 0u64;
    let mut notrunc = false;
    for arg in args {
        if let Some(value) = arg.strip_prefix("if=") {
            input = Some(value.to_owned());
        } else if let Some(value) = arg.strip_prefix("of=") {
            output = Some(value.to_owned());
        } else if let Some(value) = arg.strip_prefix("bs=") {
            block = parse_size(value)?;
        } else if let Some(value) = arg.strip_prefix("count=") {
            count = Some(value.parse().map_err(|_| format!("{value}: not a number"))?);
        } else if let Some(value) = arg.strip_prefix("skip=") {
            skip = value.parse().map_err(|_| format!("{value}: not a number"))?;
        } else if let Some(value) = arg.strip_prefix("seek=") {
            seek = value.parse().map_err(|_| format!("{value}: not a number"))?;
        } else if arg == "conv=notrunc" {
            notrunc = true;
        } else if arg == "status=none" || arg == "status=noxfer" {
        } else {
            return Err(format!("{arg}: unknown operand"));
        }
    }
    if block == 0 {
        return Err("the block size is zero".to_owned());
    }
    let mut data = match &input {
        Some(name) => fs::read(state.resolve(name)).map_err(|err| format!("{name}: {err}"))?,
        None => io.input.unwrap_or_default(),
    };
    let skipped = skip.saturating_mul(block).min(data.len() as u64) as usize;
    data.drain(..skipped);
    if let Some(count) = count {
        let wanted = count.saturating_mul(block);
        if wanted < data.len() as u64 {
            data.truncate(wanted as usize);
        }
    }
    match &output {
        Some(name) => {
            let path = state.resolve(name);
            let mut file = fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(!notrunc)
                .open(&path)
                .map_err(|err| format!("{name}: {err}"))?;
            if seek > 0 {
                file.seek(SeekFrom::Start(seek.saturating_mul(block)))
                    .map_err(|err| format!("{name}: {err}"))?;
            }
            file.write_all(&data)
                .map_err(|err| format!("{name}: {err}"))?;
        }
        None => io.out.extend_from_slice(&data),
    }
    Ok(0)
}

fn printf(args: &[String], io: Io) -> Outcome {
    let Some(format) = args.first() else {
        return Err("expected a format".to_owned());
    };
    let values = &args[1..];
    let mut used = 0usize;
    loop {
        let mut out = String::new();
        let mut characters = format.chars().peekable();
        let mut consumed = false;
        while let Some(character) = characters.next() {
            if character == '\\' {
                match characters.next() {
                    Some(escaped) => out.push_str(&escape_text(escaped)),
                    None => out.push('\\'),
                }
                continue;
            }
            if character != '%' {
                out.push(character);
                continue;
            }
            let mut spec = String::new();
            while let Some(&next) = characters.peek() {
                if next.is_ascii_digit() || "+-#0. ".contains(next) {
                    spec.push(next);
                    characters.next();
                } else {
                    break;
                }
            }
            let Some(kind) = characters.next() else {
                out.push('%');
                break;
            };
            if kind == '%' {
                out.push('%');
                continue;
            }
            let argument = values.get(used);
            used += 1;
            consumed = true;
            let (left, zero, plus, width, precision) = parse_spec(&spec);
            match format_value(kind, argument, precision, plus) {
                Some(text) => out.push_str(&pad(text, width, left, zero)),
                None => {
                    out.push('%');
                    out.push(kind);
                }
            }
        }
        io.out.extend_from_slice(out.as_bytes());
        if used >= values.len() || !consumed {
            break;
        }
    }
    Ok(0)
}

fn escape_text(character: char) -> String {
    match character {
        'n' => "\n".to_owned(),
        't' => "\t".to_owned(),
        'r' => "\r".to_owned(),
        'a' => "\x07".to_owned(),
        'b' => "\x08".to_owned(),
        'f' => "\x0c".to_owned(),
        'v' => "\x0b".to_owned(),
        '\\' => "\\".to_owned(),
        other => format!("\\{other}"),
    }
}

fn expand_escapes(text: &str) -> String {
    let mut out = String::new();
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            out.push(character);
            continue;
        }
        let Some(next) = characters.next() else {
            out.push('\\');
            break;
        };
        if next == 'x' {
            let mut digits = String::new();
            for _ in 0..2 {
                let Some(digit) = characters.next() else { break };
                if digit.is_ascii_hexdigit() {
                    digits.push(digit);
                } else {
                    break;
                }
            }
            if let Ok(value) = u8::from_str_radix(&digits, 16) {
                out.push(value as char);
            }
        } else if next.is_ascii_digit() {
            let mut digits = String::new();
            digits.push(next);
            for _ in 0..2 {
                let Some(digit) = characters.next() else { break };
                if ('0'..='7').contains(&digit) {
                    digits.push(digit);
                } else {
                    break;
                }
            }
            if let Ok(value) = u8::from_str_radix(&digits, 8) {
                out.push(value as char);
            }
        } else {
            out.push_str(&escape_text(next));
        }
    }
    out
}

fn parse_spec(spec: &str) -> (bool, bool, bool, usize, Option<usize>) {
    let mut left = false;
    let mut zero = false;
    let mut plus = false;
    let mut width = 0usize;
    let mut precision = None;
    let mut after_dot = false;
    let mut digits = 0usize;
    let mut has_precision = false;
    for character in spec.chars() {
        match character {
            '-' => left = true,
            '+' => plus = true,
            '0' if !after_dot && width == 0 => zero = true,
            '.' => {
                after_dot = true;
                has_precision = true;
            }
            digit if digit.is_ascii_digit() => {
                let value = digit.to_digit(10).unwrap_or(0) as usize;
                if after_dot {
                    digits = digits * 10 + value;
                } else {
                    width = width * 10 + value;
                }
            }
            _ => {}
        }
    }
    if has_precision {
        precision = Some(digits);
    }
    (left, zero, plus, width, precision)
}

fn format_value(
    kind: char,
    argument: Option<&String>,
    precision: Option<usize>,
    plus: bool,
) -> Option<String> {
    Some(match kind {
        's' => {
            let mut text = argument.cloned().unwrap_or_default();
            if let Some(precision) = precision {
                text = text.chars().take(precision).collect();
            }
            text
        }
        'b' => {
            let mut text = expand_escapes(&argument.cloned().unwrap_or_default());
            if let Some(precision) = precision {
                text = text.chars().take(precision).collect();
            }
            text
        }
        'c' => argument
            .and_then(|text| text.chars().next())
            .map(|character| character.to_string())
            .unwrap_or_default(),
        'd' | 'i' => {
            let number = argument
                .and_then(|text| text.trim().parse::<i64>().ok())
                .unwrap_or(0);
            let mut digits = number.unsigned_abs().to_string();
            if let Some(precision) = precision {
                if digits.len() < precision {
                    digits = format!("{digits:0>width$}", width = precision);
                }
            }
            let sign = if number < 0 {
                "-"
            } else if plus {
                "+"
            } else {
                ""
            };
            format!("{sign}{digits}")
        }
        'u' | 'x' | 'X' | 'o' => {
            let number = argument
                .and_then(|text| text.trim().parse::<u64>().ok())
                .unwrap_or(0);
            match kind {
                'u' => with_precision(format!("{number}"), precision),
                'x' => with_precision(format!("{number:x}"), precision),
                'X' => with_precision(format!("{number:X}"), precision),
                _ => with_precision(format!("{number:o}"), precision),
            }
        }
        'f' | 'F' => {
            let number = argument
                .and_then(|text| text.trim().parse::<f64>().ok())
                .unwrap_or(0.0);
            format!("{:.*}", precision.unwrap_or(6), number)
        }
        'e' | 'E' => {
            let number = argument
                .and_then(|text| text.trim().parse::<f64>().ok())
                .unwrap_or(0.0);
            format!("{:.*e}", precision.unwrap_or(6), number)
        }
        'g' | 'G' => {
            let number = argument
                .and_then(|text| text.trim().parse::<f64>().ok())
                .unwrap_or(0.0);
            format!("{number}")
        }
        _ => return None,
    })
}

fn with_precision(text: String, precision: Option<usize>) -> String {
    match precision {
        Some(precision) if text.len() < precision => {
            format!("{text:0>width$}", width = precision)
        }
        _ => text,
    }
}

fn pad(text: String, width: usize, left: bool, zero: bool) -> String {
    let length = text.chars().count();
    if length >= width {
        return text;
    }
    let fill = width - length;
    if left {
        format!("{text}{}", " ".repeat(fill))
    } else if zero {
        if let Some(rest) = text.strip_prefix('-') {
            format!("-{}{}", "0".repeat(fill), rest)
        } else if let Some(rest) = text.strip_prefix('+') {
            format!("+{}{}", "0".repeat(fill), rest)
        } else {
            format!("{}{}", "0".repeat(fill), text)
        }
    } else {
        format!("{}{}", " ".repeat(fill), text)
    }
}

// ---------------------------------------------------------------- conditions

fn test(args: &[String], state: &State, bracket: bool) -> Outcome {
    let mut words: Vec<&String> = args.iter().collect();
    if bracket {
        if words.last().map(|word| word.as_str()) != Some("]") {
            return Err("missing ]".to_owned());
        }
        words.pop();
    }
    Ok(if evaluate(&words, state)? { 0 } else { 1 })
}

fn evaluate(words: &[&String], state: &State) -> Result<bool, String> {
    match words {
        [] => Ok(false),
        [one] => Ok(!one.is_empty()),
        [bang, rest @ ..] if bang.as_str() == "!" => Ok(!evaluate(rest, state)?),
        [operator, operand] => unary_test(operator, operand, state),
        [left, operator, right] => binary_test(left, operator, right, state),
        _ => Err("too many arguments".to_owned()),
    }
}

fn unary_test(operator: &str, operand: &str, state: &State) -> Result<bool, String> {
    let path = state.resolve(operand);
    let meta = fs::symlink_metadata(&path).ok();
    Ok(match operator {
        "-e" => meta.is_some(),
        "-f" => meta.as_ref().is_some_and(fs::Metadata::is_file),
        "-d" => meta.as_ref().is_some_and(fs::Metadata::is_dir),
        "-L" | "-h" => meta.as_ref().is_some_and(|meta| meta.file_type().is_symlink()),
        "-s" => meta.as_ref().is_some_and(|meta| meta.len() > 0),
        "-r" => meta.as_ref().is_some_and(|meta| can_read(meta)),
        "-w" => meta.as_ref().is_some_and(|meta| can_write(meta)),
        "-x" => meta.as_ref().is_some_and(|meta| can_execute(&path, meta)),
        "-z" => operand.is_empty(),
        "-n" => !operand.is_empty(),
        other => return Err(format!("{other}: unknown operator")),
    })
}

fn binary_test(left: &str, operator: &str, right: &str, state: &State) -> Result<bool, String> {
    Ok(match operator {
        "=" | "==" => left == right,
        "!=" => left != right,
        "<" => left < right,
        ">" => left > right,
        "-eq" | "-ne" | "-lt" | "-le" | "-gt" | "-ge" => {
            let left = integer(left)?;
            let right = integer(right)?;
            match operator {
                "-eq" => left == right,
                "-ne" => left != right,
                "-lt" => left < right,
                "-le" => left <= right,
                "-gt" => left > right,
                _ => left >= right,
            }
        }
        "-nt" | "-ot" => {
            let left = state.resolve(left);
            let right = state.resolve(right);
            let left = fs::metadata(left).and_then(|meta| meta.modified()).ok();
            let right = fs::metadata(right).and_then(|meta| meta.modified()).ok();
            match (left, right) {
                (Some(left), Some(right)) => {
                    if operator == "-nt" {
                        left > right
                    } else {
                        left < right
                    }
                }
                _ => false,
            }
        }
        other => return Err(format!("{other}: unknown operator")),
    })
}

fn integer(text: &str) -> Result<i64, String> {
    text.trim()
        .parse()
        .map_err(|_| format!("{text}: not an integer"))
}

#[cfg(unix)]
fn can_read(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o444 != 0
}

#[cfg(unix)]
fn can_write(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o222 != 0
}

#[cfg(unix)]
fn can_execute(_path: &Path, meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn can_read(_meta: &fs::Metadata) -> bool {
    true
}

#[cfg(not(unix))]
fn can_write(meta: &fs::Metadata) -> bool {
    !meta.permissions().readonly()
}

#[cfg(not(unix))]
fn can_execute(path: &Path, _meta: &fs::Metadata) -> bool {
    path.extension()
        .map(|ext| ext.to_string_lossy().to_lowercase())
        .is_some_and(|ext| matches!(ext.as_str(), "exe" | "bat" | "cmd" | "com" | "ps1"))
}

// ---------------------------------------------------------------- base64, files, hex

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(args: &[String], io: Io, state: &State) -> Outcome {
    let mut decode = false;
    let mut wrap = 76usize;
    let mut files: Vec<&String> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "-d" | "--decode" => decode = true,
            "-w" => {
                index += 1;
                wrap = args
                    .get(index)
                    .and_then(|value| value.parse().ok())
                    .ok_or("expected a number after -w")?;
            }
            option if option.starts_with("-w") && option.len() > 2 => {
                wrap = option[2..]
                    .parse()
                    .map_err(|_| format!("{}: not a number", &option[2..]))?;
            }
            option if option.starts_with('-') && option.len() > 1 => {
                return Err(format!("{option}: unknown option"));
            }
            _ => files.push(&args[index]),
        }
        index += 1;
    }
    let data = if files.is_empty() {
        io.input.unwrap_or_default()
    } else {
        let mut all = Vec::new();
        for file in &files {
            all.extend(fs::read(state.resolve(file)).map_err(|err| format!("{file}: {err}"))?);
        }
        all
    };
    if decode {
        let text = String::from_utf8_lossy(&data);
        let clean: Vec<u8> = text
            .bytes()
            .filter(|byte| !byte.is_ascii_whitespace())
            .collect();
        let bytes = decode64(&clean)?;
        io.out.extend_from_slice(&bytes);
    } else {
        let encoded = encode64(&data);
        if wrap == 0 {
            io.out.extend_from_slice(encoded.as_bytes());
            io.out.push(b'\n');
        } else {
            for line in encoded.as_bytes().chunks(wrap) {
                io.out.extend_from_slice(line);
                io.out.push(b'\n');
            }
        }
    }
    Ok(0)
}

fn encode64(data: &[u8]) -> String {
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let first = chunk[0] as u32;
        let second = chunk.get(1).copied().unwrap_or(0) as u32;
        let third = chunk.get(2).copied().unwrap_or(0) as u32;
        let number = (first << 16) | (second << 8) | third;
        out.push(BASE64[((number >> 18) & 63) as usize] as char);
        out.push(BASE64[((number >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(BASE64[((number >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(BASE64[(number & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn decode64(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for &byte in data {
        if byte == b'=' {
            break;
        }
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return Err(format!("{}: invalid base64 character", byte as char)),
        };
        buffer = (buffer << 6) | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    Ok(out)
}

fn file(args: &[String], io: Io, state: &State) -> Outcome {
    if args.is_empty() {
        return Err("expected a file".to_owned());
    }
    for typed in args {
        say(io.out, &format!("{typed}: {}", file_kind(&state.resolve(typed))));
    }
    Ok(0)
}

fn file_kind(path: &Path) -> String {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return "cannot open".to_owned();
    };
    if meta.file_type().is_symlink() {
        return "symbolic link".to_owned();
    }
    if meta.is_dir() {
        return "directory".to_owned();
    }
    if meta.len() == 0 {
        return "empty".to_owned();
    }
    let Ok(bytes) = fs::read(path) else {
        return "cannot open".to_owned();
    };
    let head = &bytes[..bytes.len().min(16)];
    let kind = if head.starts_with(b"\x7fELF") {
        "ELF executable"
    } else if head.starts_with(b"MZ") {
        "PE executable"
    } else if head.starts_with(&[0x89, b'P', b'N', b'G']) {
        "PNG image data"
    } else if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "JPEG image data"
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        "GIF image data"
    } else if head.starts_with(b"%PDF") {
        "PDF document"
    } else if head.starts_with(b"PK\x03\x04") {
        "Zip archive data"
    } else if head.starts_with(&[0x1F, 0x8B]) {
        "gzip compressed data"
    } else if head.starts_with(b"BZh") {
        "bzip2 compressed data"
    } else if head.starts_with(&[0xFD, b'7', b'z', b'X', b'Z']) {
        "XZ compressed data"
    } else if head.starts_with(b"7z\xBC\xAF\x27\x1C") {
        "7-zip archive data"
    } else if head.starts_with(b"Rar!") {
        "RAR archive data"
    } else if head.starts_with(b"SQLite format 3") {
        "SQLite database"
    } else if head.starts_with(b"BM") {
        "bitmap image data"
    } else if bytes.len() > 12 && bytes.starts_with(b"RIFF") && bytes[8..12].starts_with(b"WEBP") {
        "WebP image data"
    } else if bytes.len() > 262 && bytes[257..262].starts_with(b"ustar") {
        "tar archive"
    } else if looks_like_text(&bytes) {
        "UTF-8 Unicode text"
    } else {
        "data"
    };
    kind.to_owned()
}

fn looks_like_text(bytes: &[u8]) -> bool {
    !bytes.iter().take(8000).any(|&byte| byte == 0) && std::str::from_utf8(bytes).is_ok()
}

fn xxd(args: &[String], io: Io, state: &State) -> Outcome {
    let mut length: Option<usize> = None;
    let mut files: Vec<&String> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        if args[index] == "-l" {
            index += 1;
            length = Some(
                args.get(index)
                    .and_then(|value| value.parse().ok())
                    .ok_or("expected a number after -l")?,
            );
        } else if let Some(value) = args[index].strip_prefix("-l") {
            length = Some(value.parse().map_err(|_| format!("{value}: not a number"))?);
        } else if args[index].starts_with('-') && args[index].len() > 1 {
            return Err(format!("{}: unknown option", args[index]));
        } else {
            files.push(&args[index]);
        }
        index += 1;
    }
    let data = if files.is_empty() {
        io.input.unwrap_or_default()
    } else {
        let name = files[0];
        fs::read(state.resolve(name)).map_err(|err| format!("{name}: {err}"))?
    };
    let data = &data[..data.len().min(length.unwrap_or(data.len()))];
    for (offset, chunk) in data.chunks(16).enumerate() {
        let mut hex = String::new();
        let mut ascii = String::new();
        for at in 0..16 {
            if at == 8 {
                hex.push(' ');
            } else if at > 0 && at % 2 == 0 {
                hex.push(' ');
            }
            match chunk.get(at) {
                Some(byte) => {
                    hex.push_str(&format!("{byte:02x}"));
                    ascii.push(if byte.is_ascii_graphic() || *byte == b' ' {
                        *byte as char
                    } else {
                        '.'
                    });
                }
                None => hex.push_str("  "),
            }
        }
        say(
            io.out,
            &format!("{:08x}: {}  {}", offset * 16, hex, ascii.trim_end()),
        );
    }
    Ok(0)
}

// ---------------------------------------------------------------- finding, running

fn whereis(args: &[String], io: Io, state: &State) -> Outcome {
    if args.is_empty() {
        return Err("expected a name".to_owned());
    }
    for name in args {
        let mut parts: Vec<String> = Vec::new();
        if let Some(path) = state.find_program(name) {
            parts.push(path.to_string_lossy().into_owned());
        }
        #[cfg(unix)]
        {
            for base in ["/usr/share/man", "/usr/local/share/man"] {
                let Ok(sections) = fs::read_dir(base) else {
                    continue;
                };
                for section in sections.flatten() {
                    let Ok(files) = fs::read_dir(section.path()) else {
                        continue;
                    };
                    for file in files.flatten() {
                        let file_name = file.file_name().to_string_lossy().into_owned();
                        if file_name.starts_with(&format!("{name}.")) {
                            parts.push(file.path().to_string_lossy().into_owned());
                        }
                    }
                }
            }
        }
        say(io.out, &format!("{name}: {}", parts.join(" ")));
    }
    Ok(0)
}

fn xargs(args: &[String], io: Io, state: &State) -> Outcome {
    let mut max_args: Option<usize> = None;
    let mut null = false;
    let mut command: Vec<String> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "-n" => {
                index += 1;
                max_args = Some(
                    args.get(index)
                        .and_then(|value| value.parse().ok())
                        .ok_or("expected a number after -n")?,
                );
            }
            "-0" | "--null" => null = true,
            "-r" | "--no-run-if-empty" => {}
            option if option.starts_with('-') && option.len() > 1 => {
                return Err(format!("{option}: unknown option"));
            }
            _ => {
                command.extend(args[index..].iter().cloned());
                break;
            }
        }
        index += 1;
    }
    let items: Vec<String> = {
        let text = String::from_utf8_lossy(&io.input.unwrap_or_default()).into_owned();
        if null {
            text.split('\0')
                .filter(|part| !part.is_empty())
                .map(str::to_owned)
                .collect()
        } else {
            text.split_whitespace().map(str::to_owned).collect()
        }
    };
    if items.is_empty() {
        return Ok(0);
    }
    let per = max_args.unwrap_or(items.len()).max(1);
    if command.is_empty() {
        command.push("echo".to_owned());
    }
    let program = &command[0];
    let base_args = &command[1..];
    if program == "echo" {
        for group in items.chunks(per) {
            say(io.out, &group.join(" "));
        }
        return Ok(0);
    }
    let path = state
        .find_program(program)
        .ok_or_else(|| format!("{program}: not found"))?;
    let mut status = 0;
    for group in items.chunks(per) {
        let mut child = Command::new(&path);
        child
            .args(base_args)
            .args(group)
            .current_dir(&state.cwd)
            .env_clear()
            .envs(&state.vars);
        hide(&mut child);
        let exit = child.status().map_err(|err| format!("{program}: {err}"))?;
        status = exit.code().unwrap_or(1);
    }
    Ok(status)
}

fn timeout(args: &[String], state: &State) -> Outcome {
    let Some(duration) = args.first() else {
        return Err("expected a duration".to_owned());
    };
    let wait = parse_duration(duration)?;
    let Some(program) = args.get(1) else {
        return Err("expected a command".to_owned());
    };
    let path = state
        .find_program(program)
        .ok_or_else(|| format!("{program}: not found"))?;
    let mut command = Command::new(path);
    command
        .args(&args[2..])
        .current_dir(&state.cwd)
        .env_clear()
        .envs(&state.vars);
    hide(&mut command);
    let mut child = command.spawn().map_err(|err| format!("{program}: {err}"))?;
    let deadline = std::time::Instant::now() + wait;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status.code().unwrap_or(1)),
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Ok(124);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(err) => return Err(format!("{program}: {err}")),
        }
    }
}

fn parse_duration(text: &str) -> Result<Duration, String> {
    let (number, unit) = match text.chars().last() {
        Some('s') => (&text[..text.len() - 1], 1.0),
        Some('m') => (&text[..text.len() - 1], 60.0),
        Some('h') => (&text[..text.len() - 1], 3600.0),
        Some('d') => (&text[..text.len() - 1], 86_400.0),
        _ => (text, 1.0),
    };
    let value: f64 = number
        .parse()
        .map_err(|_| format!("{text}: not a duration"))?;
    if !value.is_finite() || value < 0.0 {
        return Err(format!("{text}: not a duration"));
    }
    Duration::try_from_secs_f64(value * unit).map_err(|_| "the duration is too long".to_owned())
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

// ---------------------------------------------------------------- owner and group

#[cfg(unix)]
fn chown(args: &[String], state: &State, group_only: bool) -> Outcome {
    let recursive = args.first().is_some_and(|arg| arg == "-R");
    let args = if recursive { &args[1..] } else { args };
    let Some((spec, files)) = args.split_first() else {
        return Err("expected an owner and files".to_owned());
    };
    if files.is_empty() {
        return Err("expected files".to_owned());
    }
    let (uid, gid) = parse_owner(spec, group_only)?;
    for typed in files {
        chown_path(&state.resolve(typed), uid, gid, recursive)?;
    }
    Ok(0)
}

#[cfg(unix)]
fn parse_owner(spec: &str, group_only: bool) -> Result<(Option<u32>, Option<u32>), String> {
    let parse_id = |text: &str| {
        text.parse::<u32>()
            .map_err(|_| format!("{text}: use a numeric id"))
    };
    if group_only {
        return Ok((None, Some(parse_id(spec)?)));
    }
    match spec.split_once(':').or_else(|| spec.split_once('.')) {
        Some((user, group)) => Ok((
            Some(parse_id(user)?),
            if group.is_empty() {
                None
            } else {
                Some(parse_id(group)?)
            },
        )),
        None => Ok((Some(parse_id(spec)?), None)),
    }
}

#[cfg(unix)]
fn chown_path(
    path: &Path,
    uid: Option<u32>,
    gid: Option<u32>,
    recursive: bool,
) -> Result<(), String> {
    std::os::unix::fs::chown(path, uid, gid)
        .map_err(|err| format!("{}: {err}", path.display()))?;
    if recursive && path.is_dir() {
        if let Ok(read) = fs::read_dir(path) {
            for entry in read.flatten() {
                if entry.file_type().is_ok_and(|kind| !kind.is_symlink()) {
                    chown_path(&entry.path(), uid, gid, true)?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(not(unix))]
fn chown(_args: &[String], _state: &State, _group_only: bool) -> Outcome {
    Err("chown and chgrp are not supported on this system".to_owned())
}

// ---------------------------------------------------------------- shared

fn parse_size(text: &str) -> Result<u64, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("empty size".to_owned());
    }
    let (number, multiplier) = match text.chars().last().unwrap_or('0') {
        'K' | 'k' => (&text[..text.len() - 1], 1024u64),
        'M' | 'm' => (&text[..text.len() - 1], 1024 * 1024),
        'G' | 'g' => (&text[..text.len() - 1], 1024 * 1024 * 1024),
        'T' | 't' => (&text[..text.len() - 1], 1024u64 * 1024 * 1024 * 1024),
        'B' | 'b' => (&text[..text.len() - 1], 1),
        _ => (text, 1),
    };
    let value: u64 = number
        .parse()
        .map_err(|_| format!("{text}: not a size"))?;
    value
        .checked_mul(multiplier)
        .ok_or_else(|| format!("{text}: too big"))
}

fn size_spec(text: &str) -> Result<(i64, bool), String> {
    let relative = text.starts_with('+') || text.starts_with('-');
    let number = if relative { &text[1..] } else { text };
    let magnitude = parse_size(number)?;
    let magnitude = i64::try_from(magnitude).map_err(|_| format!("{text}: too big"))?;
    let signed = if text.starts_with('-') {
        -magnitude
    } else {
        magnitude
    };
    Ok((signed, relative))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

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
    fn numbers_and_text() {
        let mut state = State::new();
        assert_eq!(
            run_args(&["seq", "1", "3"], "", &mut state),
            (0, "1\n2\n3\n".into())
        );
        assert_eq!(run_args(&["seq", "0", "2", "4"], "", &mut state).1, "0\n2\n4\n");
        assert_eq!(run_args(&["seq", "1.5", "0.5", "2.5"], "", &mut state).1, "1.5\n2\n2.5\n");
        assert_eq!(
            run_args(&["nl"], "a\n\nb\n", &mut state).1,
            "     1\ta\n\n     2\tb\n"
        );
        assert_eq!(run_args(&["tac"], "a\nb\nc\n", &mut state).1, "c\nb\na\n");
        assert_eq!(
            run_args(&["fold", "-w", "3"], "abcdef\n", &mut state).1,
            "abc\ndef\n"
        );
        assert_eq!(
            run_args(&["expand", "-t", "4"], "a\tb\n", &mut state).1,
            "a   b\n"
        );
        assert_eq!(
            run_args(&["paste", "-s", "-d", ","], "a\nb\n", &mut state).1,
            "a,b\n"
        );
        assert_eq!(run_args(&["seq", "1", "0", "3"], "", &mut state).0, 1);
    }

    #[test]
    fn files_and_split() {
        let (root, mut state) = scratch("more-files");
        fs::write(root.join("a.txt"), "hello\n").unwrap();
        assert_eq!(run_args(&["truncate", "-s", "3", "a.txt"], "", &mut state).0, 0);
        assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "hel");
        assert_eq!(run_args(&["unlink", "a.txt"], "", &mut state).0, 0);
        assert!(!root.join("a.txt").exists());
        fs::write(root.join("big.txt"), "a\nb\nc\n").unwrap();
        assert_eq!(
            run_args(&["split", "-l", "2", "big.txt", "part"], "", &mut state).0,
            0
        );
        assert_eq!(fs::read_to_string(root.join("partaa")).unwrap(), "a\nb\n");
        assert_eq!(fs::read_to_string(root.join("partab")).unwrap(), "c\n");
        let (status, shown) = run_args(&["mktemp"], "", &mut state);
        assert_eq!(status, 0);
        let made = PathBuf::from(shown.trim());
        assert!(made.exists());
        fs::remove_file(&made).unwrap();
        fs::write(root.join("secret"), "data").unwrap();
        assert_eq!(
            run_args(&["shred", "-n", "1", "-u", "secret"], "", &mut state).0,
            0
        );
        assert!(!root.join("secret").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn blocks_and_formats() {
        let (root, mut state) = scratch("more-dd");
        fs::write(root.join("in"), "abcdef").unwrap();
        assert_eq!(
            run_args(&["dd", "if=in", "of=out", "bs=2", "count=2"], "", &mut state).0,
            0
        );
        assert_eq!(fs::read_to_string(root.join("out")).unwrap(), "abcd");
        assert_eq!(
            run_args(&["printf", "%s-%d\\n", "x", "42"], "", &mut state).1,
            "x-42\n"
        );
        assert_eq!(
            run_args(
                &["printf", "%05d|%-3s|%.2f\\n", "7", "ab", "3.14159"],
                "",
                &mut state
            )
            .1,
            "00007|ab |3.14\n"
        );
        assert_eq!(
            run_args(&["printf", "%s\\n", "a", "b"], "", &mut state).1,
            "a\nb\n"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn conditions() {
        let (root, mut state) = scratch("more-test");
        fs::write(root.join("f"), "x").unwrap();
        assert_eq!(run_args(&["test", "-f", "f"], "", &mut state).0, 0);
        assert_eq!(run_args(&["test", "-d", "f"], "", &mut state).0, 1);
        assert_eq!(run_args(&["test", "abc", "=", "abc"], "", &mut state).0, 0);
        assert_eq!(run_args(&["test", "3", "-gt", "5"], "", &mut state).0, 1);
        assert_eq!(run_args(&["[", "-e", "f", "]"], "", &mut state).0, 0);
        assert_eq!(run_args(&["[", "!", "-e", "nope", "]"], "", &mut state).0, 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn base64_round_trip() {
        let mut state = State::new();
        let (_, encoded) = run_args(&["base64"], "hello", &mut state);
        assert_eq!(encoded, "aGVsbG8=\n");
        let (_, decoded) = run_args(&["base64", "-d"], &encoded, &mut state);
        assert_eq!(decoded, "hello");
    }

    #[test]
    fn file_and_hex() {
        let (root, mut state) = scratch("more-file");
        let png = [0x89u8, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0];
        fs::write(root.join("img.png"), png).unwrap();
        let (_, shown) = run_args(&["file", "img.png"], "", &mut state);
        assert!(shown.contains("PNG"), "{shown}");
        let (_, dump) = run_args(&["xxd", "img.png"], "", &mut state);
        assert!(dump.contains("8950"), "{dump}");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn xargs_shuf_and_whereis() {
        let mut state = State::new();
        assert_eq!(
            run_args(&["xargs", "-n", "2"], "a b c", &mut state).1,
            "a b\nc\n"
        );
        let (_, shown) = run_args(&["shuf", "-n", "2"], "a\nb\nc\n", &mut state);
        assert_eq!(shown.lines().count(), 2);
        let (_, shown) = run_args(&["whereis", "cargo"], "", &mut state);
        assert!(shown.contains("cargo"), "{shown}");
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("5").unwrap().as_secs(), 5);
        assert_eq!(parse_duration("2m").unwrap().as_secs(), 120);
        assert!(parse_duration("soon").is_err());
    }
}
