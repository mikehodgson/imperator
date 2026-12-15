//! Confined, per-invocation MEX file and directory-search intrinsics.

use std::{
    collections::BTreeMap,
    fs::{self, File, Metadata, OpenOptions, ReadDir},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
};

use max_core::charset::{Charset, ControlMode};
use max_mex::{HostCall, Intrinsics, Reference, VmError};
use max_paths::{PathError, SysPath};

use super::arguments::Arguments;

const LIMIT: usize = 16;
const FIND_SIZE: usize = 22;

/// File resources owned by one MEX invocation.
///
/// Run this synchronous host on the VM's blocking worker, not an async reactor.
pub struct FileIntrinsics {
    paths: SysPath,
    root: PathBuf,
    files: BTreeMap<u16, File>,
    searches: BTreeMap<u32, Search>,
    next_file: u16,
    next_search: u32,
}

struct Search {
    entries: ReadDir,
    pattern: String,
    attributes: u16,
}

enum Failure {
    Vm(VmError),
    Io(io::Error),
}

type FileResult<T> = Result<T, Failure>;

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<VmError> for Failure {
    fn from(error: VmError) -> Self {
        Self::Vm(error)
    }
}

impl FileIntrinsics {
    /// Creates an empty resource table confined to the actual system root.
    pub fn new(paths: SysPath) -> Self {
        Self {
            root: paths.system_root().to_owned(),
            paths,
            files: BTreeMap::new(),
            searches: BTreeMap::new(),
            next_file: 1,
            next_search: 1,
        }
    }

