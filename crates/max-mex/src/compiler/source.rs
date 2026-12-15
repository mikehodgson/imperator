use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Arc,
};

use super::{Diagnostic, Span, syntax::Width};

const FILE_LIMIT: u64 = 512 * 1024;
const SOURCE_LIMIT: usize = 4 * 1024 * 1024;
const TOKEN_LIMIT: usize = 128 * 1024;
const DIRECTORY_LIMIT: usize = 16 * 1024;
const INCLUDE_LIMIT: usize = 128;
const NESTING_LIMIT: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Symbol {
    OpenBrace,
    CloseBrace,
    OpenParen,
    CloseParen,
    OpenBracket,
    CloseBracket,
    Colon,
    Semicolon,
    Comma,
    Dot,
    Range,
    Ellipsis,
    Assign,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Plus,
    Minus,
    Mul,
    Div,
    Mod,
    BitAnd,
    BitOr,
    And,
    Or,
    Shl,
    Shr,
    Char,
    Int,
    Long,
    Void,
    String,
    Signed,
    Unsigned,
    Struct,
    Array,
    Of,
    Ref,
    If,
    Then,
    Else,
    For,
    While,
    Do,
    Goto,
    Return,
    SizeOf,
}

use Symbol as S;

impl Symbol {
    fn keyword(word: &str) -> Option<Self> {
        Some(match word.to_ascii_lowercase().as_str() {
            "and" => S::And,
            "array" => S::Array,
            "char" => S::Char,
            "do" => S::Do,
            "else" => S::Else,
            "for" => S::For,
            "goto" => S::Goto,
            "if" => S::If,
            "int" => S::Int,
            "long" => S::Long,
            "of" => S::Of,
            "or" => S::Or,
            "ref" => S::Ref,
            "return" => S::Return,
            "shl" => S::Shl,
            "shr" => S::Shr,
            "signed" => S::Signed,
            "sizeof" => S::SizeOf,
            "string" => S::String,
            "struct" => S::Struct,
            "then" => S::Then,
            "unsigned" => S::Unsigned,
            "void" => S::Void,
            "while" => S::While,
            _ => return None,
        })
    }

    fn punctuation(input: &[u8]) -> Option<(Self, usize)> {
        Some(match input {
            [b'.', b'.', b'.', ..] => (S::Ellipsis, 3),
            [b'.', b'.', ..] => (S::Range, 2),
            [b':', b'=', ..] => (S::Assign, 2),
            [b'<', b'>', ..] => (S::Ne, 2),
            [b'<', b'=', ..] => (S::Le, 2),
            [b'>', b'=', ..] => (S::Ge, 2),
            [byte, ..] => (
                match byte {
                    b'(' => S::OpenParen,
                    b')' => S::CloseParen,
                    b'{' => S::OpenBrace,
                    b'}' => S::CloseBrace,
                    b'[' => S::OpenBracket,
                    b']' => S::CloseBracket,
                    b'.' => S::Dot,
                    b':' => S::Colon,
                    b';' => S::Semicolon,
                    b',' => S::Comma,
                    b'=' => S::Eq,
                    b'<' => S::Lt,
                    b'>' => S::Gt,
                    b'+' => S::Plus,
                    b'-' => S::Minus,
                    b'*' => S::Mul,
                    b'/' => S::Div,
                    b'%' => S::Mod,
                    b'|' => S::BitOr,
                    b'&' => S::BitAnd,
                    _ => return None,
                },
                1,
            ),
            [] => return None,
        })
    }
}

pub(super) enum Kind {
    Symbol(Symbol),
    Name(String),
    Integer(u32, Width),
    String(Vec<u8>),
}

pub(super) struct Token {
    pub kind: Kind,
    pub span: Span,
}

pub(super) fn tokens(source: &Path, root: &Path) -> Result<(Vec<Token>, Span), Diagnostic> {
    let span = start(source);
    let root = root
        .canonicalize()
        .map_err(|error| io_error(&span, root, &error))?;
    if !root.is_dir() {
        return Err(Diagnostic::new(span, "system root is not a directory"));
    }
    let source = source
        .canonicalize()
        .map_err(|error| io_error(&span, source, &error))?;
    if !source.starts_with(&root) {
        return Err(Diagnostic::new(
            span,
            "source file is outside the system root",
        ));
    }
    let mut preprocessor = Preprocessor {
        root,
        output: Vec::new(),
        macros: HashMap::new(),
        files: Vec::new(),
        size: 0,
        expanded_size: 0,
        reads: 0,
    };
    let eof = preprocessor.file(&source, &start(&source))?;
    Ok((preprocessor.output, eof))
}

