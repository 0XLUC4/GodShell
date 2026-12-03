//! Programs run in a pseudo-terminal, for those that draw the screen themselves
//! (`claude`, `vim`, `python`, `ssh`…): they see a real terminal, colours, size and keys.

use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

use async_channel::{Receiver, Sender};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};

use super::State;
use super::builtins;
use super::parse::Line;

/// What a program in a pseudo-terminal reports.
pub enum PtyOutput {
    /// What it printed, escape sequences and all.
    Bytes(Vec<u8>),
    /// The program ended with this status.
    Exited(i32),
    /// Everything it printed was read.
    Closed,
}

pub struct PtyJob {
    pub events: Receiver<PtyOutput>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    master: Option<Box<dyn MasterPty + Send>>,
    killer: Box<dyn ChildKiller + Send + Sync>,
}

/// The program and its arguments when `line` is one plain program call, the kind that
/// may want a terminal: no pipe, no redirection, no `&&`, not a built-in.
pub fn interactive_call(line: &Line, state: &State) -> Option<(String, Vec<String>)> {
    let [(_, pipeline)] = line.as_slice() else {
        return None;
    };
    let [command] = pipeline.as_slice() else {
        return None;
    };
    if !command.redirects.is_empty() {
        return None;
    }
    let args: Vec<String> = command
        .words
        .iter()
        .flat_map(|word| state.expand(word))
        .collect();
    let name = args.first()?;
    if builtins::is_builtin(name) {
        return None;
    }
    let mut args = args.into_iter();
    Some((args.next()?, args.collect()))
}

fn size(columns: usize, rows: usize) -> PtySize {
    PtySize {
        rows: rows.clamp(1, u16::MAX as usize) as u16,
        cols: columns.clamp(1, u16::MAX as usize) as u16,
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// Batch files are run by `cmd.exe`, as the console would.
fn command(program: &Path, args: &[String]) -> CommandBuilder {
    let batch = program
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"));
    if cfg!(windows) && batch {
        let mut command = CommandBuilder::new("cmd.exe");
        command.args(["/d", "/c"]);
        command.arg(program);
        command.args(args);
        command
    } else {
        let mut command = CommandBuilder::new(program);
        command.args(args);
        command
    }
}

impl PtyJob {
    pub fn start(
        program: &Path,
        args: &[String],
        state: &State,
        columns: usize,
        rows: usize,
    ) -> Result<Self, String> {
        let pair = native_pty_system()
            .openpty(size(columns, rows))
            .map_err(|err| format!("cannot open a terminal: {err}"))?;
        let mut command = command(program, args);
        command.cwd(&state.cwd);
        command.env_clear();
        for (key, value) in &state.vars {
            command.env(key, value);
        }
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        command.env("TERM_PROGRAM", crate::APP_NAME);
        let mut child = pair
            .slave
            .spawn_command(command)
            .map_err(|err| format!("{}: {err}", program.display()))?;
        // Only the program holds the terminal now: its end closes the output.
        drop(pair.slave);
        let killer = child.clone_killer();
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|err| format!("cannot read the terminal: {err}"))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|err| format!("cannot write to the terminal: {err}"))?;
        let (sender, events) = async_channel::unbounded();
        let output: Sender<PtyOutput> = sender.clone();
        std::thread::spawn(move || {
            let mut buffer = vec![0_u8; 64 * 1024];
            while let Ok(read) = reader.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                if output.send_blocking(PtyOutput::Bytes(buffer[..read].to_vec())).is_err() {
                    return;
                }
            }
            let _ = output.send_blocking(PtyOutput::Closed);
        });
        std::thread::spawn(move || {
            let status = child.wait().map_or(1, |status| status.exit_code() as i32);
            let _ = sender.send_blocking(PtyOutput::Exited(status));
        });
        Ok(Self {
            events,
            writer: Arc::new(Mutex::new(writer)),
            master: Some(pair.master),
            killer,
        })
    }

    /// Type `bytes` into the program.
    pub fn write(&self, bytes: &[u8]) {
        if let Ok(mut writer) = self.writer.lock() {
            // A program gone stops reading; nothing to tell.
            let _ = writer.write_all(bytes).and_then(|()| writer.flush());
        }
    }

    pub fn resize(&self, columns: usize, rows: usize) {
        if let Some(master) = &self.master {
            let _ = master.resize(size(columns, rows));
        }
    }

    /// The program ended: close the terminal so the rest of its output comes out.
    pub fn close(&mut self) {
        if let Some(master) = self.master.take() {
            // Closing a Windows pseudo-console waits for its output to be read: not here.
            std::thread::spawn(move || drop(master));
        }
    }

    pub fn stop(&mut self) {
        let _ = self.killer.kill();
    }
}

impl Drop for PtyJob {
    fn drop(&mut self) {
        self.stop();
        self.close();
    }
}
