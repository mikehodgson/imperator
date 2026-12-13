//! Pre-login display selection and terminal interactions.

use std::io;

use anyhow::{Context, Result};
use max_config::{
    AccessDefinitions, DisplayFileKeyword, LanguageDefinitions, LtfFile, MadFile, MaxCtlSettings,
    SessionKeyword, StringTable, SystemConfig, SystemPath, V3Platform,
};
use max_core::access::{AccessContext, AccessEvaluator};
use max_display::files::{self, ArtOptions, Document, Source, Variant};
use max_display::interpreter::{self, Action, Host, Profile, Response};
use max_display::language::{self, Language, Languages, StringId};
use max_paths::SysPath;
use max_term::avatar::AvatarTranslator;
use max_term::{Capabilities, Extensions, Key, KeyReader, OutputCharset, TerminalEncoder};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};

pub(crate) struct LoginDisplays {
    paths: SysPath,
    logo: Option<String>,
    language: Option<DefaultLanguage>,
    access: AccessEvaluator,
    pub(crate) check_rip: bool,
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
    ) -> Result<Self> {
        let check_rip = settings.session.iter().any(|entry| {
            entry.keyword == SessionKeyword::Check
                && entry
                    .arguments
                    .first()
                    .is_some_and(|argument| argument.is_keyword("rip"))
        });
        let logo = settings
            .session
            .iter()
            .rev()
            .find(|entry| entry.keyword == SessionKeyword::DisplayFile(DisplayFileKeyword::Logo))
            .map(|entry| {
                entry
                    .arguments
                    .iter()
                    .map(|token| token.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            });
        let languages =
            LanguageDefinitions::parse(config).map_err(|error| crate::diagnostic_error(&error))?;
        let language = if let Some(default) = languages.default_language() {
            let directory = settings
                .system
                .paths
                .iter()
                .rev()
                .find_map(|(kind, path)| (*kind == SystemPath::Language).then_some(path.as_str()))
                .unwrap_or("Lang");
            let base = if directory.is_empty() || default.name.contains(['\\', '/', ':']) {
                default.name.clone()
            } else if directory.ends_with(['\\', '/', ':']) {
                format!("{directory}{}", default.name)
            } else {
                format!("{directory}\\{}", default.name)
            };
            let resolver = paths.clone();
            match tokio::task::spawn_blocking(move || load_language(&resolver, &base)).await? {
                Ok(language) => Some(language),
                Err(error) => {
                    tracing::warn!(language = %default.name, %error, "using built-in login prompt");
                    None
                }
            }
        } else {
            None
        };
        let access = match AccessDefinitions::parse(config) {
            Ok(definitions) => definitions.evaluator(),
            Err(error) => {
                let error = crate::diagnostic_error(&error);
                tracing::warn!(%error, "configured access classes are unavailable at login");
                AccessEvaluator::default()
            }
        };
        Ok(Self {
            paths,
            logo,
            language,
            access,
            check_rip,
        })
    }

    pub(crate) async fn show_logo<R, W>(
        &self,
        keys: &mut KeyReader<R>,
        writer: &mut W,
        caps: &Capabilities,
        charset: OutputCharset,
    ) -> Result<bool>
    where
        R: AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send,
    {
        let Some(name) = &self.logo else {
            return Ok(false);
        };
        let rip = caps.rip.is_some();
        let mode = caps.video_mode();
        let encoder = TerminalEncoder::new(mode, charset).with_colour(caps.colour_depth, false);
        let mut host = LoginHost {
            paths: &self.paths,
            keys,
            writer,
            variant: Variant {
                mode,
                rip,
                language: self.language.as_ref().map(DefaultLanguage::tag),
            },
        };
        let document = match host.source(name).await? {
            Source::File(path, format) => files::read(path, format).await?,
            Source::Mex(script) => {
                tracing::warn!(%script, "MEX is not available before login");
                return Ok(false);
            }
        };
        let profile = Profile {
            access: &self.access,
            caller: &AccessContext {
                privilege: 0,
                real_privilege: 0,
                keys: 0,
                name: String::new(),
                alias: String::new(),
            },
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

    pub(crate) fn prompt(&self, caps: &Capabilities, charset: OutputCharset) -> Result<Vec<u8>> {
        let Some(language) = &self.language else {
            return Ok(b"Press any key to disconnect.".to_vec());
        };
        let localized = Languages {
            default: language.borrow(),
            selected: None,
        };
        let template = localized.get(StringId::PressEnter, caps.rip.is_some())?;
        let encoder =
            TerminalEncoder::new(caps.video_mode(), charset).with_colour(caps.colour_depth, false);
        let rendered = language::render(template, &[], &mut AvatarTranslator::new(encoder))?;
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
    keys: &'a mut KeyReader<R>,
    writer: &'a mut W,
    variant: Variant<'a>,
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
            Source::File(path, format) => files::read(path, format).await,
            Source::Mex(_) => Err(io::Error::other("MEX is not available before login")),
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
}