fn start(path: &Path) -> Span {
    Span {
        path: Arc::from(path),
        line: 1,
        column: 1,
    }
}

fn io_error(span: &Span, path: &Path, error: &io::Error) -> Diagnostic {
    Diagnostic::new(span.clone(), format!("{}: {error}", path.display()))
}

struct Branch {
    span: Span,
    active: bool,
    matched: bool,
    saw_else: bool,
}

struct Preprocessor {
    root: PathBuf,
    output: Vec<Token>,
    macros: HashMap<String, Arc<[u8]>>,
    files: Vec<PathBuf>,
    size: usize,
    expanded_size: usize,
    reads: usize,
}

impl Preprocessor {
    fn file(&mut self, path: &Path, from: &Span) -> Result<Span, Diagnostic> {
        if self.files.iter().any(|file| file == path) {
            return Err(Diagnostic::new(
                from.clone(),
                format!("cyclic include of {}", path.display()),
            ));
        }
        if self.files.len() >= NESTING_LIMIT || self.reads >= INCLUDE_LIMIT {
            return Err(Diagnostic::new(
                from.clone(),
                "source include limit exceeded",
            ));
        }
        let metadata = path
            .metadata()
            .map_err(|error| io_error(from, path, &error))?;
        if !metadata.is_file() || metadata.len() > FILE_LIMIT {
            return Err(Diagnostic::new(
                from.clone(),
                format!("{} is not a bounded regular source file", path.display()),
            ));
        }
        let mut bytes = Vec::new();
        File::open(path)
            .and_then(|file| file.take(FILE_LIMIT + 1).read_to_end(&mut bytes))
            .map_err(|error| io_error(from, path, &error))?;
        self.size += bytes.len();
        self.reads += 1;
        if bytes.len() as u64 > FILE_LIMIT || self.size > SOURCE_LIMIT {
            return Err(Diagnostic::new(from.clone(), "source byte limit exceeded"));
        }
        self.files.push(path.to_owned());
        let mut cursor = Cursor::new(&bytes, start(path));
        let mut branches = Vec::new();
        while let Some(byte) = cursor.next_significant() {
            if byte == b'#' {
                let at = cursor.span.clone();
                cursor.advance(1);
                self.directive(cursor.line(), &at, &mut branches)?;
            } else if active(&branches) {
                let token = cursor.token()?;
                let replacement = match &token.kind {
                    Kind::Name(name) => self.macros.get(name).cloned(),
                    _ => None,
                };
                if let Some(replacement) = replacement {
                    self.expanded_size += replacement.len();
                    if self.expanded_size > SOURCE_LIMIT {
                        return Err(Diagnostic::new(
                            token.span,
                            "macro expansion byte limit exceeded",
                        ));
                    }
                    let mut macro_cursor = Cursor::new(&replacement, token.span.clone());
                    while macro_cursor.next_significant().is_some() {
                        let mut expanded = macro_cursor.token().map_err(|error| {
                            Diagnostic::new(
                                token.span.clone(),
                                format!("invalid macro replacement: {}", error.message),
                            )
                        })?;
                        expanded.span = token.span.clone();
                        self.push(expanded)?;
                    }
                } else {
                    self.push(token)?;
                }
            } else {
                cursor.line();
            }
        }
        self.files.pop();
        if let Some(branch) = branches.last() {
            return Err(Diagnostic::new(
                branch.span.clone(),
                "conditional directive without #endif",
            ));
        }
        Ok(cursor.span)
    }

    fn push(&mut self, token: Token) -> Result<(), Diagnostic> {
        if self.output.len() >= TOKEN_LIMIT {
            return Err(Diagnostic::new(token.span, "source token limit exceeded"));
        }
        self.output.push(token);
        Ok(())
    }

