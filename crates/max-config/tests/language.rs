//! Tests for `language.ctl` and the MAID language compiler.

use std::collections::BTreeMap;
use std::error::Error;
use std::path::{Path, PathBuf};

use max_config::{
    LanguageDefinitions, LtfFile, MadFile, MaidPlatform, Severity, SystemConfig, expand_rle,
};
use max_paths::SysPath;

type TestResult = Result<(), Box<dyn Error>>;

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/v3/system")
}

fn english() -> Result<MadFile, Box<dyn Error>> {
    let resolver = SysPath::new(fixture_root())?;
    Ok(MadFile::load(
        "lang\\english.mad",
        &resolver,
        MaidPlatform::Nt,
    )?)
}

fn compile_text(text: &str, platform: MaidPlatform) -> Result<MadFile, Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    std::fs::write(directory.path().join("test.mad"), text)?;
    let resolver = SysPath::new(directory.path())?;
    Ok(MadFile::load("test.mad", &resolver, platform)?)
}

/// Parses `#define NAME s_ret(0xN)` and `#define NAME 0xN` lines from a MAID header.
fn header_defines(text: &str) -> BTreeMap<String, u32> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            (words.next()? == "#define").then_some(())?;
            let name = words.next()?.to_owned();
            let value = words.next()?;
            let value = value
                .strip_prefix("s_ret(")
                .and_then(|value| value.strip_suffix(')'))
                .unwrap_or(value);
            let number = match value.strip_prefix("0x") {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => value.parse().ok()?,
            };
            Some((name, number))
        })
        .collect()
}

#[test]
fn reads_the_shipped_language_list() -> TestResult {
    let (config, _) = SystemConfig::load(fixture_root().join("language.ctl"))?;
    let languages = LanguageDefinitions::parse(&config)?;
    assert_eq!(languages.diagnostics, Vec::new());
    let names: Vec<_> = languages
        .languages
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(names, ["English"]);
    assert_eq!(
        languages
            .default_language()
            .map(|entry| entry.name.as_str()),
        Some("English")
    );
    Ok(())
}

#[test]
fn warns_about_more_than_eight_languages() -> TestResult {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("language.ctl");
    let entries: Vec<String> = (0..9)
        .map(|index| format!("    Language lang{index}"))
        .collect();
    let text = format!(
        "Language Section\n{}\nEnd Language Section\n",
        entries.join("\n")
    );
    std::fs::write(&path, text)?;
    let (config, _) = SystemConfig::load(&path)?;
    let languages = LanguageDefinitions::parse(&config)?;
    assert_eq!(languages.languages.len(), 9);
    assert_eq!(languages.diagnostics.len(), 1);
    assert_eq!(languages.diagnostics[0].severity, Severity::Warning);
    Ok(())
}

#[test]
fn numbers_strings_like_the_shipped_lth_header() -> TestResult {
    let mad = english()?;
    let expected = header_defines(&std::fs::read_to_string(
        fixture_root().join("Lang/english.lth"),
    )?);
    let mut actual = BTreeMap::new();
    for (index, heap) in mad.table.heaps.iter().enumerate() {
        if mad.user_heaps[index] {
            continue;
        }
        let number = u32::from(heap.first_number);
        actual.insert(format!("hunk_{}", heap.name), number);
        actual.insert(format!("n_hunk_{}", heap.name), number);
    }
    for symbol in mad.symbols.iter().filter(|symbol| !symbol.user_heap) {
        actual.insert(symbol.name.clone(), u32::from(symbol.number));
        if symbol.numeric {
            actual.insert(format!("n_{}", symbol.name), u32::from(symbol.number));
        }
    }
    actual.insert("n_lang_ptrs".to_owned(), u32::from(mad.file_pointers));
    assert_eq!(actual, expected);
    assert_eq!(mad.file_pointers, 1334);
    Ok(())
}

#[test]
fn exports_mex_strings_like_the_shipped_mh_header() -> TestResult {
    let mad = english()?;
    let text = std::fs::read_to_string(fixture_root().join("Lang/english.mh"))?;
    let expected: Vec<String> = text
        .lines()
        .filter(|line| line.starts_with("#define str_"))
        .map(str::to_owned)
        .collect();
    let actual: Vec<String> = mad
        .symbols
        .iter()
        .filter(|symbol| symbol.mex)
        .map(|symbol| {
            if symbol.user_heap {
                let heap = &mad.table.heaps[symbol.heap].name;
                format!(
                    "#define str_{} hstr(lh_{heap}, {})",
                    symbol.name,
                    symbol.number % 256
                )
            } else {
                format!("#define str_{} lstr({})", symbol.name, symbol.number)
            }
        })
        .collect();
    assert_eq!(actual, expected);
    assert!(mad.user_pointers > 0);
    Ok(())
}

