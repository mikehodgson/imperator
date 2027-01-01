//! `language.ctl` and MAID language-source (`.mad`) support.
//!
//! The MAD compiler reproduces the string numbering and heap bytes that Maximus MAID writes, so a
//! table built from source can be compared directly with a compiled `.ltf` file.

use std::path::PathBuf;

use imp_core::charset::{Charset, ControlMode};
use imp_paths::SysPath;

use crate::{ConfigItem, Diagnostic, SectionKind, Severity, SourceLocation, SystemConfig};

/// Maximum number of languages Maximus offers on the language menu.
pub const MAX_LANGUAGES: usize = 8;
/// Maximum number of heaps in one language file.
pub const MAX_HEAPS: usize = 32;
/// Maximum number of primary (and alternate) strings in one heap.
pub const MAX_HEAP_STRINGS: usize = 256;
/// Maximum combined size of all heap strings, including terminators.
pub const MAX_HEAP_BYTES: usize = 64_000;
/// Maximum combined size of the heap-name table.
pub const MAX_HEAP_NAME_BYTES: usize = 256;
const MAX_INCLUDE_DEPTH: usize = 8;
const RLE_ESCAPE: u8 = 0x19;

/// A language listed in `language.ctl`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageEntry {
    /// Language file name without extension, as written.
    pub name: String,
    /// Source location of the `Language` line.
    pub location: SourceLocation,
}

/// Languages parsed from the `Language` section.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LanguageDefinitions {
    /// Languages in order; the first one is the system default.
    pub languages: Vec<LanguageEntry>,
    /// Warnings, such as more than eight languages.
    pub diagnostics: Vec<Diagnostic>,
}

impl LanguageDefinitions {
    /// Parses every `Language` section in a loaded control file.
    ///
    /// # Errors
    ///
    /// Returns a located error for a `Language` line without exactly one name.
    pub fn parse(config: &SystemConfig) -> Result<Self, Diagnostic> {
        let mut definitions = Self::default();
        for item in &config.items {
            let ConfigItem::Section(section) = item else {
                continue;
            };
            if section.kind != SectionKind::Language {
                continue;
            }
            for directive in &section.directives {
                if !directive.keyword.is_keyword("language") {
                    continue;
                }
                let [name] = directive.arguments.as_slice() else {
                    return Err(Diagnostic::error(
                        directive.keyword.location.clone(),
                        "Language requires exactly one language file name",
                    ));
                };
                if definitions.languages.len() == MAX_LANGUAGES {
                    definitions.diagnostics.push(Diagnostic {
                        location: name.location.clone(),
                        severity: Severity::Warning,
                        message: format!(
                            "more than {MAX_LANGUAGES} languages; Maximus ignores `{}`",
                            name.text
                        ),
                    });
                }
                definitions.languages.push(LanguageEntry {
                    name: name.text.clone(),
                    location: directive.keyword.location.clone(),
                });
            }
        }
        Ok(definitions)
    }

    /// Returns the default (first) language.
    pub fn default_language(&self) -> Option<&LanguageEntry> {
        self.languages.first()
    }
}

/// One heap of a language string table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StringHeap {
    /// Heap name, such as `global` or `max_main`.
    pub name: String,
    /// String number of the first primary string (heap index × 256).
    pub first_number: u16,
    /// Primary strings as stored in the heap: CP437 bytes with MAID run-length encoding.
    pub strings: Vec<Vec<u8>>,
    /// Alternate (RIP) strings. Index `i` is the alternate for primary `i`; slots without a
    /// RIP form repeat the primary string, as Maximus MAID backfills them.
    pub alternates: Vec<Vec<u8>>,
}

/// A complete language string table, as stored in a compiled `.ltf` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StringTable {
    /// Language name recorded in the file.
    pub language: String,
    /// Heaps in file order.
    pub heaps: Vec<StringHeap>,
}