    fn directive(
        &mut self,
        line: &[u8],
        at: &Span,
        branches: &mut Vec<Branch>,
    ) -> Result<(), Diagnostic> {
        let (directive, args) = split_word(strip_line_comment(line));
        let error = |message| Diagnostic::new(at.clone(), message);
        match directive {
            b"ifdef" | b"ifndef" => {
                if branches.len() >= NESTING_LIMIT {
                    return Err(error("conditional nesting limit exceeded"));
                }
                let outer = active(branches);
                let exists = self.macros.contains_key(macro_name(args, at)?);
                let active = outer && (exists == (directive == b"ifdef"));
                branches.push(Branch {
                    span: at.clone(),
                    active,
                    matched: active,
                    saw_else: false,
                });
            }
            b"elifdef" | b"elseifdef" | b"else" | b"endif" => {
                let outer = branches
                    .iter()
                    .rev()
                    .nth(1)
                    .is_none_or(|parent| parent.active);
                let branch = branches
                    .last_mut()
                    .ok_or_else(|| error("unmatched conditional directive"))?;
                if directive == b"endif" {
                    no_arguments(args, at)?;
                    branches.pop();
                } else {
                    if branch.saw_else {
                        return Err(error("conditional branch after #else"));
                    }
                    let select = if directive == b"else" {
                        no_arguments(args, at)?;
                        branch.saw_else = true;
                        true
                    } else {
                        self.macros.contains_key(macro_name(args, at)?)
                    };
                    branch.active = outer && !branch.matched && select;
                    branch.matched |= branch.active;
                }
            }
            _ if !active(branches) => {}
            b"define" => {
                let (name, replacement) = split_word(args);
                let name = macro_name(name, at)?;
                if let Some(previous) = self.macros.get(name) {
                    if previous.as_ref() != replacement {
                        return Err(Diagnostic::new(
                            at.clone(),
                            format!("macro `{name}` redefined"),
                        ));
                    }
                } else {
                    self.macros.insert(name.to_owned(), Arc::from(replacement));
                }
            }
            b"undef" => {
                self.macros.remove(macro_name(args, at)?);
            }
            b"include" => {
                let quote = match args.first() {
                    Some(b'<') => b'>',
                    Some(b'"') => b'"',
                    _ => return Err(error("expected a quoted or angle-bracketed include path")),
                };
                let path = args[1..]
                    .strip_suffix(&[quote])
                    .ok_or_else(|| error("unterminated include path"))?;
                let path =
                    std::str::from_utf8(path).map_err(|_| error("include path must be UTF-8"))?;
                let resolved = resolve_include(path, &self.root, at)?;
                self.file(&resolved, at)?;
            }
            b"error" => {
                return Err(Diagnostic::new(
                    at.clone(),
                    format!("#error {}", String::from_utf8_lossy(args)),
                ));
            }
            _ => {
                return Err(Diagnostic::new(
                    at.clone(),
                    format!(
                        "unknown directive `#{}`",
                        String::from_utf8_lossy(directive)
                    ),
                ));
            }
        }
        Ok(())
    }
}

fn active(branches: &[Branch]) -> bool {
    branches.last().is_none_or(|branch| branch.active)
}

fn split_word(bytes: &[u8]) -> (&[u8], &[u8]) {
    let bytes = bytes.trim_ascii();
    let split = bytes
        .iter()
        .position(u8::is_ascii_whitespace)
        .unwrap_or(bytes.len());
    (&bytes[..split], bytes[split..].trim_ascii())
}

fn no_arguments(args: &[u8], at: &Span) -> Result<(), Diagnostic> {
    if args.is_empty() {
        Ok(())
    } else {
        Err(Diagnostic::new(
            at.clone(),
            "unexpected directive arguments",
        ))
    }
}

fn is_name_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_name_continue(byte: u8) -> bool {
    is_name_start(byte) || byte.is_ascii_digit()
}

fn macro_name<'a>(bytes: &'a [u8], at: &Span) -> Result<&'a str, Diagnostic> {
    if let [first, rest @ ..] = bytes
        && is_name_start(*first)
        && rest.iter().copied().all(is_name_continue)
        && let Ok(name) = std::str::from_utf8(bytes)
    {
        return Ok(name);
    }
    Err(Diagnostic::new(at.clone(), "expected an object macro name"))
}

fn strip_line_comment(line: &[u8]) -> &[u8] {
    let mut quote = None;
    let mut escaped = false;
    let include = line.trim_ascii_start().starts_with(b"include");
    for (offset, &byte) in line.iter().enumerate() {
        if escaped {
            escaped = false;
        } else if let Some(delimiter) = quote {
            if byte == delimiter {
                quote = None;
            } else if byte == b'\\' && !include {
                escaped = true;
            }
        } else if byte == b'/' && line.get(offset + 1) == Some(&b'/') {
            return &line[..offset];
        } else if byte == b'\'' || byte == b'"' {
            quote = Some(byte);
        } else if include && byte == b'<' {
            quote = Some(b'>');
        }
    }
    line
}

