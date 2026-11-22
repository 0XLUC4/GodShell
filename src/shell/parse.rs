//! Reads a command line into pipelines: words, quotes, variables, pipes, redirections.

/// A piece of a word, expanded only when the command runs.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    /// Plain text; `quoted` text is never globbed.
    Text { text: String, quoted: bool },
    /// `$NAME`, `${NAME}` or `$?`.
    Var(String),
    /// `~` at the start of a word: the home folder.
    Tilde,
}

pub type Word = Vec<Piece>;

#[derive(Clone, Debug, PartialEq)]
pub enum Redirect {
    /// `> file` or `>> file`.
    Out { target: Word, append: bool },
    /// `2> file` or `2>> file`.
    Err { target: Word, append: bool },
    /// `2>&1`.
    ErrToOut,
    /// `< file`.
    In(Word),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Command {
    pub words: Vec<Word>,
    pub redirects: Vec<Redirect>,
}

/// Commands joined by `|`.
pub type Pipeline = Vec<Command>;

/// What decides whether a pipeline runs, after the one before it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Connector {
    /// First pipeline, or after `;`.
    Always,
    /// After `&&`: only when the one before succeeded.
    And,
    /// After `||`: only when the one before failed.
    Or,
}

pub type Line = Vec<(Connector, Pipeline)>;

#[derive(Debug, PartialEq)]
enum Token {
    Word(Word),
    Op(&'static str),
}

/// Longest first, so `>>` is not read as two `>`.
const OPERATORS: [&str; 10] = ["2>&1", "2>>", "&&", "||", ">>", "2>", "|", ";", ">", "<"];

/// Backslash escapes the next character, except on Windows where it separates folders.
const ESCAPES: bool = !cfg!(windows);

fn is_name(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_'
}

/// Push `text` to the text piece at the end of `word`, starting one if needed.
fn push_text(word: &mut Word, text: &str, quoted: bool) {
    match word.last_mut() {
        Some(Piece::Text {
            text: last,
            quoted: same,
        }) if *same == quoted => last.push_str(text),
        _ => word.push(Piece::Text {
            text: text.to_owned(),
            quoted,
        }),
    }
}

/// Reads one line, a character at a time.
struct Reader {
    chars: Vec<char>,
    at: usize,
}

impl Reader {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn next(&mut self) -> Option<char> {
        let character = self.peek();
        self.at += 1;
        character
    }

    fn starts_with(&self, text: &str) -> bool {
        text.chars()
            .enumerate()
            .all(|(offset, character)| self.chars.get(self.at + offset) == Some(&character))
    }

    /// A `$` expansion, the `$` itself already read; `None` when it is a plain dollar sign.
    fn var(&mut self) -> Result<Option<String>, String> {
        match self.peek() {
            Some('?') => {
                self.at += 1;
                Ok(Some("?".to_owned()))
            }
            Some('{') => {
                self.at += 1;
                let mut name = String::new();
                loop {
                    match self.next() {
                        Some('}') => return Ok(Some(name)),
                        Some(character) => name.push(character),
                        None => return Err("missing } after ${".to_owned()),
                    }
                }
            }
            Some(character) if is_name(character) => {
                let mut name = String::new();
                while let Some(character) = self.peek().filter(|character| is_name(*character)) {
                    name.push(character);
                    self.at += 1;
                }
                Ok(Some(name))
            }
            _ => Ok(None),
        }
    }