impl StringTable {
    /// Returns the heap containing a string number.
    pub fn heap_for(&self, number: u16) -> Option<(&StringHeap, usize)> {
        self.heaps.iter().find_map(|heap| {
            let index = usize::from(number.checked_sub(heap.first_number)?);
            (index < heap.strings.len()).then_some((heap, index))
        })
    }

    /// Returns the stored bytes of a primary string.
    pub fn string(&self, number: u16) -> Option<&[u8]> {
        self.heap_for(number)
            .map(|(heap, index)| heap.strings[index].as_slice())
    }

    /// Returns the stored bytes of a string's RIP alternate, if one is defined.
    pub fn alternate(&self, number: u16) -> Option<&[u8]> {
        self.heap_for(number)
            .and_then(|(heap, index)| heap.alternates.get(index))
            .map(Vec::as_slice)
    }

    /// Finds a heap by name, ignoring ASCII case.
    pub fn heap(&self, name: &str) -> Option<&StringHeap> {
        self.heaps
            .iter()
            .find(|heap| heap.name.eq_ignore_ascii_case(name))
    }
}

/// Expands MAID run-length encoding (`0x19`, character, count) into plain CP437 bytes.
pub fn expand_rle(bytes: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == RLE_ESCAPE && index + 2 < bytes.len() {
            let repeated = bytes[index + 1];
            output.extend(std::iter::repeat_n(repeated, usize::from(bytes[index + 2])));
            index += 3;
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    output
}

/// A named string defined in a `.mad` source.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each flag mirrors an independent MAID symbol attribute"
)]
pub struct LanguageSymbol {
    /// Symbol name, without `$` or `#` suffixes.
    pub name: String,
    /// String number used by Maximus (`s_ret` value).
    pub number: u16,
    /// Index of the heap that holds the string.
    pub heap: usize,
    /// Whether the name ended in `$` (MAID also emits an `n_` number constant).
    pub numeric: bool,
    /// Whether the name ended in `#` (run-length encoding disabled).
    pub no_rle: bool,
    /// Whether the string is exported to MEX (`@MEX` prefix or a user heap).
    pub mex: bool,
    /// Whether the string is in a user (`=`) heap.
    pub user_heap: bool,
    /// Source location of the definition.
    pub location: SourceLocation,
}

/// The Maximus build whose platform-specific lines apply: `@DOS`/`@OS2`/`@NT` in MAID sources and
/// `DOS`/`OS2`/`NT` prefixes in `compress.cfg`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum V3Platform {
    /// Keep `@DOS` lines.
    Dos,
    /// Keep `@OS2` lines.
    Os2,
    /// Keep `@NT` lines (the Win32 build; the default for Imperator).
    #[default]
    Nt,
}

/// A compiled MAID language source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MadFile {
    /// The string table MAID would write to the `.ltf` file.
    pub table: StringTable,
    /// Named primary strings in definition order.
    pub symbols: Vec<LanguageSymbol>,
    /// Whether each heap is a user (`=`) heap, by heap index.
    pub user_heaps: Vec<bool>,
    /// Number of primary strings in non-user heaps.
    pub file_pointers: u16,
    /// Number of primary strings in user heaps.
    pub user_pointers: u16,
    /// Files read, in visit order.
    pub files: Vec<PathBuf>,
}

impl MadFile {
    /// Compiles a `.mad` file named by a Maximus path through `resolver`.
    ///
    /// The language name is the file name before its first `.`, as MAID records it.
    ///
    /// # Errors
    ///
    /// Returns a located error for unreadable files, syntax errors, undefined `#define` names,
    /// or Maximus MAID limits (heaps, strings per heap, total heap bytes).
    pub fn load(path: &str, resolver: &SysPath, platform: V3Platform) -> Result<Self, Diagnostic> {
        let normalized = path.replace('\\', "/");
        let file_name = normalized.rsplit(['/', ':']).next().unwrap_or(&normalized);
        let language = file_name.split('.').next().unwrap_or(file_name).to_owned();
        let mut compiler = Compiler::new(resolver, platform, language);
        compiler.open(&normalized, None)?;
        compiler.run()?;
        Ok(compiler.finish())
    }