fn resolve_include(name: &str, root: &Path, at: &Span) -> Result<PathBuf, Diagnostic> {
    let invalid = || {
        Diagnostic::new(
            at.clone(),
            format!("invalid or unconfined include path `{name}`"),
        )
    };
    if name.is_empty()
        || name.len() > 1024
        || name.starts_with(['/', '\\'])
        || name.contains([':', '\0', '"', '<', '>'])
    {
        return Err(invalid());
    }
    let base = at.path.parent().unwrap_or(root);
    if let Some(path) = confined_path(base, name, root, at)? {
        return Ok(path);
    }
    if base != root
        && !name.split(['/', '\\']).any(|part| part == "..")
        && let Some(path) = confined_path(root, name, root, at)?
    {
        return Ok(path);
    }
    Err(Diagnostic::new(
        at.clone(),
        format!("include `{name}` not found in the system tree"),
    ))
}

fn confined_path(
    base: &Path,
    name: &str,
    root: &Path,
    at: &Span,
) -> Result<Option<PathBuf>, Diagnostic> {
    let outside = || {
        Diagnostic::new(
            at.clone(),
            format!("include `{name}` escapes the system root"),
        )
    };
    let mut parts = base
        .strip_prefix(root)
        .map_err(|_| outside())?
        .iter()
        .map(std::ffi::OsStr::to_owned)
        .collect::<Vec<_>>();
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop().ok_or_else(outside)?;
            }
            part => parts.push(part.into()),
        }
    }
    let mut path = root.to_owned();
    for part in parts {
        let candidate = path.join(&part);
        path = match candidate.canonicalize() {
            Ok(path) => path,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let mut matched = None;
                for (offset, entry) in fs::read_dir(&path)
                    .map_err(|error| io_error(at, &path, &error))?
                    .enumerate()
                {
                    if offset == DIRECTORY_LIMIT {
                        return Err(Diagnostic::new(
                            at.clone(),
                            "include directory scan limit exceeded",
                        ));
                    }
                    let entry = entry.map_err(|error| io_error(at, &path, &error))?;
                    if entry
                        .file_name()
                        .as_encoded_bytes()
                        .eq_ignore_ascii_case(part.as_encoded_bytes())
                    {
                        if matched.is_some() {
                            return Err(Diagnostic::new(
                                at.clone(),
                                format!("ambiguous include path `{name}`"),
                            ));
                        }
                        matched = Some(entry.path());
                    }
                }
                let Some(candidate) = matched else {
                    return Ok(None);
                };
                candidate
                    .canonicalize()
                    .map_err(|error| io_error(at, &candidate, &error))?
            }
            Err(error) => return Err(io_error(at, &candidate, &error)),
        };
        if !path.starts_with(root) {
            return Err(outside());
        }
    }
    Ok(Some(path))
}

struct Cursor<'a> {
    remaining: &'a [u8],
    span: Span,
}

impl<'a> Cursor<'a> {
    fn new(remaining: &'a [u8], span: Span) -> Self {
        Self { remaining, span }
    }

