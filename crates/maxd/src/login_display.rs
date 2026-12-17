//! Pre-login display selection and terminal interactions.

use std::{fs, io, path::PathBuf, time::Duration};

use anyhow::{Context, Result};
use max_config::{
    AccessDefinitions, DisplayFileKeyword, LanguageDefinitions, LtfFile, MadFile, MaxCtlSettings,
    SessionKeyword, StringTable, SystemConfig, SystemPath, V3Platform,
};
use max_core::access::{AccessContext, AccessEvaluator};
use max_display::files::{self, ArtOptions, Document, Source, Variant};
use max_display::interpreter::{self, Action, Host, Profile, Response};
use max_display::language::{self, Language, Languages, Param, StringId};
use max_legacy::mecca::Family;
use max_paths::{PathError, SysPath};
use max_store::users::User;
use max_term::avatar::AvatarTranslator;
use max_term::{
    Capabilities, Extensions, Key, KeyReader, OutputCharset, TerminalEncoder, TerminalError,
};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};

use crate::login::{Login, LoginIo};
use crate::transfer::Transfer;

pub(crate) struct LoginDisplays {
    paths: SysPath,
    files: Vec<(DisplayFileKeyword, String)>,
    rip_path: Option<String>,
    languages: Vec<(String, Option<DefaultLanguage>)>,
    access: AccessEvaluator,
    pub(crate) check_rip: bool,
    system_name: String,
    mex_config: std::collections::BTreeMap<u16, String>,
}

enum DefaultLanguage {
    Source(MadFile),
    Compiled(StringTable),
}

impl DefaultLanguage {
    const fn borrow(&self) -> Language<'_> {
        match self {
            Self::Source(mad) => Language::Source(mad),
            Self::Compiled(table) => Language::Compiled(table),
        }
    }

    fn tag(&self) -> &str {
        match self {
            Self::Source(mad) => &mad.table.language,
            Self::Compiled(table) => &table.language,
        }
    }
}

impl LoginDisplays {
    pub(crate) fn mex_settings(&self, index: u8) -> max_session::mex::services::Settings {
        let mut settings = max_session::mex::services::Settings {
            config_strings: self.mex_config.clone(),
            languages: self
                .languages
                .iter()
                .enumerate()
                .filter_map(|(index, (name, _))| {
                    u8::try_from(index).ok().map(|index| (index, name.clone()))
                })
                .collect(),
            ..max_session::mex::services::Settings::default()
        };
        for language in [self.selected(0), self.selected(index)]
            .into_iter()
            .flatten()
        {
            let table = match language {
                DefaultLanguage::Source(mad) => &mad.table,
                DefaultLanguage::Compiled(table) => table,
            };
            for heap in &table.heaps {
                let mut strings = std::collections::BTreeMap::new();
                for (offset, bytes) in heap.strings.iter().enumerate() {
                    if let Ok(offset) = u16::try_from(offset) {
                        let text = max_legacy::text::cp437(bytes);
                        settings
                            .language_strings
                            .insert(heap.first_number.saturating_add(offset), text.clone());
                        strings.insert(offset, text);
                    }
                }
                settings.language_heaps.insert(heap.name.clone(), strings);
            }
        }
        settings
    }