    /// Returns the symbol with a given name, ignoring ASCII case.
    pub fn symbol(&self, name: &str) -> Option<&LanguageSymbol> {
        self.symbols
            .iter()
            .find(|symbol| symbol.name.eq_ignore_ascii_case(name))
    }
}

struct Source {
    v3_path: String,
    native: PathBuf,
    lines: Vec<Vec<u8>>,
    next: usize,
}

struct HeapBuild {
    heap: StringHeap,
    user: bool,
}

struct Compiler<'a> {
    resolver: &'a SysPath,
    platform: V3Platform,
    language: String,
    stack: Vec<Source>,
    files: Vec<PathBuf>,
    defines: Vec<(String, Vec<u8>)>,
    heaps: Vec<HeapBuild>,
    symbols: Vec<LanguageSymbol>,
    next_number: usize,
    heap_bytes: usize,
    file_pointers: u16,
    user_pointers: u16,
}

impl<'a> Compiler<'a> {
    fn new(resolver: &'a SysPath, platform: V3Platform, language: String) -> Self {
        Self {
            resolver,
            platform,
            language,
            stack: Vec::new(),
            files: Vec::new(),
            defines: Vec::new(),
            heaps: Vec::new(),
            symbols: Vec::new(),
            next_number: 0,
            heap_bytes: 0,
            file_pointers: 0,
            user_pointers: 0,
        }
    }

    fn location(&self) -> SourceLocation {
        self.stack.last().map_or_else(
            || SourceLocation {
                file: PathBuf::new(),
                line: 0,
                column: 1,
            },
            |source| SourceLocation {
                file: source.native.clone(),
                line: source.next,
                column: 1,
            },
        )
    }

    fn error(&self, message: impl Into<String>) -> Diagnostic {
        Diagnostic::error(self.location(), message)
    }

    fn open(&mut self, v3_path: &str, parent: Option<&str>) -> Result<(), Diagnostic> {
        if self.stack.len() == MAX_INCLUDE_DEPTH {
            return Err(self.error("too many nested include files"));
        }
        let target = match parent {
            Some(parent) => include_path(parent, v3_path)
                .ok_or_else(|| self.error(format!("include `{v3_path}` leaves the system tree")))?,
            None => v3_path.to_owned(),
        };
        let native = self
            .resolver
            .resolve_existing(&target)
            .map_err(|error| self.error(format!("cannot open `{target}`: {error}")))?;
        let bytes = std::fs::read(&native)
            .map_err(|error| self.error(format!("cannot read `{}`: {error}", native.display())))?;
        let text = bytes
            .iter()
            .position(|&byte| byte == 0x1a)
            .map_or(bytes.as_slice(), |end| &bytes[..end]);
        let lines = text
            .split(|&byte| byte == b'\n')
            .map(|line| line.strip_suffix(b"\r").unwrap_or(line).to_vec())
            .collect();
        self.files.push(native.clone());
        self.stack.push(Source {
            v3_path: target,
            native,
            lines,
            next: 0,
        });
        Ok(())
    }

    fn physical_line(&mut self) -> Option<Vec<u8>> {
        let source = self.stack.last_mut()?;
        let line = source.lines.get(source.next)?.clone();
        source.next += 1;
        Some(line)
    }

    fn run(&mut self) -> Result<(), Diagnostic> {
        while !self.stack.is_empty() {
            let Some(line) = self.physical_line() else {
                self.stack.pop();
                continue;
            };
            self.process_line(&line)?;
        }
        Ok(())
    }

