//! Reference compiler parity without redistributing compiled legacy assets.

use std::{fmt::Write as _, future::ready, io, path::Path};

use imp_config::{AccessDefinitions, SystemConfig};
use imp_core::access::AccessContext;
use imp_display::compiler::{SourceKind, compile};
use imp_display::files::{self, Document, Source, Variant};
use imp_display::interpreter::{Action, Host, Profile, Response, render};
use imp_legacy::mecca::{Decoder, Token};
use imp_paths::{PathError, SysPath};
use imp_term::harness::VirtualScreen;
use imp_term::{ColourDepth, OutputCharset, TerminalEncoder, VideoMode};
use sha2::{Digest, Sha256};

#[tokio::test]
async fn all_shipped_sources_match_lab_mecca_and_render_consistently() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3/system");
    let paths = SysPath::new(&root).unwrap();
    let built = tempfile::tempdir().unwrap();
    let mut displays = Vec::new();
    for (subdir, count, hash) in [
        (
            "Hlp",
            14,
            "092b0367437df62706f881cba68f83b343e294afb83d5540b92cf9fb73e8648f",
        ),
        (
            "Misc",
            63,
            "f83f44c41f09a70999a7d6a7f261d76e99003158ab927bd0ef1c209854541605",
        ),
        (
            "Rip",
            7,
            "a59387bc2c5049324570a4e14be2465c7ffef06086e3d05e1b2785f9b72e12df",
        ),
    ] {
        std::fs::create_dir(built.path().join(subdir)).unwrap();
        let mut sources: Vec<_> = root
            .join(subdir)
            .read_dir()
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter_map(|path| SourceKind::from_path(&path).map(|kind| (path, kind)))
            .collect();
        sources.sort_by(|(left, _), (right, _)| left.file_name().cmp(&right.file_name()));
        assert_eq!(sources.len(), count, "{subdir}");
        let mut digest = Sha256::new();
        for (file, kind) in sources {
            let name = file.file_name().unwrap().to_str().unwrap();
            let output = compile(&paths, &format!("{subdir}\\{name}"), kind).unwrap();
            for item in Decoder::new(&output) {
                let item = item.unwrap_or_else(|error| panic!("{name}: {error}"));
                assert!(
                    !matches!(item.token, Token::Unknown { .. }),
                    "{name}: {item:?}"
                );
            }
            digest.update(name.as_bytes());
            digest.update(b"\0");
            digest.update(Sha256::digest(&output));
            let mut target = Path::new(subdir).join(name);
            target.set_extension(kind.output_extension());
            std::fs::write(built.path().join(&target), &output).unwrap();
            displays.push((target, output, kind == SourceKind::Mer));
        }
        assert_eq!(hex(digest), hash, "{subdir}");
    }
    let resolver = SysPath::new(built.path()).unwrap();
    let (config, _) = SystemConfig::load(root.join("access.ctl")).unwrap();
    let access = AccessDefinitions::parse(&config).unwrap().evaluator();
    let mut screens = Vec::new();
    for (mode, level) in [
        (VideoMode::Tty, 10),
        (VideoMode::Ansi, 10),
        (VideoMode::Ansi, 100),
    ] {
        let mut digest = Sha256::new();
        for (file, bytes, rip) in &displays {
            let profile = Profile {
                access: &access,
                caller: &AccessContext {
                    privilege: level,
                    real_privilege: level,
                    keys: u32::from(level == 100),
                    name: "Ada Lovelace".into(),
                    alias: String::new(),
                },
                class_keys: &[],
                rip: *rip,
                columns: 80,
                art: files::ArtOptions::default(),
            };
            let snapshot = corpus_screen(&resolver, bytes, mode, &profile, ColourDepth::Classic16)
                .await
                .unwrap_or_else(|error| panic!("{}: {error:#}", file.display()));
            let extended = corpus_screen(&resolver, bytes, mode, &profile, ColourDepth::TrueColor)
                .await
                .unwrap_or_else(|error| panic!("{}: {error:#}", file.display()));
            assert!(snapshot == extended, "colour drift in {}", file.display());
            digest.update(Sha256::digest(snapshot));
        }
        screens.push(hex(digest));
    }
    assert_eq!(
        screens,
        [
            "51a0f6aa39eac2022b2ece73fe24876677998b0e434253b751ccf9a9156b7f7a",
            "390c454e29185867477885cc579860a634b65c250475356dd537bcf6c57497ee",
            "9eabf412fed1102644e176aa23984a0e33693785d3f9cd3b3cf66e1ec476f69f",
        ]
    );
}

fn hex(digest: Sha256) -> String {
    let mut text = String::new();
    for byte in digest.finalize() {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

struct CorpusHost<'a> {
    paths: &'a SysPath,
    variant: Variant<'a>,
    screen: VirtualScreen,
}

impl Host for CorpusHost<'_> {
    fn write(&mut self, bytes: &[u8]) -> impl Future<Output = io::Result<()>> {
        self.screen.feed(bytes);
        ready(Ok(()))
    }

    async fn load(&mut self, name: &str) -> io::Result<Document> {
        match files::resolve(self.paths, name, self.variant) {
            Ok(Source::File(path, format)) => files::read(path, format).await,
            // Some fixture links target files that are not in the distributed sources.
            Err(PathError::NotFound(_)) => {
                Ok(format!("[missing display: {name}]\r\n").into_bytes().into())
            }
            Ok(Source::Mex(_)) => Err(io::Error::other("unexpected MEX file read")),
            Err(error) => Err(io::Error::other(error)),
        }
    }

    fn action(&mut self, action: Action<'_>) -> impl Future<Output = io::Result<Response>> {
        ready(Ok(match action {
            Action::ReadChoice(argument) => b"0qQnN|"
                .iter()
                .find(|key| argument.contains(key))
                .or_else(|| argument.first())
                .map_or(Response::Abort, |&key| {
                    Response::Choice(key.to_ascii_uppercase())
                }),
            Action::Command { .. } => Response::Unsupported,
            _ => Response::Continue,
        }))
    }
}

async fn corpus_screen(
    paths: &SysPath,
    bytes: &[u8],
    mode: VideoMode,
    profile: &Profile<'_>,
    depth: ColourDepth,
) -> Result<String, imp_display::interpreter::DisplayError> {
    let mut host = CorpusHost {
        paths,
        variant: Variant {
            mode,
            rip: profile.rip,
            language: None,
        },
        screen: VirtualScreen::new(25, 80, OutputCharset::Utf8),
    };
    render(
        bytes.to_vec(),
        TerminalEncoder::new(mode, OutputCharset::Utf8).with_colour(depth, false),
        profile,
        &mut host,
    )
    .await?;
    Ok(host.screen.snapshot())
}

#[test]
fn rejects_unknown_directives_and_include_cycles_with_locations() {
    let dir = tempfile::tempdir().unwrap();
    let paths = SysPath::new(dir.path()).unwrap();
    for (input, message) in [
        (
            "first\r\n[typo]",
            "probe.mec:2: unknown MECCA directive `typo`",
        ),
        (
            "[include probe.mec]",
            "cyclic or excessively nested MECCA include",
        ),
        ("[goto absent]", "undefined MECCA label `absent`"),
    ] {
        std::fs::write(dir.path().join("probe.mec"), input).unwrap();
        let error = compile(&paths, "probe.mec", SourceKind::Mec).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
    }
}