    pub(crate) async fn cached_asset<R, W>(
        &self,
        io: &mut LoginIo<R, W>,
        name: &str,
    ) -> Result<Option<u32>>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        anyhow::ensure!(
            io.caps.rip.is_some() && max_xfer::zmodem::safe_name(name),
            "invalid RIP cache query"
        );
        io.write(format!("\r!|1F020000{}\r\n", name.replace('!', "\\!")).as_bytes())
            .await?;
        match read_cache_reply(&mut io.keys).await? {
            CacheReply::Missing => Ok(None),
            CacheReply::Size(size) => Ok(Some(u32::try_from(size)?)),
            CacheReply::Unexpected(key) => {
                io.keys.push_front([key]);
                anyhow::bail!("unexpected RIP cache response")
            }
            CacheReply::Invalid => anyhow::bail!("invalid RIP cache response"),
        }
    }

    pub(crate) async fn send_asset<R, W>(
        &self,
        login: &Login,
        io: &mut LoginIo<R, W>,
        name: &str,
    ) -> Result<()>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        anyhow::ensure!(
            self.rip_path.is_some() && max_xfer::zmodem::safe_name(name),
            "invalid RIP asset request"
        );
        let mode = io.caps.video_mode();
        let mut host = LoginHost {
            paths: &self.paths,
            rip_path: self.rip_path.as_deref(),
            login,
            io,
            user: None,
            variant: Variant {
                mode,
                rip: true,
                language: None,
            },
            system_name: &self.system_name,
        };
        host.send_rip_assets(vec![name.to_owned()]).await?;
        anyhow::ensure!(
            host.io.rip_assets_sent.contains(&name.to_ascii_lowercase()),
            "RIP asset was not acknowledged"
        );
        Ok(())
    }
    pub(crate) async fn new(
        config: &SystemConfig,
        settings: &MaxCtlSettings,
        paths: SysPath,
        access: &AccessDefinitions,
    ) -> Result<Self> {
        let check_rip = settings.session.iter().any(|entry| {
            entry.keyword == SessionKeyword::Check
                && entry
                    .arguments
                    .first()
                    .is_some_and(|argument| argument.is_keyword("rip"))
        });
        let files: Vec<_> = settings
            .session
            .iter()
            .filter_map(|entry| {
                if max_config::doors::hook(entry).is_some() {
                    return None;
                }
                let SessionKeyword::DisplayFile(kind) = entry.keyword else {
                    return None;
                };
                let path = entry
                    .arguments
                    .iter()
                    .map(|token| token.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                Some((kind, path))
            })
            .collect();
        let rip_path = settings.session.iter().rev().find_map(|entry| {
            (entry.keyword == SessionKeyword::Rip
                && entry
                    .arguments
                    .first()
                    .is_some_and(|argument| argument.is_keyword("path")))
            .then(|| entry.arguments.get(1).map(|argument| argument.text.clone()))
            .flatten()
        });
        let languages =
            LanguageDefinitions::parse(config).map_err(|error| crate::diagnostic_error(&error))?;
        let mut loaded = Vec::new();
        for entry in languages.languages {
            let directory = settings
                .system
                .paths
                .iter()
                .rev()
                .find_map(|(kind, path)| (*kind == SystemPath::Language).then_some(path.as_str()))
                .unwrap_or("Lang");
            let base = if directory.is_empty() || entry.name.contains(['\\', '/', ':']) {
                entry.name.clone()
            } else if directory.ends_with(['\\', '/', ':']) {
                format!("{directory}{}", entry.name)
            } else {
                format!("{directory}\\{}", entry.name)
            };
            let resolver = paths.clone();
            let language =
                match tokio::task::spawn_blocking(move || load_language(&resolver, &base)).await? {
                    Ok(language) => Some(language),
                    Err(error) => {
                        tracing::warn!(language = %entry.name, %error, "could not load language");
                        None
                    }
                };
            loaded.push((entry.name, language));
        }
        let mex_config = mex_config(settings, &files);
        Ok(Self {
            mex_config,
            paths,
            files,
            rip_path,
            languages: loaded,
            access: access.evaluator(),
            check_rip,
            system_name: settings
                .system
                .name
                .clone()
                .unwrap_or_else(|| "Imperator".to_owned()),
        })
    }

    fn selected(&self, index: u8) -> Option<&DefaultLanguage> {
        self.languages
            .get(usize::from(index))
            .and_then(|(_, table)| table.as_ref())
    }

    pub(crate) fn language_tag(&self, index: u8) -> Option<&str> {
        self.selected(index).map(DefaultLanguage::tag)
    }

    pub(crate) fn available_languages(&self) -> impl Iterator<Item = (usize, &str)> {
        self.languages
            .iter()
            .enumerate()
            .filter_map(|(index, (name, table))| table.as_ref().map(|_| (index, name.as_str())))
    }

    pub(crate) async fn show<R, W>(
        &self,
        login: &Login,
        kind: DisplayFileKeyword,
        io: &mut LoginIo<R, W>,
        user: Option<&User>,
    ) -> Result<bool>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let Some((_, name)) = self.files.iter().rev().find(|(file, _)| *file == kind) else {
            return Ok(false);
        };
        self.show_named(login, name, io, user).await
    }

    pub(crate) async fn show_named<R, W>(
        &self,
        login: &Login,
        name: &str,
        io: &mut LoginIo<R, W>,
        user: Option<&User>,
    ) -> Result<bool>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let caps = &io.caps.clone();
        let rip = caps.rip.is_some();
        let mode = caps.video_mode();
        let encoder = TerminalEncoder::new(mode, io.charset).with_colour(caps.colour_depth, false);
        let mut host = LoginHost {
            paths: &self.paths,
            rip_path: self.rip_path.as_deref(),
            login,
            io,
            user,
            variant: Variant {
                mode,
                rip,
                language: self
                    .selected(user.map_or(0, |user| user.settings.language))
                    .or_else(|| self.selected(0))
                    .map(DefaultLanguage::tag),
            },
            system_name: &self.system_name,
        };
        let document = match host.source(name).await? {
            Source::File(path, format) => host.read_display(path, format).await?,
            Source::Mex(script) => {
                Box::pin(crate::mex::display(login, host.io, user, &script)).await?;
                return Ok(true);
            }
        };
        let caller = user.map_or_else(
            || AccessContext {
                privilege: 0,
                real_privilege: 0,
                keys: 0,
                name: String::new(),
                alias: String::new(),
            },
            |user| AccessContext {
                privilege: user.priv_level,
                real_privilege: user.priv_level,
                keys: user.keys,
                name: user.name.clone(),
                alias: user.alias.clone().unwrap_or_default(),
            },
        );
        let profile = Profile {
            access: &self.access,
            caller: &caller,
            class_keys: &[],
            rip,
            columns: caps.screen_size.map_or(80, |(_, columns)| columns),
            art: ArtOptions {
                ice_colour: caps.ice_colour,
                extensions: Extensions::from_capabilities(caps),
            },
        };
        interpreter::render(document, encoder, &profile, &mut host).await?;
        Ok(true)
    }

    pub(crate) fn text(
        &self,
        id: StringId,
        parameters: &[Param<'_>],
        fallback: &[u8],
        caps: &Capabilities,
        charset: OutputCharset,
    ) -> Result<Vec<u8>> {
        self.text_selected(id, parameters, fallback, caps, charset, 0)
    }

    pub(crate) fn plain_text(
        &self,
        id: StringId,
        parameters: &[Param<'_>],
        fallback: &[u8],
        index: u8,
    ) -> Result<String> {
        Ok(String::from_utf8(self.text_selected(
            id,
            parameters,
            fallback,
            &Capabilities::default(),
            OutputCharset::Utf8,
            index,
        )?)?)
    }

    pub(crate) fn text_selected(
        &self,
        id: StringId,
        parameters: &[Param<'_>],
        fallback: &[u8],
        caps: &Capabilities,
        charset: OutputCharset,
        index: u8,
    ) -> Result<Vec<u8>> {
        let encoder =
            TerminalEncoder::new(caps.video_mode(), charset).with_colour(caps.colour_depth, false);
        let selected = self.selected(index);
        let rendered = if let Some(language) = self.selected(0).or(selected) {
            let localized = Languages {
                default: language.borrow(),
                selected: selected.map(DefaultLanguage::borrow),
            };
            match localized.get(id, caps.rip.is_some()).and_then(|template| {
                language::render(
                    template,
                    parameters,
                    &mut AvatarTranslator::new(encoder.clone()),
                )
            }) {
                Ok(text) => text,
                Err(error) => {
                    tracing::debug!(?id, %error, "using built-in session string");
                    language::render(fallback, parameters, &mut AvatarTranslator::new(encoder))?
                }
            }
        } else {
            language::render(fallback, parameters, &mut AvatarTranslator::new(encoder))?
        };
        Ok(if caps.rip.is_some() {
            rendered
        } else {
            max_term::rip::strip(&rendered)
        })
    }
}

fn mex_config(
    settings: &MaxCtlSettings,
    displays: &[(DisplayFileKeyword, String)],
) -> std::collections::BTreeMap<u16, String> {
    let mut strings = std::collections::BTreeMap::new();
    strings.insert(0, settings.system.sysop.clone().unwrap_or_default());
    strings.insert(1, settings.system.name.clone().unwrap_or_default());
    for (number, kind, default) in [
        (3, SystemPath::System, "."),
        (4, SystemPath::Misc, "Misc"),
        (6, SystemPath::Temp, "Temp"),
        (7, SystemPath::Ipc, "Ipc"),
    ] {
        let path = settings
            .system
            .paths
            .iter()
            .rev()
            .find(|(key, _)| *key == kind)
            .map_or(default, |(_, path)| path.as_str());
        strings.insert(number, format!("{}\\", path.trim_end_matches(['\\', '/'])));
    }
    if let Some((_, name)) = settings
        .system
        .files
        .iter()
        .rev()
        .find(|(kind, _)| *kind == max_config::SystemFile::Password)
    {
        strings.insert(8, name.clone());
    }
    if let Some(name) = &settings.system.log_file {
        strings.insert(9, name.clone());
    }
    for (kind, name) in displays {
        use DisplayFileKeyword as D;
        let number = match kind {
            D::BeginChat => 11,
            D::EndChat => 12,
            D::NotFound => 14,
            D::Logo => 16,
            D::BadLogon => 17,
            D::Welcome => 18,
            D::Quote => 19,
            D::NewUser1 => 20,
            D::NewUser2 => 21,
            D::Rookie => 22,
            D::Application => 23,
            D::ByeBye => 24,
            D::Leaving => 25,
            D::Returning => 26,
            D::DayLimit => 27,
            D::TimeWarn => 28,
            D::TooSlow => 29,
            D::Barricade => 30,
            D::ShellLeaving => 31,
            D::ShellReturning => 32,
            D::CantEnterArea => 33,
            D::XferBaud => 35,
            D::FileAreas => 36,
            D::NoSpace => 37,
            D::FilenameFormat => 38,
            D::ProtocolDump => 43,
            D::MsgAreas => 44,
            D::NoMail => 46,
            D::BoredHelp => 50,
            D::ReplaceHelp => 51,
            D::InquireHelp => 52,
            D::LocateHelp => 53,
            D::ContentsHelp => 54,
            D::MaxedHelp => 55,
            D::ScanHelp => 56,
            D::ListHelp => 57,
            _ => continue,
        };
        strings.insert(number, name.clone());
    }
    strings
}

fn load_language(paths: &SysPath, base: &str) -> Result<DefaultLanguage> {
    let path = paths
        .resolve_with_extensions(base, &[".mad", ".ltf"])?
        .with_context(|| format!("login language `{base}` not found"))?;
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mad"))
    {
        Ok(DefaultLanguage::Source(
            MadFile::load(&format!("{base}.mad"), paths, V3Platform::Nt)
                .map_err(|error| crate::diagnostic_error(&error))?,
        ))
    } else {
        Ok(DefaultLanguage::Compiled(LtfFile::load(&path)?.table))
    }
}

struct LoginHost<'a, R, W> {
    paths: &'a SysPath,
    rip_path: Option<&'a str>,
    login: &'a Login,
    io: &'a mut LoginIo<R, W>,
    user: Option<&'a User>,
    variant: Variant<'a>,
    system_name: &'a str,
}

impl<R, W> LoginHost<'_, R, W> {
    async fn source(&mut self, name: &str) -> io::Result<Source> {
        let paths = self.paths.clone();
        let name = name.to_owned();
        let mode = self.variant.mode;
        let rip = self.variant.rip;
        let language = self.variant.language.map(str::to_owned);
        tokio::task::spawn_blocking(move || {
            files::resolve(
                &paths,
                &name,
                Variant {
                    mode,
                    rip,
                    language: language.as_deref(),
                },
            )
            .map_err(io::Error::other)
        })
        .await?
    }
}