    fn process_line(&mut self, line: &[u8]) -> Result<(), Diagnostic> {
        let mut line = trim_leading(line).to_vec();
        if line.is_empty() || line[0] == b';' {
            return Ok(());
        }
        let mut alternate = false;
        let mut mex = self.heaps.last().is_some_and(|heap| heap.user);
        while line.first() == Some(&b'@') {
            let tag = &line[1..];
            let skipped = match self.platform {
                V3Platform::Dos => starts_ci(tag, b"OS2") || starts_ci(tag, b"NT"),
                V3Platform::Os2 => starts_ci(tag, b"DOS") || starts_ci(tag, b"NT"),
                V3Platform::Nt => starts_ci(tag, b"DOS") || starts_ci(tag, b"OS2"),
            };
            if skipped {
                return Ok(());
            }
            alternate |= starts_ci(tag, b"RIP") || starts_ci(tag, b"ALT");
            mex |= starts_ci(tag, b"MEX");
            let strip = if starts_ci(tag, b"NT") { 4 } else { 5 };
            line.drain(..strip.min(line.len()));
        }
        while line.last() != Some(&b';') && !matches!(line.first(), Some(b'#' | b':' | b'=')) {
            line.push(b' ');
            let next = self
                .physical_line()
                .ok_or_else(|| self.error("premature end of file"))?;
            line.extend_from_slice(&next);
        }
        let line = trim_leading(&line).to_vec();
        match line.first() {
            Some(b':' | b'=') => self.start_heap(&line),
            Some(b'#') => self.directive(&line),
            Some(first) if first.is_ascii_alphabetic() => self.string(&line, alternate, mex),
            _ => Ok(()),
        }
    }

    fn start_heap(&mut self, line: &[u8]) -> Result<(), Diagnostic> {
        let name = cp437(&line[1..]);
        if name.is_empty() {
            return Err(self.error("heap name must not be empty"));
        }
        let index = self.heaps.len();
        if index == MAX_HEAPS {
            return Err(self.error("too many string heaps defined"));
        }
        let names: usize = self.heaps.iter().map(|heap| heap.heap.name.len() + 1).sum();
        if names + name.len() + 1 > MAX_HEAP_NAME_BYTES {
            return Err(self.error("heap names exceed the Maximus limit of 256 bytes"));
        }
        self.next_number = index * MAX_HEAP_STRINGS;
        let first_number = u16::try_from(self.next_number)
            .map_err(|_| self.error("string number exceeds 16 bits"))?;
        self.heaps.push(HeapBuild {
            heap: StringHeap {
                name,
                first_number,
                strings: Vec::new(),
                alternates: Vec::new(),
            },
            user: line[0] == b'=',
        });
        Ok(())
    }

    fn directive(&mut self, line: &[u8]) -> Result<(), Diagnostic> {
        let delimiters = b" \t#";
        let directive = word(line, delimiters, 1).unwrap_or_default();
        if directive.eq_ignore_ascii_case(b"define") {
            let name = cp437(word(line, delimiters, 2).unwrap_or_default());
            let value = word_start(line, delimiters, 3).map_or_else(Vec::new, <[u8]>::to_vec);
            self.defines.push((name, value));
            Ok(())
        } else if directive.eq_ignore_ascii_case(b"include") {
            let spec = word(line, delimiters, 2).unwrap_or_default();
            let close = match spec.first() {
                Some(b'"') => b'"',
                Some(b'<') => b'>',
                _ => return Err(self.error(format!("invalid #include filename `{}`", cp437(spec)))),
            };
            let inner = &spec[1..];
            let end = inner
                .iter()
                .position(|&byte| byte == close)
                .ok_or_else(|| {
                    self.error(format!("invalid #include filename `{}`", cp437(spec)))
                })?;
            let mut name = cp437(&inner[..end]);
            if !name.contains('.') {
                name.push_str(".mi");
            }
            let parent = self
                .stack
                .last()
                .map_or_else(String::new, |source| source.v3_path.clone());
            self.open(&name, Some(&parent))
        } else {
            Err(self.error(format!("unknown directive `{}`", cp437(directive))))
        }
    }

