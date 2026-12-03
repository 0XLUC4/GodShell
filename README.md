<p align="center">
  <img src="assets/logo.png" alt="GodShell icon" width="128" height="128">
</p>

<h1 align="center">GodShell</h1>

<p align="center">
  A desktop terminal with its own shell, written in pure Rust.
</p>

GodShell does not wrap PowerShell, cmd or Bash. It parses and runs command lines itself, ships its core commands as builtins, and launches external programs from your `PATH` in a pseudo-terminal. Vim and Neovim installed outside `PATH` are found too: Git's `vim`, Vim, Neovim.

Running `git` or `vim` directly from the prompt installs the program if needed, then runs the original command with its arguments. On Windows this uses WinGet (Windows App Installer) for the current user. On macOS it uses Homebrew. On Linux it uses APT, DNF, YUM, Pacman, Zypper, or APK, with `sudo` if needed.

## Features

- **Native UI** built with GPUI, with light and dark themes that follow the program running: open a light or dark CLI and the window takes its side.
- **Own shell language** with quotes, variables, `~` expansion and `*` / `?` wildcards.
- **Pipes and redirections**: `|`, `>`, `>>`, `<`, `2>`, `2>>`, `2>&1`.
- **Command chaining**: `;`, `&&`, `||`.
- **Full-screen programs**: `vim`, `nvim`, `claude`, `ssh` and the rest run in a real terminal, mouse wheel included when they ask for it. In full-screen programs, GodShell sends Ctrl+W, Ctrl+T and Ctrl+V to the program. Use Ctrl+Shift+W/T for tabs and Ctrl+Shift+V to paste.
- **Word of God**: press `F7` to latch the looping CPU counter shown in the title bar and type the word it picks, with the same algorithm and [vocabulary](https://github.com/cia-foundation/TempleOS/blob/archive/Adam/God/Vocab.DD) as TempleOS (public domain).
- **Persistent session settings**: theme, font size, window size and up to 2,000 history entries.

## Builtin commands

| Area | Commands |
| --- | --- |
| Files | `ls` `cd` `pwd` `cat` `cp` `mv` `rm` `mkdir` `touch` `rmdir` `ln` `readlink` `realpath` `basename` `dirname` `stat` `chmod` `chown` `chgrp` `du` `tree` `find` `pushd` `popd` `dirs` `dd` `file` `mktemp` `split` `shred` `truncate` `unlink` |
| Text | `echo` `grep` `head` `tail` `sort` `uniq` `wc` `cut` `tr` `tee` `diff` `cmp` `less` `more` `base64` `expand` `fold` `nl` `paste` `printf` `seq` `shuf` `tac` `xargs` `xxd` `join` `od` `column` `md5sum` `sha1sum` `sha256sum` |
| Environment | `env` `export` `unset` `which` `type` `printenv` `whereis` `man` |
| System | `date` `uname` `hostname` `whoami` `sleep` `timeout` `true` `false` `df` `free` `top` `pgrep` `pkill` `killall` `id` `groups` `who` `users` `nice` `renice` `nohup` (and `ps` `kill` on Windows) |
| Shell | `test` `[` `alias` `unalias` `read` `source` `.` `eval` `exec` |
| Jobs | `jobs` `fg` `bg` `wait` |
| Session | `clear` `history` `help` `exit` |

`top` prints a snapshot (there is no live refresh), and the job commands have no background jobs to work on because `&` is not a connector.

### Coming from Windows `cmd`

Everything `cmd` has is here under its Linux name, written in Rust so it works the same on Windows, Linux and macOS:

| `cmd` | GodShell | `cmd` | GodShell |
| --- | --- | --- | --- |
| `dir` | `ls` | `fc`, `comp` | `diff`, `cmp` |
| `cd`, `chdir` | `cd` | `find` (text) | `grep` |
| `cls` | `clear` | `findstr` | `grep` |
| `copy`, `xcopy` | `cp` (`-r` for folders) | `more` | `more`, `less` |
| `move`, `ren` | `mv` | `sort` | `sort` |
| `del`, `erase` | `rm` | `where` | `which` |
| `md` | `mkdir` | `tree` | `tree` |
| `rd` | `rmdir` | `attrib` | `chmod` |
| `mklink` | `ln -s` | `hostname`, `whoami` | `hostname`, `whoami` |
| `type` (a file) | `cat` | `ver` | `uname` |
| `pushd`, `popd` | `pushd`, `popd` | `date`, `time` | `date` (UTC) |
| `path` | `printenv PATH` | `timeout` | `sleep` |
| `set` | `env`, `export` | `tasklist`, `taskkill` | `ps`, `kill` |
| `rem` | `#` | `exit` | `exit` |

Not built in: `for`, `if`, `goto`, `call` and `setlocal` (batch scripting; GodShell has `&&`, `||` and `;`), `assoc`, `ftype`, `color`, `title`, `prompt`, `vol` and `pause`. Network tools such as `ping` and `ipconfig` are programs, not builtins, and run from your `PATH`.

## Examples

```sh
ls src | grep .rs | wc -l
export NAME=GodShell && echo "Hello $NAME"
cat notes.txt | sort | uniq > sorted.txt
find src -name '*.rs' | tee files.txt | wc -l
echo a,b,c | cut -d , -f 2
cargo build 2> errors.log || echo "Build failed: $?"
```

## Build from source

Requires [Rust](https://rustup.rs) 1.90 or newer.

```sh
git clone https://github.com/0XLUC4/GodShell.git
cd GodShell
cargo run --release
```

The binary is written to `target/release/`.

Run the tests with:

```sh
cargo test
```

## Configuration

Settings are saved automatically to:

- **Windows:** `%APPDATA%\GodShell\settings.json`
- **Linux and other Unix systems:** `$XDG_CONFIG_HOME/godshell/settings.json`, or `~/.config/godshell/settings.json`

## License

Licensed under either the [MIT license](https://opensource.org/licenses/MIT) or the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0), at your option.