struct RipAsset {
    path: PathBuf,
    name: String,
    size: u64,
}

const MAX_RIP_ASSET_BYTES: u64 = 8 * 1024 * 1024;
const MAX_RIP_BATCH_BYTES: u64 = 32 * 1024 * 1024;
const MAX_RIP_ASSETS: usize = 32;
const RIP_QUERY_BUDGET: Duration = Duration::from_secs(3);

enum CacheReply {
    Missing,
    Size(u64),
    Unexpected(Key),
    Invalid,
}

impl<R, W> LoginHost<'_, R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    async fn read_display(&mut self, path: PathBuf, format: files::Format) -> io::Result<Document> {
        let document = files::read(path, format).await?;
        if self.variant.rip && self.rip_path.is_some() {
            let references = files::rip_asset_references(&document);
            if !references.is_empty() {
                self.send_rip_assets(references).await?;
            }
        }
        Ok(document)
    }

    async fn send_rip_assets(&mut self, references: Vec<String>) -> io::Result<()> {
        let Some(rip_path) = self.rip_path else {
            return Ok(());
        };
        let paths = self.paths.clone();
        let rip_path = rip_path.to_owned();
        let assets =
            tokio::task::spawn_blocking(move || resolve_rip_assets(&paths, &rip_path, &references))
                .await
                .map_err(io::Error::other)??;
        let mut missing = Vec::new();
        let mut pending_key = None;
        let deadline = tokio::time::Instant::now() + RIP_QUERY_BUDGET;
        for asset in assets {
            let key = asset.name.to_ascii_lowercase();
            if self.io.rip_assets_sent.contains(&key) {
                continue;
            }
            if tokio::time::Instant::now() >= deadline {
                tracing::warn!("RIP cache query budget expired");
                break;
            }
            self.io
                .writer
                .write_all(format!("\r!|1F020000{}\r\n", asset.name.replace('!', "\\!")).as_bytes())
                .await?;
            self.io.writer.flush().await?;
            match tokio::time::timeout_at(deadline, read_cache_reply(&mut self.io.keys)).await {
                Ok(Ok(CacheReply::Size(size))) if size == asset.size => {
                    self.io.rip_assets_sent.insert(key);
                }
                Ok(Ok(CacheReply::Missing | CacheReply::Size(_))) => missing.push(asset),
                Ok(Err(error)) => return Err(io::Error::other(error)),
                reply => {
                    if let Ok(Ok(CacheReply::Unexpected(key))) = reply {
                        pending_key = Some(key);
                    }
                    tracing::warn!(asset = %asset.name, "no valid RIP cache reply; not sending unconfirmed assets");
                    break;
                }
            }
        }
        let result = self.send_rip_batch(missing).await;
        self.io.keys.push_front(pending_key);
        result
    }

    async fn send_rip_batch(&mut self, missing: Vec<RipAsset>) -> io::Result<()> {
        if missing.is_empty() {
            return Ok(());
        }

        let files: Vec<_> = missing
            .iter()
            .map(|asset| max_xfer::zmodem::SendFile {
                path: &asset.path,
                name: &asset.name,
            })
            .collect();
        let binary = self.io.control.as_ref().map(max_net::Control::binary_mode);
        self.io.writer.write_all(b"\r!|0\x1b07040000<>\r\n").await?;
        self.io.writer.flush().await?;
        tracing::info!(files = files.len(), "sending missing RIP assets");
        let mut transfer = Transfer::new(
            self.io.keys.raw_input(),
            &mut self.io.writer,
            "zmodem",
            binary,
        );
        let result = max_xfer::zmodem::send_with_receipts(
            &mut transfer.input,
            &mut transfer.output,
            &files,
            Duration::from_secs(120),
        )
        .await;
        let receipts = transfer.finish(result).map_err(io::Error::other)?;
        for (asset, acknowledged) in missing.into_iter().zip(receipts) {
            if acknowledged {
                self.io
                    .rip_assets_sent
                    .insert(asset.name.to_ascii_lowercase());
            } else {
                tracing::warn!(asset = %asset.name, "client skipped RIP asset");
            }
        }
        Ok(())
    }
}