    fn string(&mut self, line: &[u8], alternate: bool, mex: bool) -> Result<(), Diagnostic> {
        let name_end = line
            .iter()
            .position(|&byte| !(is_id_byte(byte) || byte == b'$' || byte == b'#'))
            .unwrap_or(line.len());
        let mut name = &line[..name_end];
        let numeric = name.last() == Some(&b'$');
        if numeric {
            name = &name[..name.len() - 1];
        }
        let no_rle = name.last() == Some(&b'#');
        if no_rle {
            name = &name[..name.len() - 1];
        }
        let name = cp437(name);
        let mut index = name_end;
        while line.get(index).is_some_and(u8::is_ascii_whitespace) {
            index += 1;
        }
        if line.get(index) != Some(&b'=') {
            return Err(self.error(format!("invalid definition of symbol `{name}`")));
        }
        index += 1;
        while line
            .get(index)
            .is_some_and(|&byte| byte.is_ascii_whitespace() || byte == b'=')
        {
            index += 1;
        }
        let raw = self.contents(&line[index..])?;
        if self.heaps.is_empty() {
            return Ok(());
        }
        let mut text = process_backslashes(&raw);
        // Heap entries are C strings, so an embedded `\x00` ends the stored text.
        if let Some(end) = text.iter().position(|&byte| byte == 0) {
            text.truncate(end);
        }
        if !alternate {
            if !no_rle
                && !text
                    .windows(2)
                    .any(|bytes| bytes == [0x16, imp_term::colour::STYLE_SELECTOR])
            {
                text = run_length_encode(&text);
            }
            self.add_primary(name, numeric, no_rle, mex)?;
        }
        self.heap_bytes += text.len() + 1;
        if self.heap_bytes > MAX_HEAP_BYTES {
            return Err(self.error("strings exceed maximum heap size"));
        }
        let location = self.location();
        let heap = self
            .heaps
            .last_mut()
            .map(|build| &mut build.heap)
            .ok_or_else(|| Diagnostic::error(location.clone(), "no heap"))?;
        if alternate {
            let target = heap.strings.len().saturating_sub(1);
            while heap.alternates.len() < target {
                heap.alternates
                    .push(heap.strings[heap.alternates.len()].clone());
            }
            if heap.alternates.len() == MAX_HEAP_STRINGS {
                return Err(Diagnostic::error(
                    location,
                    "too many alternate strings in heap",
                ));
            }
            heap.alternates.push(text);
        } else {
            heap.strings.push(text);
        }
        Ok(())
    }

    fn add_primary(
        &mut self,
        name: String,
        numeric: bool,
        no_rle: bool,
        mex: bool,
    ) -> Result<(), Diagnostic> {
        let heap = self.heaps.len() - 1;
        let user_heap = self.heaps[heap].user;
        if self.heaps[heap].heap.strings.len() == MAX_HEAP_STRINGS {
            return Err(self.error("too many symbols in heap"));
        }
        let number =
            u16::try_from(self.next_number).map_err(|_| self.error("string number overflow"))?;
        self.symbols.push(LanguageSymbol {
            name,
            number,
            heap,
            numeric,
            no_rle,
            mex: mex || user_heap,
            user_heap,
            location: self.location(),
        });
        self.next_number += 1;
        let counter = if user_heap {
            &mut self.user_pointers
        } else {
            &mut self.file_pointers
        };
        *counter = counter.saturating_add(1);
        Ok(())
    }