    fn word(&mut self) -> Result<Word, String> {
        let mut word = Word::new();
        if self.peek() == Some('~')
            && matches!(
                self.chars.get(self.at + 1),
                None | Some('/' | '\\' | ' ' | '\t' | ';' | '|')
            )
        {
            self.at += 1;
            word.push(Piece::Tilde);
        }
        while let Some(character) = self.peek() {
            if character.is_whitespace() || "|;&<>".contains(character) {
                break;
            }
            self.at += 1;
            match character {
                '\'' => {
                    // Pushed even when empty: `''` is still a word.
                    push_text(&mut word, "", true);
                    loop {
                        match self.next() {
                            Some('\'') => break,
                            Some(inner) => push_text(&mut word, &inner.to_string(), true),
                            None => return Err("missing closing '".to_owned()),
                        }
                    }
                }
                '"' => {
                    push_text(&mut word, "", true);
                    loop {
                        match self.next() {
                            Some('"') => break,
                            Some('\\')
                                if ESCAPES && matches!(self.peek(), Some('"' | '\\' | '$')) =>
                            {
                                let escaped = self.next().unwrap_or('\\');
                                push_text(&mut word, &escaped.to_string(), true);
                            }
                            Some('$') => match self.var()? {
                                Some(name) => word.push(Piece::Var(name)),
                                None => push_text(&mut word, "$", true),
                            },
                            Some(inner) => push_text(&mut word, &inner.to_string(), true),
                            None => return Err("missing closing \"".to_owned()),
                        }
                    }
                }
                '\\' if ESCAPES => match self.next() {
                    Some(escaped) => push_text(&mut word, &escaped.to_string(), true),
                    None => push_text(&mut word, "\\", false),
                },
                '$' => match self.var()? {
                    Some(name) => word.push(Piece::Var(name)),
                    None => push_text(&mut word, "$", false),
                },
                other => push_text(&mut word, &other.to_string(), false),
            }
        }
        Ok(word)
    }
}

fn tokenize(line: &str) -> Result<Vec<Token>, String> {
    let mut reader = Reader {
        chars: line.chars().collect(),
        at: 0,
    };
    let mut tokens = Vec::new();
    loop {
        while reader.peek().is_some_and(char::is_whitespace) {
            reader.at += 1;
        }
        match reader.peek() {
            None | Some('#') => return Ok(tokens),
            Some(_) => {}
        }
        if let Some(op) = OPERATORS.iter().find(|op| reader.starts_with(op)) {
            reader.at += op.len();
            tokens.push(Token::Op(op));
        } else if reader.peek() == Some('&') {
            return Err("running in the background (&) is not supported".to_owned());
        } else {
            tokens.push(Token::Word(reader.word()?));
        }
    }
}

/// Read `line` into pipelines.
pub fn parse(line: &str) -> Result<Line, String> {
    let mut parsed = Line::new();
    let mut connector = Connector::Always;
    let mut pipeline = Pipeline::new();
    let mut command = Command::default();
    let mut tokens = tokenize(line)?.into_iter();
    while let Some(token) = tokens.next() {
        let op = match token {
            Token::Word(word) => {
                command.words.push(word);
                continue;
            }
            Token::Op(op) => op,
        };
        let mut target = || match tokens.next() {
            Some(Token::Word(word)) => Ok(word),
            _ => Err(format!("expected a file name after {op}")),
        };
        let redirect = match op {
            ">" | ">>" => Some(Redirect::Out {
                target: target()?,
                append: op == ">>",
            }),
            "2>" | "2>>" => Some(Redirect::Err {
                target: target()?,
                append: op == "2>>",
            }),
            "<" => Some(Redirect::In(target()?)),
            "2>&1" => Some(Redirect::ErrToOut),
            _ => None,
        };
        if let Some(redirect) = redirect {
            command.redirects.push(redirect);
            continue;
        }
        if command.words.is_empty() {
            return Err(format!("nothing before {op}"));
        }
        pipeline.push(std::mem::take(&mut command));
        if op != "|" {
            parsed.push((connector, std::mem::take(&mut pipeline)));
            connector = match op {
                "&&" => Connector::And,
                "||" => Connector::Or,
                _ => Connector::Always,
            };
        }
    }
    if !command.words.is_empty() {
        pipeline.push(command);
        parsed.push((connector, pipeline));
    } else if !pipeline.is_empty() || connector != Connector::Always {
        return Err("the line ends too early".to_owned());
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str, quoted: bool) -> Piece {
        Piece::Text {
            text: text.to_owned(),
            quoted,
        }
    }

    #[test]
    fn words_and_quotes() {
        let line = parse(r#"echo 'a b' "c $HOME d" e$X ~/f"#).unwrap();
        let words = &line[0].1[0].words;
        assert_eq!(words[0], vec![text("echo", false)]);
        assert_eq!(words[1], vec![text("a b", true)]);
        assert_eq!(
            words[2],
            vec![
                text("c ", true),
                Piece::Var("HOME".into()),
                text(" d", true)
            ]
        );
        assert_eq!(words[3], vec![text("e", false), Piece::Var("X".into())]);
        assert_eq!(words[4], vec![Piece::Tilde, text("/f", false)]);
        assert_eq!(
            parse("echo ''").unwrap()[0].1[0].words[1],
            vec![text("", true)]
        );
    }

    #[test]
    fn operators() {
        let line = parse("a | b > out 2>&1 && c || d; e").unwrap();
        assert_eq!(line.len(), 4);
        assert_eq!(line[0].1.len(), 2);
        assert_eq!(line[0].1[1].redirects.len(), 2);
        assert_eq!(line[1].0, Connector::And);
        assert_eq!(line[2].0, Connector::Or);
        assert_eq!(line[3].0, Connector::Always);
        assert!(parse("a |").is_err());
        assert!(parse("| a").is_err());
        assert!(parse("echo 'open").is_err());
        assert!(parse("a >").is_err());
        assert!(parse("a; b;").is_ok());
        assert!(parse("# just a comment").unwrap().is_empty());
    }
}
