<p align="center">
  <img src="assets/logo.png" alt="GodShell icon" width="128" height="128">
</p>

<h1 align="center">GodShell</h1>

<p align="center">
  A desktop terminal with its own shell, written in pure Rust.
</p>

GodShell does not wrap PowerShell, cmd or Bash. It parses and runs command lines itself, ships its core commands as builtins, and launches external programs from your `PATH` in a pseudo-terminal.

## Features

- **Native UI** built with GPUI, with light and dark themes.
- **Own shell language** with quotes, variables, `~` expansion and `*` / `?` wildcards.
- **Pipes and redirections**: `|`, `>`, `>>`, `<`, `2>`, `2>>`, `2>&1`.
- **Command chaining**: `;`, `&&`, `||`.
- **Word of God**: press `F7` to latch the looping CPU counter shown in the title bar and type the word it picks, with the same algorithm and [vocabulary](https://github.com/cia-foundation/TempleOS/blob/archive/Adam/God/Vocab.DD) as TempleOS (public domain).
- **Persistent session settings**: theme, font size, window size and up to 2,000 history entries.

## Builtin commands

| Area | Commands |
| --- | --- |
| Files | `ls` `cd` `pwd` `cat` `cp` `mv` `rm` `mkdir` `touch` |
| Text | `echo` `grep` `head` `tail` `sort` `uniq` `wc` |
| Environment | `env` `export` `unset` `which` |
| Session | `clear` `history` `help` `exit` |

## Examples

```sh
ls src | grep .rs | wc -l
export NAME=GodShell && echo "Hello $NAME"
cat notes.txt | sort | uniq > sorted.txt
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