    /// Concatenates quoted text and `#define` names up to the terminating `;`.
    fn contents(&self, text: &[u8]) -> Result<Vec<u8>, Diagnostic> {
        let mut output = Vec::new();
        let mut index = 0;
        let mut quoted = text.first() == Some(&b'"');
        if quoted {
            index = 1;
        }
        loop {
            if quoted {
                match text.get(index) {
                    None => return Ok(output),
                    Some(b'\\') => {
                        output.push(b'\\');
                        if let Some(&next) = text.get(index + 1) {
                            output.push(next);
                        }
                        index += 2;
                    }
                    Some(b'"') => {
                        quoted = false;
                        index += 1;
                    }
                    Some(&byte) => {
                        output.push(byte);
                        index += 1;
                    }
                }
                continue;
            }
            index = skip_blanks(text, index);
            match text.get(index) {
                None | Some(b';') => return Ok(output),
                Some(byte) if !byte.is_ascii() => return Ok(output),
                Some(_) => {}
            }
            let start = index;
            while text.get(index).copied().is_some_and(is_id_byte) {
                index += 1;
            }
            if text[start..index].eq_ignore_ascii_case(b"V4COLOR") && text.get(index) == Some(&b'(')
            {
                let rest = &text[index + 1..];
                let end = rest
                    .iter()
                    .position(|&byte| byte == b')')
                    .ok_or_else(|| self.error("unclosed V4COLOR expression"))?;
                let (foreground, background) = std::str::from_utf8(&rest[..end])
                    .ok()
                    .and_then(|value| value.split_once(','))
                    .ok_or_else(|| self.error("V4COLOR expects two comma-separated colours"))?;
                let style = imp_term::Style::parse_extended(foreground.trim(), background.trim())
                    .ok_or_else(|| {
                    self.error("V4COLOR expects idx:NN or rgb:RRGGBB colours")
                })?;
                output.extend(style.extension_bytes());
                index += end + 2;
                continue;
            }
            self.expand_define(&text[start..index], &mut output)?;
            match text.get(index) {
                Some(b' ' | b'\t') => index = skip_blanks(text, index),
                Some(b'"' | b';') | None => {}
                Some(_) => index += 1,
            }
            if matches!(text.get(index), Some(b'"' | b';') | None) {
                quoted = true;
                index += 1;
            }
        }
    }

    fn expand_define(&self, name: &[u8], output: &mut Vec<u8>) -> Result<(), Diagnostic> {
        if name.is_empty() {
            return Ok(());
        }
        let name = cp437(name);
        let value = self
            .defines
            .iter()
            .find(|(defined, _)| defined.eq_ignore_ascii_case(&name))
            .map(|(_, value)| value)
            .ok_or_else(|| self.error(format!("undefined variable `{name}`")))?;
        output.extend_from_slice(value);
        Ok(())
    }

    fn finish(self) -> MadFile {
        let user_heaps = self.heaps.iter().map(|build| build.user).collect();
        MadFile {
            table: StringTable {
                language: self.language,
                heaps: self.heaps.into_iter().map(|build| build.heap).collect(),
            },
            symbols: self.symbols,
            user_heaps,
            file_pointers: self.file_pointers,
            user_pointers: self.user_pointers,
            files: self.files,
        }
    }
}

/// Joins an include name to the directory of the including Maximus path, folding `.` and `..`.
fn include_path(parent: &str, include: &str) -> Option<String> {
    let include = include.replace('\\', "/");
    if include.starts_with('/') || include.as_bytes().get(1) == Some(&b':') {
        return Some(include);
    }
    let mut parts: Vec<&str> = parent.split('/').collect();
    parts.pop();
    for part in include.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                let last = parts.pop()?;
                if last.is_empty() || last.ends_with(':') {
                    return None;
                }
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

fn trim_leading(line: &[u8]) -> &[u8] {
    let start = line
        .iter()
        .position(|&byte| byte != b' ' && byte != b'\t')
        .unwrap_or(line.len());
    &line[start..]
}

fn skip_blanks(text: &[u8], mut index: usize) -> usize {
    while matches!(text.get(index), Some(b' ' | b'\t')) {
        index += 1;
    }
    index
}

fn starts_ci(text: &[u8], prefix: &[u8]) -> bool {
    text.len() >= prefix.len() && text[..prefix.len()].eq_ignore_ascii_case(prefix)
}

const fn is_id_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'\'')
}