async fn read_cache_reply<R: AsyncRead + Unpin>(
    keys: &mut KeyReader<R>,
) -> Result<CacheReply, TerminalError> {
    match keys.read_key().await? {
        Key::Char('0') => {
            return Ok(if keys.read_key().await? == Key::Enter {
                CacheReply::Missing
            } else {
                CacheReply::Invalid
            });
        }
        Key::Char('1') => {}
        other => return Ok(CacheReply::Unexpected(other)),
    }
    if keys.read_key().await? != Key::Char('.') {
        return Ok(CacheReply::Invalid);
    }
    let mut digits = String::new();
    loop {
        match keys.read_key().await? {
            Key::Enter => {
                return Ok(digits.parse().map_or(CacheReply::Invalid, CacheReply::Size));
            }
            Key::Char(digit) if digit.is_ascii_digit() && digits.len() < 20 => digits.push(digit),
            _ => return Ok(CacheReply::Invalid),
        }
    }
}

fn resolve_rip_assets(
    paths: &SysPath,
    rip_path: &str,
    names: &[String],
) -> io::Result<Vec<RipAsset>> {
    let root = match paths.resolve_existing(rip_path) {
        Ok(root) if root.is_dir() => root,
        other => {
            tracing::warn!(rip_path, ?other, "RIP asset directory is unavailable");
            return Ok(Vec::new());
        }
    };
    let mut total = 0_u64;
    let mut assets = Vec::new();
    for name in names {
        if assets.len() == MAX_RIP_ASSETS {
            break;
        }
        if !max_xfer::zmodem::safe_name(name) {
            continue;
        }
        let candidate = format!("{}\\{name}", rip_path.trim_end_matches(['\\', '/']));
        let path = match paths.resolve_existing(&candidate) {
            Ok(path) if path.parent() == Some(root.as_path()) => path,
            Ok(_) | Err(PathError::NotFound(_)) => continue,
            Err(error) => return Err(io::Error::other(error)),
        };
        let metadata = fs::metadata(&path)?;
        let size = metadata.len();
        if !metadata.is_file()
            || size > MAX_RIP_ASSET_BYTES
            || total.saturating_add(size) > MAX_RIP_BATCH_BYTES
        {
            continue;
        }
        total += size;
        assets.push(RipAsset {
            path,
            name: name.clone(),
            size,
        });
    }
    Ok(assets)
}

