//! Runs a parsed line on a worker thread: built-ins in place, programs as child processes.

use std::fs::{self, File};
use std::io::{Read, Write as _};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use async_channel::{Receiver, Sender};

use super::State;
use super::builtins::{self, Effects, Io};
use super::parse::{Connector, Line, Pipeline, Redirect};

/// What a running line reports to the window.
pub enum Output {
    /// Text for the screen; `error` text came from stderr.
    Text { text: String, error: bool },
    /// The line is over: the shell as it is now, and what it asked of the window.
    Done { state: State, effects: Effects },
}

/// What the window and the worker both hold.
#[derive(Clone)]
struct Shared {
    sender: Sender<Output>,
    /// Input of the program being run, for what is typed while it runs.
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    /// Process ids of the programs running, for `stop` to kill them.
    pids: Arc<Mutex<Vec<u32>>>,
    stopped: Arc<AtomicBool>,
}

impl Shared {
    fn emit(&self, output: Output) {
        // The tab may be closed already: no one left to tell.
        let _ = self.sender.send_blocking(output);
    }

    fn error(&self, text: String) {
        self.emit(Output::Text { text, error: true });
    }
}

/// A line being run.
pub struct Job {
    pub events: Receiver<Output>,
    shared: Shared,
}

impl Job {
    pub fn start(line: Line, state: State) -> Self {
        let (sender, events) = async_channel::unbounded();
        let shared = Shared {
            sender,
            stdin: Arc::default(),
            pids: Arc::default(),
            stopped: Arc::default(),
        };
        let worker = shared.clone();
        std::thread::spawn(move || {
            let (state, effects) = run_line(&line, state, &worker);
            worker.emit(Output::Done { state, effects });
        });
        Self { events, shared }
    }

    /// Type `line` into the running program.
    pub fn send(&self, line: &str) -> bool {
        let Ok(mut stdin) = self.shared.stdin.lock() else {
            return false;
        };
        stdin.as_mut().is_some_and(|pipe| {
            pipe.write_all(format!("{line}\n").as_bytes())
                .and_then(|()| pipe.flush())
                .is_ok()
        })
    }