    /// Handles file-group imports, returning false without consuming unrelated calls.
    ///
    /// # Errors
    ///
    /// Returns checked VM errors for malformed arguments, unknown handles, or
    /// sandbox violations. Ordinary OS failures use legacy return values.
    #[expect(clippy::too_many_lines, reason = "one dispatch table for the file ABI")]
    pub fn dispatch(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<bool, VmError> {
        match name {
            "open" => {
                let path = path_argument(call)?;
                let mode = call.word()?;
                if mode & !0x8f != 0 {
                    return Err(VmError::Arguments);
                }
                let result = report(name, self.open(&path, mode))?;
                call.return_word(result.unwrap_or(u16::MAX));
            }
            "read" | "readln" => {
                let handle = call.word()?;
                let target = call.reference()?;
                call.read_string(target, 0)?;
                let length = if name == "read" {
                    usize::from(call.word()?)
                } else {
                    512
                };
                let file = self.file(handle)?;
                let result = if name == "readln" {
                    read_line(file)
                } else {
                    let mut data = vec![0; length];
                    file.read(&mut data).map(|size| {
                        data.truncate(size);
                        data
                    })
                };
                let data = report(name, result.map_err(Failure::Io))?;
                let count = data.as_ref().map_or(u16::MAX, |data| {
                    u16::try_from(data.len()).unwrap_or(u16::MAX)
                });
                call.write_string(target, 0, data.as_deref().unwrap_or_default())?;
                call.return_word(count);
            }
            "write" | "writeln" => {
                let handle = call.word()?;
                let mut data = if name == "write" {
                    let target = call.reference()?;
                    call.read_string(target, 0)?.to_vec()
                } else {
                    call.bytes()?
                };
                if name == "write" {
                    let length = usize::from(call.word()?);
                    data.truncate(length);
                }
                let file = self.file(handle)?;
                let result = file.write(&data).and_then(|size| {
                    if name == "writeln" {
                        file.write_all(b"\r\n")?;
                    }
                    Ok(size)
                });
                call.return_word(
                    report(name, result.map_err(Failure::Io))?
                        .and_then(|size| u16::try_from(size).ok())
                        .unwrap_or(u16::MAX),
                );
            }
            "seek" | "tell" => {
                let handle = call.word()?;
                let position = if name == "seek" {
                    let offset = i64::from(i32::from_le_bytes(call.dword()?.to_le_bytes()));
                    match call.word()? {
                        0 => u64::try_from(offset)
                            .map(SeekFrom::Start)
                            .map_err(|_| io::Error::other("negative absolute seek")),
                        1 => Ok(SeekFrom::Current(offset)),
                        2 => Ok(SeekFrom::End(offset)),
                        _ => return Err(VmError::Arguments),
                    }
                } else {
                    Ok(SeekFrom::Current(0))
                };
                let file = self.file(handle)?;
                let result = position
                    .and_then(|position| file.seek(position))
                    .and_then(position32);
                call.return_dword(report(name, result.map_err(Failure::Io))?.unwrap_or(u32::MAX));
            }
            "close" => {
                let handle = call.word()?;
                self.files.remove(&handle).ok_or_else(invalid_file)?;
                call.return_word(1);
            }
            "rename" | "filecopy" => {
                let source = path_argument(call)?;
                let destination = path_argument(call)?;
                let result = self.transfer(&source, &destination, name == "filecopy");
                call.return_word(u16::from(report(name, result)?.is_some()));
            }
            "remove" | "fileexists" | "filesize" => {
                let path = path_argument(call)?;
                let result = (|| {
                    let path = self.resolve(&path)?;
                    let metadata = fs::metadata(&path)?;
                    regular(&metadata)?;
                    if name == "remove" {
                        fs::remove_file(path)?;
                    }
                    if name == "filesize" {
                        position32(metadata.len()).map_err(Failure::Io)
                    } else {
                        Ok(0)
                    }
                })();
                let result = report(name, result)?;
                if name == "filesize" {
                    call.return_dword(result.unwrap_or(u32::MAX));
                } else {
                    call.return_word(u16::from(result.is_some()));
                }
            }
            "filedate" => {
                let path = path_argument(call)?;
                let target = call.reference()?;
                call.read(target, 0, 6)?;
                let result = (|| stamp(&fs::metadata(self.resolve(&path)?)?))();
                let result = report(name, result)?;
                if let Some(stamp) = result {
                    call.write(target, 0, &stamp)?;
                }
                call.return_word(u16::from(result.is_some()));
            }
            "filefindfirst" => {
                let target = call.reference()?;
                let old = find_token(call, target)?;
                let filespec = path_argument(call)?;
                let attributes = call.word()?;
                if attributes & !0x3f != 0 {
                    return Err(VmError::Arguments);
                }
                self.close_search(old)?;
                call.write(target, 0, &0u32.to_le_bytes())?;
                if let Some(search) = report(name, self.search(&filespec, attributes))? {
                    if self.searches.len() == LIMIT {
                        tracing::warn!(operation = name, "MEX search handle limit reached");
                        call.return_word(0);
                        return Ok(true);
                    }
                    let token = self.next_search;
                    self.next_search = self
                        .next_search
                        .checked_add(1)
                        .ok_or_else(|| VmError::Host("MEX search token space exhausted".into()))?;
                    self.searches.insert(token, search);
                    call.write(target, 0, &token.to_le_bytes())?;
                    let result = self.find_next(call, target, token)?;
                    if !result {
                        self.searches.remove(&token);
                        call.write(target, 0, &0u32.to_le_bytes())?;
                    }
                    call.return_word(u16::from(result));
                } else {
                    call.return_word(0);
                }
            }
            "filefindnext" | "filefindclose" => {
                let target = call.reference()?;
                let token = find_token(call, target)?;
                let found = if name == "filefindclose" {
                    self.close_search(token)?;
                    call.write(target, 0, &0u32.to_le_bytes())?;
                    false
                } else {
                    token != 0 && self.find_next(call, target, token)?
                };
                call.return_word(u16::from(found));
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn file(&mut self, handle: u16) -> Result<&mut File, VmError> {
        self.files.get_mut(&handle).ok_or_else(invalid_file)
    }

    fn open(&mut self, input: &str, mode: u16) -> FileResult<u16> {
        let path = self.resolve(input)?;
        if self.files.len() == LIMIT || self.next_file == u16::MAX {
            return Err(io::Error::other("MEX file handle limit reached").into());
        }
        match fs::metadata(&path) {
            Ok(metadata) => regular(&metadata)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound && mode & 1 != 0 => {}
            Err(error) => return Err(error.into()),
        }
        let write = mode & 4 != 0;
        // Rust's create/truncate requires write access; read-only create is
        // intentionally rejected rather than silently granting write access.
        if mode & 1 != 0 && !write {
            return Err(io::Error::other("create requires write access").into());
        }
        let file = OpenOptions::new()
            .read(!write || mode & 2 != 0)
            .write(write)
            .create(mode & 1 != 0)
            .truncate(mode & 1 != 0)
            .append(mode & 8 != 0 && write)
            .open(&path)?;
        regular(&file.metadata()?)?;
        let handle = self.next_file;
        self.next_file += 1;
        self.files.insert(handle, file);
        Ok(handle)
    }

    fn transfer(&self, source: &str, destination: &str, copy: bool) -> FileResult<()> {
        let source = self.resolve(source)?;
        let destination = self.resolve(destination)?;
        regular(&fs::metadata(&source)?)?;
        match fs::metadata(&destination) {
            Ok(metadata) => {
                regular(&metadata)?;
                if fs::canonicalize(&source)? == fs::canonicalize(&destination)? {
                    return Err(io::Error::other("source and destination are identical").into());
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        if copy {
            fs::copy(source, destination)?;
        } else {
            fs::rename(source, destination)?;
        }
        Ok(())
    }

    fn resolve(&self, input: &str) -> FileResult<PathBuf> {
        validate_input(input)?;
        let path = self.paths.resolve(input).map_err(|error| match error {
            PathError::Io { source, .. } => Failure::Io(source),
            error => Failure::Vm(VmError::Host(format!("MEX path rejected: {error}"))),
        })?;
        self.check_tree(&path)?;
        Ok(path)
    }

    fn check_tree(&self, path: &Path) -> FileResult<()> {
        let suffix = path
            .strip_prefix(&self.root)
            .map_err(|_| denied("path is outside the system tree"))?;
        let mut current = self.root.clone();
        for component in suffix.components() {
            let Component::Normal(name) = component else {
                return Err(denied("non-normal path component").into());
            };
            validate_component(&name.to_string_lossy())?;
            current.push(name);
            match fs::symlink_metadata(&current) {
                Ok(metadata) => {
                    if is_link(&metadata) {
                        return Err(denied("symlink/reparse path component").into());
                    }
                    if !fs::canonicalize(&current)?.starts_with(&self.root) {
                        return Err(denied("canonical path is outside the system tree").into());
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound && current == path => {
                    // Only the final component may be absent.
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    fn search(&self, input: &str, attributes: u16) -> FileResult<Search> {
        validate_input(input)?;
        let split = input.rfind(['/', '\\']);
        let (directory, pattern) =
            split.map_or((".", input), |at| (&input[..=at], &input[at + 1..]));
        if pattern.is_empty() || pattern.contains(':') || directory.contains(['*', '?']) {
            return Err(VmError::Arguments.into());
        }
        let directory = self.resolve(directory)?;
        Ok(Search {
            entries: fs::read_dir(directory)?,
            pattern: pattern.to_owned(),
            attributes,
        })
    }

    fn close_search(&mut self, token: u32) -> Result<(), VmError> {
        if token != 0 && self.searches.remove(&token).is_none() {
            return Err(denied("invalid MEX search handle"));
        }
        Ok(())
    }

    fn find_next(
        &mut self,
        call: &mut HostCall<'_, '_>,
        target: Reference,
        token: u32,
    ) -> Result<bool, VmError> {
        loop {
            if call.remaining_time().is_some_and(|time| time.is_zero()) {
                return Err(VmError::TimeLimit);
            }
            let search = self
                .searches
                .get_mut(&token)
                .ok_or_else(|| denied("invalid MEX search handle"))?;
            let Some(entry) = search.entries.next() else {
                return Ok(false);
            };
            let Some(entry) = report("filefindnext", entry.map_err(Failure::Io))? else {
                return Ok(false);
            };
            let filename = entry.file_name();
            let filename = filename
                .to_str()
                .ok_or_else(|| denied("filename is not Unicode"))?;
            if !wildcard(&search.pattern, filename) {
                continue;
            }
            let requested = search.attributes;
            let info = (|| {
                self.check_tree(&entry.path())?;
                let metadata = entry.metadata()?;
                let attributes = attributes(&metadata, filename);
                if attributes & 0x16 & !requested != 0 || !(metadata.is_file() || metadata.is_dir())
                {
                    return Ok(None);
                }
                let size = u32::try_from(metadata.len())
                    .map_err(|_| io::Error::other("file size exceeds the MEX dword range"))?;
                let stamp = stamp(&metadata)?;
                Ok(Some((size, stamp, attributes)))
            })();
            let Some(Some((size, stamp, attributes))) = report("filefindnext", info)? else {
                continue;
            };
            let encoded = Charset::Cp437
                .encode(filename, ControlMode::Text)
                .map_err(|error| denied(&format!("filename cannot be encoded: {error}")))?;
            call.write_string(target, 4, &encoded)?;
            call.write(target, 10, &size.to_le_bytes())?;
            call.write(target, 14, &stamp)?;
            call.write(target, 20, &attributes.to_le_bytes())?;
            return Ok(true);
        }
    }
}

impl Intrinsics for FileIntrinsics {
    fn invoke(&mut self, name: &str, call: &mut HostCall<'_, '_>) -> Result<(), VmError> {
        if self.dispatch(name, call)? {
            Ok(())
        } else {
            Err(VmError::Import(name.to_owned()))
        }
    }
}

impl Drop for FileIntrinsics {
    fn drop(&mut self) {
        self.files.clear();
        self.searches.clear();
    }
}

fn report<T>(operation: &str, result: FileResult<T>) -> Result<Option<T>, VmError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(Failure::Vm(error)) => Err(error),
        Err(Failure::Io(error)) => {
            tracing::warn!(operation, %error, "MEX file operation failed");
            Ok(None)
        }
    }
}

fn denied(reason: &str) -> VmError {
    VmError::Host(reason.to_owned())
}

fn invalid_file() -> VmError {
    denied("invalid MEX file handle")
}

fn path_argument(call: &mut HostCall<'_, '_>) -> Result<String, VmError> {
    Charset::Cp437
        .decode(&call.bytes()?, ControlMode::Text)
        .map_err(|error| denied(&format!("invalid MEX filename: {error}")))
}

fn find_token(call: &HostCall<'_, '_>, target: Reference) -> Result<u32, VmError> {
    let data = call.read(target, 0, FIND_SIZE)?;
    call.read_string(target, 4)?;
    Ok(u32::from_le_bytes([data[0], data[1], data[2], data[3]]))
}

fn validate_input(input: &str) -> Result<(), VmError> {
    if input.is_empty()
        || input.starts_with(['/', '\\'])
            && input
                .chars()
                .nth(1)
                .is_some_and(|ch| ch == '/' || ch == '\\')
        || input.chars().any(char::is_control)
    {
        return Err(denied("invalid MEX path/device namespace"));
    }
    for (index, component) in input.split(['/', '\\']).enumerate() {
        if component == ".." {
            return Err(denied("parent traversal"));
        }
        let component = if index == 0
            && component.as_bytes().get(1) == Some(&b':')
            && component.as_bytes()[0].is_ascii_alphabetic()
        {
            &component[2..]
        } else {
            component
        };
        if !component.is_empty() && component != "." {
            validate_component(component)?;
        }
    }
    Ok(())
}

fn validate_component(component: &str) -> Result<(), VmError> {
    let base = component
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ')
        .to_uppercase();
    let device = matches!(
        base.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        base.strip_prefix(prefix).is_some_and(|number| {
            matches!(
                number,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    });
    if device || component.contains(':') || component.ends_with(['.', ' ']) {
        Err(denied(
            "reserved device, stream, or ambiguous path component",
        ))
    } else {
        Ok(())
    }
}

fn regular(metadata: &Metadata) -> io::Result<()> {
    if metadata.is_file() {
        Ok(())
    } else {
        Err(io::Error::other("MEX operation requires a regular file"))
    }
}

fn is_link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn position32(position: u64) -> io::Result<u32> {
    // Positions use signed longs; 0xffffffff is reserved for failure.
    i32::try_from(position)
        .map(|value| u32::from_le_bytes(value.to_le_bytes()))
        .map_err(|_| io::Error::other("file position/size exceeds the MEX long range"))
}

fn read_line(file: &mut File) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    while data.len() < 512 {
        let mut byte = [0];
        if file.read(&mut byte)? == 0 {
            if data.is_empty() {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "end of file"));
            }
            break;
        }
        if byte[0] == b'\n' {
            if data.last() == Some(&b'\r') {
                data.pop();
            }
            break;
        }
        data.push(byte[0]);
    }
    Ok(data)
}

fn stamp(metadata: &Metadata) -> FileResult<[u8; 6]> {
    let time = jiff::Timestamp::try_from(metadata.modified()?)
        .map_err(io::Error::other)?
        .to_zoned_datetime(jiff::tz::TimeZone::system());
    if !(1980..=2107).contains(&time.year()) {
        return Err(io::Error::other("file date is outside the DOS range").into());
    }
    let values = [
        i32::from(time.day()),
        i32::from(time.month()),
        i32::from(time.year()) - 1980,
        i32::from(time.hour()),
        i32::from(time.minute()),
        i32::from(time.second()) / 2,
    ];
    let mut stamp = [0; 6];
    for (target, value) in stamp.iter_mut().zip(values) {
        *target = u8::try_from(value).map_err(io::Error::other)?;
    }
    Ok(stamp)
}

fn attributes(metadata: &Metadata, filename: &str) -> u16 {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let _ = filename;
        u16::try_from(metadata.file_attributes() & 0x3f).unwrap_or_default()
    }
    #[cfg(not(windows))]
    {
        u16::from(metadata.permissions().readonly())
            | if filename.starts_with('.') { 2 } else { 0 }
            | if metadata.is_dir() { 16 } else { 32 }
    }
}

fn wildcard(pattern: &str, filename: &str) -> bool {
    let pattern = if pattern == "*.*" { "*" } else { pattern };
    let pattern: Vec<_> = pattern.chars().map(|ch| ch.to_ascii_lowercase()).collect();
    let filename: Vec<_> = filename.chars().map(|ch| ch.to_ascii_lowercase()).collect();
    let (mut p, mut f, mut star, mut retry) = (0, 0, None, 0);
    while f < filename.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == filename[f]) {
            p += 1;
            f += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            p += 1;
            retry = f;
        } else if let Some(previous) = star {
            p = previous + 1;
            retry += 1;
            f = retry;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}