    fn advance(&mut self, length: usize) -> &'a [u8] {
        let (used, rest) = self.remaining.split_at(length);
        self.remaining = rest;
        for &byte in used {
            if byte == b'\n' {
                self.span.line += 1;
                self.span.column = 1;
            } else {
                self.span.column += 1;
            }
        }
        used
    }

    fn take(&mut self) -> Option<u8> {
        let byte = *self.remaining.first()?;
        self.advance(1);
        Some(byte)
    }

    fn line(&mut self) -> &'a [u8] {
        let end = self
            .remaining
            .iter()
            .position(|&byte| byte == b'\n')
            .unwrap_or(self.remaining.len());
        self.advance(end)
    }

    fn next_significant(&mut self) -> Option<u8> {
        loop {
            let byte = *self.remaining.first()?;
            if byte.is_ascii_whitespace() {
                self.advance(1);
            } else if self.remaining.starts_with(b"//") {
                self.line();
            } else {
                return Some(byte);
            }
        }
    }

    fn token(&mut self) -> Result<Token, Diagnostic> {
        let span = self.span.clone();
        let kind = match self.remaining.first().copied() {
            Some(byte) if is_name_start(byte) => {
                let len = self
                    .remaining
                    .iter()
                    .copied()
                    .take_while(|&byte| is_name_continue(byte))
                    .count();
                let bytes = self.advance(len);
                let word = std::str::from_utf8(bytes)
                    .map_err(|_| Diagnostic::new(span.clone(), "invalid identifier"))?;
                S::keyword(word).map_or_else(|| Kind::Name(word.to_owned()), Kind::Symbol)
            }
            Some(b'0'..=b'9') => self.number(&span)?,
            Some(quote @ (b'\'' | b'"')) => self.quoted(quote, &span)?,
            Some(byte) => {
                let (symbol, len) = S::punctuation(self.remaining).ok_or_else(|| {
                    Diagnostic::new(span.clone(), format!("invalid source byte 0x{byte:02x}"))
                })?;
                self.advance(len);
                Kind::Symbol(symbol)
            }
            None => return Err(Diagnostic::new(span, "expected a token")),
        };
        Ok(Token { kind, span })
    }

    fn number(&mut self, span: &Span) -> Result<Kind, Diagnostic> {
        let radix = if self.remaining.starts_with(b"0x") || self.remaining.starts_with(b"0X") {
            self.advance(2);
            16
        } else {
            10
        };
        let len = self
            .remaining
            .iter()
            .take_while(|byte| byte.is_ascii_digit() || (radix == 16 && byte.is_ascii_hexdigit()))
            .count();
        let value = std::str::from_utf8(self.advance(len))
            .ok()
            .and_then(|digits| u32::from_str_radix(digits, radix).ok())
            .ok_or_else(|| {
                Diagnostic::new(span.clone(), "invalid or overflowing integer literal")
            })?;
        let mut long = false;
        while let Some(b'l' | b'L' | b'u' | b'U') = self.remaining.first() {
            long |= matches!(self.take(), Some(b'l' | b'L'));
        }
        let width = if long || u16::try_from(value).is_err() {
            Width::Long
        } else {
            Width::Int
        };
        Ok(Kind::Integer(value, width))
    }

    fn quoted(&mut self, quote: u8, span: &Span) -> Result<Kind, Diagnostic> {
        self.advance(1);
        if quote == b'\'' {
            let byte = match self.take() {
                Some(b'\\') => self.escape(quote, span)?,
                Some(byte) if !matches!(byte, b'\n' | b'\r') => byte,
                _ => {
                    return Err(Diagnostic::new(
                        span.clone(),
                        "unterminated character literal",
                    ));
                }
            };
            if self.take() != Some(quote) {
                return Err(Diagnostic::new(
                    span.clone(),
                    "character literal must contain one byte",
                ));
            }
            return Ok(Kind::Integer(u32::from(byte), Width::Char));
        }
        let mut value = Vec::new();
        loop {
            let byte = self
                .take()
                .ok_or_else(|| Diagnostic::new(span.clone(), "unterminated quoted literal"))?;
            if byte == quote {
                break;
            }
            value.push(if byte == b'\\' {
                self.escape(quote, span)?
            } else {
                byte
            });
        }
        Ok(Kind::String(value))
    }

    fn escape(&mut self, quote: u8, span: &Span) -> Result<u8, Diagnostic> {
        let error = |message| Diagnostic::new(span.clone(), message);
        Ok(
            match self.take().ok_or_else(|| error("unterminated escape"))? {
                b'n' => b'\n',
                b'r' => b'\r',
                b't' => b'\t',
                b'a' => 7,
                b'b' => 8,
                b'v' => 11,
                b'f' => 12,
                b'x' if quote == b'"' => {
                    let [hi, lo, ..] = self.remaining else {
                        return Err(error("expected two hexadecimal escape digits"));
                    };
                    let high = char::from(*hi).to_digit(16);
                    let low = char::from(*lo).to_digit(16);
                    let byte = high
                        .zip(low)
                        .and_then(|(high, low)| u8::try_from(high * 16 + low).ok())
                        .ok_or_else(|| error("expected two hexadecimal escape digits"))?;
                    self.advance(2);
                    byte
                }
                b'\n' | b'\r' if quote == b'\'' => {
                    return Err(error("unterminated character literal"));
                }
                byte => byte,
            },
        )
    }
}