    /// Stop the line, and every program it started with them.
    pub fn stop(&self) {
        self.shared.stopped.store(true, Ordering::SeqCst);
        if let Ok(mut stdin) = self.shared.stdin.lock() {
            *stdin = None;
        }
        if let Ok(pids) = self.shared.pids.lock() {
            for pid in pids.iter() {
                kill_tree(*pid);
            }
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Kill program `pid` and what it started: a killed parent leaves its children holding the output.
fn kill_tree(pid: u32) {
    let id = pid.to_string();
    let mut killer = if cfg!(windows) {
        let mut command = Command::new("taskkill");
        command.args(["/T", "/F", "/PID", &id]);
        command
    } else {
        // Each program leads its own group (see `hide`): this kills the whole group.
        let mut command = Command::new("kill");
        command.args(["-9", "--", &format!("-{id}")]);
        command
    };
    hide(&mut killer);
    // Best effort: the program may be gone already.
    let _ = killer.stdout(Stdio::null()).stderr(Stdio::null()).status();
}

/// No console window flashing up on Windows; its own process group elsewhere.
fn hide(command: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
}

fn run_line(line: &Line, mut state: State, shared: &Shared) -> (State, Effects) {
    let mut effects = Effects::default();
    for (connector, pipeline) in line {
        let runs = match connector {
            Connector::Always => true,
            Connector::And => state.status == 0,
            Connector::Or => state.status != 0,
        };
        if !runs {
            continue;
        }
        state.status = run_pipeline(pipeline, &mut state, &mut effects, shared);
        if effects.exit.is_some() || shared.stopped.load(Ordering::SeqCst) {
            break;
        }
    }
    (state, effects)
}

/// What a stage of a pipeline reads.
enum Input {
    Nothing,
    Bytes(Vec<u8>),
    Pipe(ChildStdout),
}

impl Input {
    fn into_bytes(self) -> Option<Vec<u8>> {
        match self {
            Input::Nothing => None,
            Input::Bytes(bytes) => Some(bytes),
            Input::Pipe(mut pipe) => {
                let mut bytes = Vec::new();
                // A broken pipe keeps what was read before it.
                let _ = pipe.read_to_end(&mut bytes);
                Some(bytes)
            }
        }
    }
}

/// How the last stage ended, known once its program is waited for.
enum Last {
    Status(i32),
    /// Index in the programs of the pipeline.
    Child(usize),
}

/// Where a stage reads and writes, from its redirections.
#[derive(Default)]
struct Targets {
    out: Option<File>,
    err: Option<File>,
    err_to_out: bool,
    input: Option<Vec<u8>>,
}

fn open_targets(redirects: &[Redirect], state: &State) -> Result<Targets, String> {
    let mut targets = Targets::default();
    let name = |word| state.expand(word).join(" ");
    let open = |path: &str, append: bool| {
        fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(append)
            .truncate(!append)
            .open(state.resolve(path))
            .map_err(|err| format!("godshell: {path}: {err}\n"))
    };
    for redirect in redirects {
        match redirect {
            Redirect::Out { target, append } => targets.out = Some(open(&name(target), *append)?),
            Redirect::Err { target, append } => targets.err = Some(open(&name(target), *append)?),
            Redirect::ErrToOut => targets.err_to_out = true,
            Redirect::In(target) => {
                let path = name(target);
                let bytes = fs::read(state.resolve(&path))
                    .map_err(|err| format!("godshell: {path}: {err}\n"))?;
                targets.input = Some(bytes);
            }
        }
    }
    Ok(targets)
}

fn run_pipeline(
    pipeline: &Pipeline,
    state: &mut State,
    effects: &mut Effects,
    shared: &Shared,
) -> i32 {
    let mut input = Input::Nothing;
    let mut last = Last::Status(0);
    let mut children: Vec<Child> = Vec::new();
    let mut readers: Vec<JoinHandle<()>> = Vec::new();
    for (index, command) in pipeline.iter().enumerate() {
        let is_last = index + 1 == pipeline.len();
        let args: Vec<String> = command
            .words
            .iter()
            .flat_map(|word| state.expand(word))
            .collect();
        let mut targets = match open_targets(&command.redirects, state) {
            Ok(targets) => targets,
            Err(message) => {
                shared.error(message);
                last = Last::Status(1);
                break;
            }
        };
        if let Some(bytes) = targets.input.take() {
            input = Input::Bytes(bytes);
        }
        if args.is_empty() {
            continue;
        }
        let taken = std::mem::replace(&mut input, Input::Nothing);
        if builtins::is_builtin(&args[0]) {
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let io = Io {
                input: taken.into_bytes(),
                out: &mut out,
                effects,
            };
            let status = builtins::run(&args, io, &mut err, state);
            if targets.err_to_out {
                out.append(&mut err);
            }
            write_or_show(err, targets.err.as_mut(), true, shared);
            if is_last {
                write_or_show(out, targets.out.as_mut(), false, shared);
            } else {
                input = Input::Bytes(out);
            }
            last = Last::Status(status);
            continue;
        }
        let Some(program) = state.find_program(&args[0]) else {
            shared.error(format!("godshell: command not found: {}\n", args[0]));
            last = Last::Status(127);
            continue;
        };
        let mut child = Command::new(program);
        child
            .args(&args[1..])
            .current_dir(&state.cwd)
            .env_clear()
            .envs(&state.vars);
        child.env("PYTHONUNBUFFERED", "1");
        if is_last && targets.out.is_none() {
            // Output shown here keeps its colours, as it would on a terminal.
            child.envs([
                ("FORCE_COLOR", "1"),
                ("CLICOLOR_FORCE", "1"),
                ("CARGO_TERM_COLOR", "always"),
            ]);
        }
        hide(&mut child);
        let mut feed = None;
        child.stdin(match taken {
            Input::Pipe(pipe) => Stdio::from(pipe),
            Input::Bytes(bytes) => {
                feed = Some(bytes);
                Stdio::piped()
            }
            Input::Nothing if index == 0 => Stdio::piped(),
            Input::Nothing => Stdio::null(),
        });
        let out_copy = targets.out.as_ref().and_then(|file| file.try_clone().ok());
        child.stdout(targets.out.take().map_or_else(Stdio::piped, Stdio::from));
        child.stderr(match (targets.err.take(), targets.err_to_out, out_copy) {
            (Some(file), _, _) | (None, true, Some(file)) => Stdio::from(file),
            _ => Stdio::piped(),
        });
        let mut child = match child.spawn() {
            Ok(child) => child,
            Err(err) => {
                shared.error(format!("godshell: {}: {err}\n", args[0]));
                last = Last::Status(126);
                continue;
            }
        };
        if let Some(mut pipe) = child.stdin.take() {
            match feed {
                Some(bytes) => {
                    std::thread::spawn(move || {
                        // The program may stop reading early; that is its right.
                        let _ = pipe.write_all(&bytes);
                    });
                }
                None => {
                    if let Ok(mut stdin) = shared.stdin.lock() {
                        *stdin = Some(pipe);
                    }
                }
            }
        }
        if let Some(stdout) = child.stdout.take() {
            if is_last {
                readers.push(stream(stdout, false, shared.clone()));
            } else {
                input = Input::Pipe(stdout);
            }
        }
        if let Some(stderr) = child.stderr.take() {
            readers.push(stream(stderr, !targets.err_to_out, shared.clone()));
        }
        if let Ok(mut pids) = shared.pids.lock() {
            pids.push(child.id());
        }
        // Stopped while it was being launched: `stop` did not see it.
        if shared.stopped.load(Ordering::SeqCst) {
            kill_tree(child.id());
        }
        children.push(child);
        last = Last::Child(children.len() - 1);
    }
    // A pipe left unread (its reader failed to start) must not keep its writer waiting.
    drop(input);
    for reader in readers {
        let _ = reader.join();
    }
    let status = wait_all(children, &last);
    if let Ok(mut pids) = shared.pids.lock() {
        pids.clear();
    }
    if let Ok(mut stdin) = shared.stdin.lock() {
        *stdin = None;
    }
    if shared.stopped.load(Ordering::SeqCst) {
        130
    } else {
        status
    }
}

/// Wait for every program of the pipeline; the status is the last one's.
fn wait_all(children: Vec<Child>, last: &Last) -> i32 {
    let mut status = match last {
        Last::Status(status) => *status,
        Last::Child(_) => 1,
    };
    for (index, mut child) in children.into_iter().enumerate() {
        if let (Ok(exit), Last::Child(at)) = (child.wait(), last)
            && *at == index
        {
            status = exit.code().unwrap_or(1);
        }
    }
    status
}

fn write_or_show(bytes: Vec<u8>, file: Option<&mut File>, error: bool, shared: &Shared) {
    if bytes.is_empty() {
        return;
    }
    match file {
        Some(file) => {
            if let Err(err) = file.write_all(&bytes) {
                shared.error(format!("godshell: cannot write: {err}\n"));
            }
        }
        None => {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            shared.emit(Output::Text { text, error });
        }
    }
}

/// Forward what a program prints, as it prints it.
fn stream(mut pipe: impl Read + Send + 'static, error: bool, shared: Shared) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let mut buffer = vec![0_u8; 64 * 1024];
        let mut pending = Vec::new();
        while let Ok(read) = pipe.read(&mut buffer) {
            if read == 0 {
                break;
            }
            pending.extend_from_slice(&buffer[..read]);
            // Keep a character cut in two by the read for the next one.
            let complete = match std::str::from_utf8(&pending) {
                Err(err) if err.error_len().is_none() => err.valid_up_to(),
                _ => pending.len(),
            };
            let text = String::from_utf8_lossy(&pending[..complete]).into_owned();
            pending.drain(..complete);
            shared.emit(Output::Text { text, error });
        }
        if !pending.is_empty() {
            let text = String::from_utf8_lossy(&pending).into_owned();
            shared.emit(Output::Text { text, error });
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::parse::parse;

    /// Run `line` to its end: the text it showed, and the shell it left.
    fn run(line: &str, state: State) -> (String, State) {
        let job = Job::start(parse(line).unwrap(), state);
        let mut text = String::new();
        loop {
            match job.events.recv_blocking().unwrap() {
                Output::Text { text: part, .. } => text.push_str(&part),
                Output::Done { state, .. } => return (text, state),
            }
        }
    }

    #[test]
    fn pipes_connectors_and_redirects() {
        let root = std::env::temp_dir().join(format!("godshell-run-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let mut state = State::new();
        state.cwd = root.clone();
        let (text, state) = run(
            "echo b a | sort; echo c > f.txt && cat f.txt || echo no",
            state,
        );
        assert_eq!(text, "b a\nc\n");
        let (text, state) = run("nothing-like-this-exists && echo yes || echo $?", state);
        assert!(text.ends_with("127\n"), "{text}");
        let (text, _) = run("cat < f.txt | wc -l", state);
        assert_eq!(text, "1\n");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn runs_programs_and_pipes_them() {
        let (text, state) = run("cargo --version | grep cargo", State::new());
        assert_eq!(state.status, 0, "{text}");
        assert!(text.contains("cargo"), "{text}");
    }
}
