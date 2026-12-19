//! Compile DOS MECCA source to a display stream.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use imp_paths::{PathError, SysPath};

/// Source format, which determines whether literal runs are compressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    /// `.mec`, for regular compiled displays.
    Mec,
    /// `.mer`, for RIPscrip compiled displays.
    Mer,
}

impl SourceKind {
    /// Identify a source format by its case-insensitive extension.
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?;
        if ext.eq_ignore_ascii_case("mec") {
            Some(Self::Mec)
        } else if ext.eq_ignore_ascii_case("mer") {
            Some(Self::Mer)
        } else {
            None
        }
    }

    /// The extension of the primary output.
    pub const fn output_extension(self) -> &'static str {
        self.output_extensions()[0]
    }

    /// The extensions of all compiled variants of this source.
    pub const fn output_extensions(self) -> &'static [&'static str] {
        match self {
            Self::Mec => &["bbs", "gbs"],
            Self::Mer => &["rbs"],
        }
    }
}

/// A compile-time error.
#[derive(Debug, thiserror::Error)]
pub enum CompileError {
    /// Invalid source or include path.
    #[error(transparent)]
    Path(#[from] PathError),
    /// Source could not be read.
    #[error("cannot read {path}: {source}")]
    Read {
        /// Source filename.
        path: PathBuf,
        /// Underlying error.
        source: std::io::Error,
    },
    /// Invalid command, operand, or label.
    #[error("{path}:{line}: {message}")]
    Syntax {
        /// Source filename.
        path: PathBuf,
        /// One-based line number.
        line: usize,
        /// Reason for failure.
        message: String,
    },
}

/// Compile `source` using confined paths for source and include files.
///
/// # Errors
///
/// Returns I/O or syntax errors with source locations.
pub fn compile(paths: &SysPath, source: &str, kind: SourceKind) -> Result<Vec<u8>, CompileError> {
    let path = paths.resolve_existing(source)?;
    let mut compiler = Compiler {
        paths,
        compress: kind == SourceKind::Mec,
        out: Vec::new(),
        labels: BTreeMap::new(),
        patches: Vec::new(),
        colour: 0x87,
        saved: None,
        includes: Vec::new(),
    };
    compiler.file(&path)?;
    for (name, offset, source, line) in compiler.patches {
        let location = compiler
            .labels
            .get(&name)
            .copied()
            .ok_or_else(|| syntax(&source, line, format!("undefined MECCA label `{name}`")))?;
        if location > 99_999 {
            return Err(syntax(
                &source,
                line,
                format!("label `{name}` exceeds five-digit offset"),
            ));
        }
        compiler.out[offset..offset + 5].copy_from_slice(format!("{location:05}").as_bytes());
    }
    Ok(compiler.out)
}

struct Compiler<'a> {
    paths: &'a SysPath,
    compress: bool,
    out: Vec<u8>,
    labels: BTreeMap<String, usize>,
    patches: Vec<(String, usize, PathBuf, usize)>,
    colour: u8,
    saved: Option<u8>,
    includes: Vec<PathBuf>,
}