impl<R, W> Host for LoginHost<'_, R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    async fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.io.writer.write_all(bytes).await
    }

    async fn load(&mut self, name: &str) -> io::Result<Document> {
        match self.source(name).await? {
            Source::File(path, format) => self.read_display(path, format).await,
            Source::Mex(script) => {
                Box::pin(crate::mex::display(self.login, self.io, self.user, &script))
                    .await
                    .map_err(io::Error::other)?;
                Ok(Document::from(Vec::new()))
            }
        }
    }

    async fn action(&mut self, action: Action<'_>) -> io::Result<Response> {
        match action {
            Action::Mex(script) => {
                Box::pin(crate::mex::display(self.login, self.io, self.user, script))
                    .await
                    .map_err(io::Error::other)?;
                Ok(Response::Continue)
            }
            Action::Menu {
                operation,
                argument,
            } => {
                Box::pin(crate::mex::display_command(
                    self.login, self.io, self.user, operation, argument,
                ))
                .await
                .map_err(io::Error::other)?;
                Ok(Response::Continue)
            }
            Action::Pause => {
                self.io.writer.flush().await?;
                loop {
                    if self.io.keys.read_key().await.map_err(io::Error::other)? == Key::Enter {
                        return Ok(Response::Continue);
                    }
                }
            }
            Action::More => {
                self.io.writer.write_all(b"\r\nMore? [Y/n] ").await?;
                self.io.writer.flush().await?;
                Ok(
                    match self.io.keys.read_key().await.map_err(io::Error::other)? {
                        Key::Char('n' | 'N') | Key::Escape => Response::Abort,
                        _ => Response::Continue,
                    },
                )
            }
            Action::ReadChoice(argument) if !argument.is_empty() => {
                self.io.writer.flush().await?;
                loop {
                    let key = self.io.keys.read_key().await.map_err(io::Error::other)?;
                    let choice = match key {
                        Key::Enter => b'|',
                        Key::Char(character) if character.is_ascii() => character as u8,
                        _ => continue,
                    };
                    if argument.iter().any(|key| key.eq_ignore_ascii_case(&choice)) {
                        return Ok(Response::Choice(choice.to_ascii_uppercase()));
                    }
                }
            }
            Action::AutoMore(_) | Action::AbortCheck(_) => Ok(Response::Continue),
            _ => Ok(Response::Unsupported),
        }
    }

    fn value(&self, family: Family, code: u8, _fixed: &[u8]) -> Option<String> {
        match (family, code) {
            (Family::Maximus, 3) => Some(self.system_name.to_owned()),
            _ => None,
        }
    }
}