/// Returns the `n`th (one-based) word separated by any run of `delimiters`.
fn word<'t>(text: &'t [u8], delimiters: &[u8], n: usize) -> Option<&'t [u8]> {
    let start = word_start(text, delimiters, n)?;
    let end = start
        .iter()
        .position(|byte| delimiters.contains(byte))
        .unwrap_or(start.len());
    Some(&start[..end])
}

/// Returns the text from the start of the `n`th word to the end of the line.
fn word_start<'t>(text: &'t [u8], delimiters: &[u8], n: usize) -> Option<&'t [u8]> {
    let mut rest = text;
    for current in 1..=n {
        let start = rest.iter().position(|byte| !delimiters.contains(byte))?;
        rest = &rest[start..];
        if current == n {
            return Some(rest);
        }
        let end = rest
            .iter()
            .position(|byte| delimiters.contains(byte))
            .unwrap_or(rest.len());
        rest = &rest[end..];
    }
    None
}

fn process_backslashes(text: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let byte = text[index];
        index += 1;
        if byte != b'\\' {
            output.push(byte);
            continue;
        }
        let Some(&escape) = text.get(index) else {
            break;
        };
        index += 1;
        match escape {
            b'x' | b'X' => {
                let digits: Vec<u8> = text[index..]
                    .iter()
                    .take(2)
                    .take_while(|byte| byte.is_ascii_hexdigit())
                    .copied()
                    .collect();
                if let Ok(value) = u8::from_str_radix(&String::from_utf8_lossy(&digits), 16) {
                    output.push(value);
                }
                index = (index + 2).min(text.len());
            }
            b'r' => output.push(b'\r'),
            b'n' => output.push(b'\n'),
            b'a' => output.push(0x07),
            other => output.push(other),
        }
    }
    output
}

/// Applies MAID run-length encoding to runs of four or more identical printable bytes.
fn run_length_encode(text: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let byte = text[index];
        let run = text[index..]
            .iter()
            .take(usize::from(u8::MAX))
            .take_while(|&&next| next == byte)
            .count();
        if byte >= b' ' && run >= 4 {
            output.extend_from_slice(&[RLE_ESCAPE, byte, u8::try_from(run).unwrap_or(u8::MAX)]);
            index += run;
        } else {
            output.push(byte);
            index += 1;
        }
    }
    output
}

fn cp437(bytes: &[u8]) -> String {
    Charset::Cp437
        .decode(bytes, ControlMode::Text)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{expand_rle, include_path, process_backslashes, run_length_encode};

    #[test]
    fn encodes_and_expands_runs_like_maid() {
        let encoded = run_length_encode(b"ab.....c\x01\x01\x01\x01");
        assert_eq!(encoded, b"ab\x19.\x05c\x01\x01\x01\x01");
        assert_eq!(expand_rle(&encoded), b"ab.....c\x01\x01\x01\x01");
    }

    #[test]
    fn decodes_maid_escapes() {
        assert_eq!(
            process_backslashes(br#"\x16\x01\x0fA\r\n\a\\\"\q"#),
            b"\x16\x01\x0fA\r\n\x07\\\"q"
        );
    }

    #[test]
    fn resolves_includes_relative_to_the_parent_directory() {
        assert_eq!(
            include_path("Lang/user.lh", "../m/mexbank.lh").as_deref(),
            Some("m/mexbank.lh")
        );
        assert_eq!(include_path("english.mad", "../x.lh"), None);
        assert_eq!(
            include_path("Lang/english.mad", "colors.lh").as_deref(),
            Some("Lang/colors.lh")
        );
    }
}