#[test]
fn compiles_defines_escapes_alternates_and_platform_lines() -> TestResult {
    let mad = compile_text(
        concat!(
            "#define YELLOW \\x16\\x01\\x0e\n",
            "ignored = \"before any heap\";\n",
            ":first\n",
            "plain = YELLOW \"Hi\\r\\n\" YELLOW;\n",
            "@RIP plain = \"rip\";\n",
            "dots# = \"......\";\n",
            "runs = \"......\";\n",
            "count$ = \"5\";\n",
            "@DOS dos_only = \"dos\";\n",
            "@NT nt_only = \"nt\";\n",
            "wrapped = \"one\"\n",
            "    \"two\";\n",
            "@RIP wrapped = \"rip2\";\n",
            "@MEX exported = \"x\";\n",
            "=userheap\n",
            "user = \"u\";\n",
        ),
        MaidPlatform::Nt,
    )?;
    let names: Vec<_> = mad
        .symbols
        .iter()
        .map(|symbol| symbol.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "plain", "dots", "runs", "count", "nt_only", "wrapped", "exported", "user"
        ]
    );
    let heap = &mad.table.heaps[0];
    assert_eq!(heap.strings[0], b"\x16\x01\x0eHi\r\n\x16\x01\x0e");
    assert_eq!(heap.strings[1], b"......");
    assert_eq!(heap.strings[2], b"\x19.\x06");
    assert_eq!(expand_rle(&heap.strings[2]), b"......");
    assert_eq!(heap.strings[5], b"onetwo");
    assert_eq!(
        heap.alternates,
        [
            b"rip".to_vec(),
            b"......".to_vec(),
            b"\x19.\x06".to_vec(),
            b"5".to_vec(),
            b"nt".to_vec(),
            b"rip2".to_vec(),
        ]
    );
    assert!(mad.symbol("count").is_some_and(|symbol| symbol.numeric));
    assert!(mad.symbol("dots").is_some_and(|symbol| symbol.no_rle));
    assert!(mad.symbol("exported").is_some_and(|symbol| symbol.mex));
    let user = mad.symbol("user").ok_or("user symbol")?;
    assert_eq!(user.number, 256);
    assert!(user.mex && user.user_heap);
    assert_eq!((mad.file_pointers, mad.user_pointers), (7, 1));
    assert_eq!(mad.table.language, "test");

    let dos = compile_text(
        "@DOS a = \"d\";\n@NT b = \"n\";\n:h\n@DOS c = \"d\";\n",
        MaidPlatform::Dos,
    )?;
    assert_eq!(dos.symbols.len(), 1);
    Ok(())
}

#[test]
fn rejects_undefined_symbols_and_escaping_includes() {
    assert!(compile_text(":h\nx = MISSING;\n", MaidPlatform::Nt).is_err());
    assert!(compile_text("#include \"../outside.mi\"\n", MaidPlatform::Nt).is_err());
}

#[test]
fn shipped_ltf_matches_the_mad_compile() -> TestResult {
    let resolver = SysPath::new(fixture_root())?;
    let ltf = LtfFile::load(&resolver.resolve_existing("lang\\english.ltf")?)?;
    let mad = english()?;
    assert_eq!(ltf.summary.file_pointers, mad.file_pointers);
    assert_eq!(ltf.summary.user_pointers, mad.user_pointers);
    assert_eq!(ltf.table.heaps.len(), 17);
    for (from_ltf, from_mad) in ltf.table.heaps.iter().zip(&mad.table.heaps) {
        assert_eq!(from_ltf, from_mad, "heap {}", from_mad.name);
    }
    assert_eq!(ltf.table, mad.table);

    let symbol = mad.symbol("left_x").ok_or("left_x")?;
    assert_eq!(
        ltf.table.string(symbol.number),
        mad.table.string(symbol.number)
    );
    assert!(
        ltf.table
            .heaps
            .iter()
            .flat_map(|heap| &heap.strings)
            .any(|string| string.iter().any(|&byte| byte >= 0x80)),
        "CP437 high bytes survive"
    );
    Ok(())
}
