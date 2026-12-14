//! Pre-login display selection and terminal interactions.

use std::{collections::HashSet, fs, io, path::PathBuf, time::Duration};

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

use crate::login::LoginIo;
use crate::transfer::Transfer;

pub(crate) struct LoginDisplays {
    paths: SysPath,
    files: Vec<(DisplayFileKeyword, String)>,
    rip_path: Option<String>,
    languages: Vec<(String, Option<DefaultLanguage>)>,
    access: AccessEvaluator,
    pub(crate) check_rip: bool,
    system_name: String,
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
        let files = settings
            .session
            .iter()
            .filter_map(|entry| {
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
        Ok(Self {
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
                .unwrap_or_else(|| "Maximus".to_owned()),
        })
    }

    fn selected(&self, index: u8) -> Option<&DefaultLanguage> {
        self.languages
            .get(usize::from(index))
            .and_then(|(_, table)| table.as_ref())
    }

    pub(crate) fn available_languages(&self) -> impl Iterator<Item = (usize, &str)> {
        self.languages
            .iter()
            .enumerate()
            .filter_map(|(index, (name, table))| table.as_ref().map(|_| (index, name.as_str())))
    }

    pub(crate) async fn show<R, W>(
        &self,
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
        self.show_named(name, io, user).await
    }

    pub(crate) async fn show_named<R, W>(
        &self,
        name: &str,
        io: &mut LoginIo<R, W>,
        user: Option<&User>,
    ) -> Result<bool>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let caps = &io.caps;
        let rip = caps.rip.is_some();
        let mode = caps.video_mode();
        let encoder = TerminalEncoder::new(mode, io.charset).with_colour(caps.colour_depth, false);
        let mut host = LoginHost {
            paths: &self.paths,
            rip_path: self.rip_path.as_deref(),
            rip_assets_sent: &mut io.rip_assets_sent,
            keys: &mut io.keys,
            writer: &mut io.writer,
            control: io.control.as_ref(),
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
                tracing::warn!(%script, "MEX display execution is not implemented");
                return Ok(false);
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
    rip_assets_sent: &'a mut HashSet<String>,
    keys: &'a mut KeyReader<R>,
    writer: &'a mut W,
    control: Option<&'a max_net::Control>,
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
            if self.rip_assets_sent.contains(&key) {
                continue;
            }
            if tokio::time::Instant::now() >= deadline {
                tracing::warn!("RIP cache query budget expired");
                break;
            }
            self.writer
                .write_all(format!("\r!|1F020000{}\r\n", asset.name.replace('!', "\\!")).as_bytes())
                .await?;
            self.writer.flush().await?;
            match tokio::time::timeout_at(deadline, read_cache_reply(self.keys)).await {
                Ok(Ok(CacheReply::Size(size))) if size == asset.size => {
                    self.rip_assets_sent.insert(key);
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
        self.keys.push_front(pending_key);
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
        let binary = self.control.map(max_net::Control::binary_mode);
        self.writer.write_all(b"\r!|0\x1b07040000<>\r\n").await?;
        self.writer.flush().await?;
        tracing::info!(files = files.len(), "sending missing RIP assets");
        let mut transfer = Transfer::new(self.keys.raw_input(), self.writer, "zmodem", binary);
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
                self.rip_assets_sent.insert(asset.name.to_ascii_lowercase());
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
        self.writer.write_all(bytes).await
    }

    async fn load(&mut self, name: &str) -> io::Result<Document> {
        match self.source(name).await? {
            Source::File(path, format) => self.read_display(path, format).await,
            Source::Mex(_) => Err(io::Error::other("MEX display execution is not implemented")),
        }
    }

    async fn action(&mut self, action: Action<'_>) -> io::Result<Response> {
        match action {
            Action::Pause => {
                self.writer.flush().await?;
                loop {
                    if self.keys.read_key().await.map_err(io::Error::other)? == Key::Enter {
                        return Ok(Response::Continue);
                    }
                }
            }
            Action::More => {
                self.writer.write_all(b"\r\nMore? [Y/n] ").await?;
                self.writer.flush().await?;
                Ok(
                    match self.keys.read_key().await.map_err(io::Error::other)? {
                        Key::Char('n' | 'N') | Key::Escape => Response::Abort,
                        _ => Response::Continue,
                    },
                )
            }
            Action::ReadChoice(argument) if !argument.is_empty() => {
                self.writer.flush().await?;
                loop {
                    let key = self.keys.read_key().await.map_err(io::Error::other)?;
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