impl Compiler<'_> {
    fn file(&mut self, path: &Path) -> Result<(), CompileError> {
        if self.includes.len() >= 16 || self.includes.iter().any(|parent| parent == path) {
            return Err(syntax(
                path,
                1,
                "cyclic or excessively nested MECCA include",
            ));
        }
        let input = crate::files::read_bytes(path).map_err(|source| CompileError::Read {
            path: path.to_owned(),
            source,
        })?;
        self.includes.push(path.to_owned());
        let input: Vec<u8> = input
            .into_iter()
            .take_while(|&b| b != 0x1a)
            .filter(|&b| b != b'\r')
            .collect();
        let mut remaining = input.as_slice();
        let mut line = 1;
        while let Some((&byte, rest)) = remaining.split_first() {
            match byte {
                b'\n' => {
                    self.out.extend_from_slice(b"\r\n");
                    line += 1;
                    remaining = rest;
                }
                b'[' if rest.first() == Some(&b'[') => {
                    self.out.push(b'[');
                    remaining = &rest[1..];
                }
                b'[' => {
                    let end = rest
                        .iter()
                        .position(|&b| b == b']')
                        .ok_or_else(|| syntax(path, line, "unterminated MECCA bracket"))?;
                    let command = imp_legacy::text::cp437(&rest[..end]).to_ascii_lowercase();
                    self.commands(&command, path, line)?;
                    line += command.split('\n').count() - 1;
                    remaining = &rest[end + 1..];
                }
                _ => {
                    let len = remaining.iter().take_while(|&&next| next == byte).count();
                    if self.compress && len >= 4 {
                        let count = len.to_le_bytes()[0];
                        if matches!(len, 10 | 13 | 26) {
                            self.out.extend_from_slice(&[byte, 0x19, byte, count - 1]);
                        } else {
                            self.out.extend_from_slice(&[0x19, byte, count]);
                        }
                    } else {
                        self.out.extend_from_slice(&remaining[..len]);
                    }
                    remaining = &remaining[len..];
                }
            }
            if self.out.len() > crate::files::MAX_FILE_BYTES {
                return Err(syntax(path, line, "compiled MECCA display exceeds 2 MiB"));
            }
        }
        self.includes.pop();
        Ok(())
    }

    #[allow(clippy::too_many_lines)]
    fn commands(&mut self, commands: &str, path: &Path, line: usize) -> Result<(), CompileError> {
        let mut remaining = commands;
        while let Some(word) = next_word(&mut remaining, true) {
            let fail = |message| syntax(path, line, message);
            match word {
                "comment" => break,
                "include" => {
                    let name = arg(&mut remaining).map_err(fail)?;
                    let parent = path
                        .parent()
                        .ok_or_else(|| fail("source has no parent directory"))?;
                    let target = format!("{}\\{name}", parent.display());
                    self.file(&self.paths.resolve_existing(&target)?)?;
                }
                "goto" => {
                    let label = arg(&mut remaining).map_err(fail)?;
                    self.out.extend_from_slice(b"\x0fV");
                    self.patches
                        .push((label.to_owned(), self.out.len(), path.to_owned(), line));
                    self.out.extend_from_slice(b"00000");
                }
                "label" => {
                    self.labels.insert(
                        arg(&mut remaining).map_err(fail)?.to_owned(),
                        self.out.len(),
                    );
                }
                "acs" | "acsfile" => {
                    let value = next_word(&mut remaining, false)
                        .ok_or_else(|| fail("expected access expression"))?;
                    self.out
                        .extend_from_slice(&[0x10, if word == "acs" { b'a' } else { b'f' }]);
                    self.out.extend_from_slice(value.as_bytes());
                    self.out.push(b' ');
                }
                "locate" | "textsize" => {
                    self.out.extend_from_slice(if word == "locate" {
                        b"\x16\x08"
                    } else {
                        b"\x17g"
                    });
                    for _ in 0..2 {
                        self.out
                            .push(number(arg(&mut remaining).map_err(fail)?).map_err(fail)?);
                    }
                }
                "msg_attr" | "setpriv" => {
                    let bytes = arg(&mut remaining).map_err(fail)?.as_bytes();
                    self.out.extend_from_slice(if word == "msg_attr" {
                        b"\x17\x0dB"
                    } else {
                        b"\x17s"
                    });
                    self.out.push(bytes[0].to_ascii_uppercase());
                }
                "menu_cmd" => {
                    let name = arg(&mut remaining).map_err(fail)?;
                    let operation = if name == "msg_browse" {
                        0x01a5
                    } else {
                        name.parse::<u16>().map_err(|_| {
                            syntax(path, line, format!("unknown menu operation `{name}`"))
                        })?
                    };
                    self.out.extend_from_slice(b"\x17r");
                    self.out.extend_from_slice(&operation.to_be_bytes());
                }
                "fg" | "bg" | "on" => {
                    let name = arg(&mut remaining).map_err(fail)?;
                    let value = dos_colour(name)
                        .ok_or_else(|| syntax(path, line, format!("unknown colour `{name}`")))?;
                    if word == "on" {
                        let previous = colour_bytes(self.colour);
                        if !self.out.ends_with(&previous) {
                            return Err(fail("`on` must follow a colour"));
                        }
                        self.out.truncate(self.out.len() - previous.len());
                    }
                    let value = if word == "fg" {
                        (self.colour & 0xf0) | value
                    } else {
                        (self.colour & 0x8f) | ((value & 7) << 4)
                    };
                    self.set_colour(value);
                }
                "dim" => self.set_colour(self.colour & !8),
                "bright" => self.set_colour(self.colour | 8),
                "steady" => self.set_colour(self.colour | 0x80),
                "save" => self.saved = Some(self.colour),
                "load" => self.set_colour(self.saved.unwrap_or(0x80)),
                "restore" => self.colour = self.saved.unwrap_or(0x80),
                "v4color" => {
                    let foreground = arg(&mut remaining).map_err(fail)?;
                    let background = arg(&mut remaining).map_err(fail)?;
                    let style = imp_term::Style::parse_extended(foreground, background)
                        .ok_or_else(|| fail("v4color expects two idx:NN or rgb:RRGGBB colours"))?;
                    self.out.extend(style.extension_bytes());
                }
                "magenta" => {
                    self.colour = 0x85;
                    self.out.extend_from_slice(b"\x16\x01\x10\x05");
                }
                _ => {
                    if let Some(name) = word.strip_prefix('/') {
                        self.labels.insert(name.to_owned(), self.out.len());
                    } else if let Some(colour) = dos_colour(word) {
                        self.set_colour(0x80 | colour);
                    } else if let Some(bytes) = opcode(word) {
                        self.out.extend_from_slice(bytes);
                    } else if let Some((code, key)) = class_guard(word) {
                        self.out.extend_from_slice(&[0x10, code, key]);
                    } else if let Ok(value) = number(word) {
                        self.out.push(value);
                    } else {
                        return Err(syntax(
                            path,
                            line,
                            format!("unknown MECCA directive `{word}`"),
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    fn set_colour(&mut self, colour: u8) {
        self.colour = colour;
        self.out.extend_from_slice(&colour_bytes(colour));
    }
}

fn syntax(path: &Path, line: usize, message: impl Into<String>) -> CompileError {
    CompileError::Syntax {
        path: path.to_owned(),
        line,
        message: message.into(),
    }
}

fn next_word<'a>(input: &mut &'a str, comma: bool) -> Option<&'a str> {
    let delimiter = |ch: char| ch.is_ascii_whitespace() || ch == ';' || (comma && ch == ',');
    let tail = input.trim_start_matches(delimiter);
    if tail.is_empty() {
        return None;
    }
    let end = tail.find(delimiter).unwrap_or(tail.len());
    *input = &tail[end..];
    Some(&tail[..end])
}

fn arg<'a>(input: &mut &'a str) -> Result<&'a str, &'static str> {
    next_word(input, true).ok_or("missing MECCA operand")
}

fn number(input: &str) -> Result<u8, &'static str> {
    input
        .parse::<u32>()
        .map(|n| n.to_le_bytes()[0])
        .map_err(|_| "expected decimal byte")
}

fn dos_colour(name: &str) -> Option<u8> {
    [
        "black",
        "blue",
        "green",
        "cyan",
        "red",
        "magenta",
        "brown",
        "gray",
        "darkgray",
        "lightblue",
        "lightgreen",
        "lightcyan",
        "lightred",
        "lightmagenta",
        "yellow",
        "white",
    ]
    .iter()
    .position(|&colour| colour == name)
    .and_then(|index| u8::try_from(index).ok())
}

fn colour_bytes(colour: u8) -> Vec<u8> {
    if colour >= 0xa0 {
        vec![0x16, 1, colour - 0x80]
    } else {
        vec![0x16, 1, 0x10, colour | 0x80]
    }
}

fn class_guard(name: &str) -> Option<(u8, u8)> {
    let (&key, suffix) = name.as_bytes().split_first()?;
    let code = match suffix {
        b"line" => b'L',
        b"below" => b'B',
        b"equal" => b'Q',
        b"xclude" => b'X',
        b"file" => b'F',
        _ => return None,
    };
    Some((code, key.to_ascii_uppercase()))
}

// Encodings verified with original probes against the lab compiler.
fn opcode(name: &str) -> Option<&'static [u8]> {
    Some(match name {
        "ansopt" => b"\x06\x16",
        "ansreq" => b"\x06\x15",
        "b1200" => b"\x17\x021",
        "b2400" => b"\x17\x022",
        "b9600" => b"\x17\x029",
        "blink" => b"\x16\x02",
        "bs" => b"\x08",
        "choice" => b"\x0fU",
        "ckoff" => b"\x02",
        "ckon" => b"\x03",
        "cleol" => b"\x16\x07",
        "cls" => b"\x0c",
        "color" | "colour" => b"\x0fE",
        "cr" => b"\r",
        "delete" => b"\x17D",
        "display" => b"\x0fS",
        "dl" => b"\x06\x18",
        "dos" => b"\x0fC",
        "down" => b"\x16\x04",
        "endcolor" | "endcolour" => b"\x0fe",
        "endrip" => b"\x0fI",
        "enter" => b"\x01",
        "exit" => b"\x17E",
        "expert" => b"\x17HE",
        "first" | "fname" => b"\x06\x06",
        "hangup" => b"\x06\x0e",
        "hotflash" => b"\x17HH",
        "ibmchars" => b"\x17d",
        "ifexist" => b"\x17i",
        "ifkey" => b"\x17kI",
        "islocal" => b"\x17IL",
        "isremote" => b"\x17IR",
        "key_poke" => b"\x17P",
        "leave_comment" => b"\x17K",
        "left" => b"\x16\x05",
        "lf" => b"\n",
        "link" => b"\x17L",
        "log" => b"\x17A",
        "menu" => b"\x0fR",
        "mex" => b"\x17n",
        "more" => b"\x04",
        "moreoff" => b"\x0b",
        "moreon" => b"\x05",
        "msg_checkmail" => b"\x17C",
        "msg_conf" => b"\x17\x0daC",
        "msg_echo" => b"\x17\x0daE",
        "msg_local" => b"\x17\x0daL",
        "msg_matrix" => b"\x17\x0daM",
        "nocolor" | "nocolour" => b"\x0f^",
        "norip" => b"\x0fH",
        "novice" => b"\x17HN",
        "onexit" => b"\x0fF",
        "open" => b"\x0fO",
        "pause" => b"\x06\x07",
        "quit" => b"\x0fQ",
        "quote" => b"\x06\x01",
        "ratio" => b"\x06\x19",
        "readln" => b"\x0fN",
        "regular" => b"\x17HR",
        "remain" => b"\x06\x0f",
        "repeat" => b"\x19",
        "repeatseq" => b"\x16\x19",
        "right" => b"\x16\x06",
        "rip" => b"\x0fG",
        "ripdisplay" => b"\x17v",
        "ripsend" => b"\x17V",
        "sys_name" => b"\x17\x03",
        "syscall" => b"\x06\x11",
        "sysop_name" => b"\x17\x04",
        "tab" => b"\t",
        "top" => b"\x0fT",
        "ul" => b"\x06\x17",
        "up" => b"\x16\x03",
        "user" => b"\x06\x02",
        "usercall" => b"\x06\x05",
        "write" => b"\x17W",
        "xtern_run" => b"\x17XR",
        _ => return None,
    })
}
