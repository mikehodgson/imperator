use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use clap::Args;
use max_mex::{Program, compiler};

#[derive(Debug, Args)]
pub(crate) struct Options {
    /// Source file (.mex is assumed for an extensionless filename).
    #[arg(required_unless_present = "disasm", conflicts_with = "disasm")]
    source: Option<PathBuf>,
    /// List an existing VM image.
    #[arg(long, value_name = "IMAGE")]
    disasm: Option<PathBuf>,
    /// Explicit source/include tree; defaults to the source file's directory.
    #[arg(long, requires = "source")]
    root: Option<PathBuf>,
    /// Destination; defaults to the source with a .vm extension.
    #[arg(short, long, requires = "source", conflicts_with = "quads")]
    output: Option<PathBuf>,
    /// List generated quads instead of writing a VM file.
    #[arg(short = 'q', long, requires = "source")]
    quads: bool,
    /// Show encoded operands in a listing instead of symbolic global operands.
    #[arg(short, long)]
    addresses: bool,
    /// Runtime heap size in bytes.
    #[arg(long, default_value_t = compiler::Options::default().heap_size, requires = "source")]
    heap_size: u32,
    /// Runtime stack size in bytes.
    #[arg(short, long, default_value_t = compiler::Options::default().stack_size, requires = "source")]
    stack_size: u32,
}

pub(crate) fn run(options: &Options) -> Result<()> {
    if let Some(path) = &options.disasm {
        let image = read_image(path)?;
        return listing(&image, options.addresses)
            .with_context(|| format!("load {}", path.display()));
    }
    if options.addresses && !options.quads {
        bail!("--addresses requires --quads or --disasm");
    }
    let source = options
        .source
        .as_deref()
        .context("missing MEX source filename")?;
    let source = if source.extension().is_none() {
        source.with_extension("mex")
    } else {
        source.to_owned()
    };
    let source = source
        .canonicalize()
        .with_context(|| format!("locate {}", source.display()))?;
    let root = options
        .root
        .as_deref()
        .or_else(|| source.parent())
        .context("missing MEX source directory")?;
    let image = compiler::compile(
        &source,
        root,
        compiler::Options {
            heap_size: options.heap_size,
            stack_size: options.stack_size,
        },
    )?;
    if options.quads {
        return listing(&image, options.addresses);
    }
    let default_output = source.with_extension("vm");
    let output = options.output.as_deref().unwrap_or(&default_output);
    write_image(output, &source, &image)
}

fn read_image(path: &Path) -> Result<Vec<u8>> {
    const MAX_IMAGE: u64 = 16 * 1024 * 1024;
    let mut image = Vec::new();
    File::open(path)
        .with_context(|| format!("open {}", path.display()))?
        .take(MAX_IMAGE + 1)
        .read_to_end(&mut image)?;
    if image.len() as u64 > MAX_IMAGE {
        bail!("MEX image {} exceeds 16 MiB", path.display());
    }
    Ok(image)
}

fn listing(image: &[u8], addresses: bool) -> Result<()> {
    let program = Program::parse(image)?;
    let mut text = String::new();
    if addresses {
        program.disassemble_addresses(&mut text)?;
    } else {
        program.disassemble(&mut text)?;
    }
    std::io::stdout().lock().write_all(text.as_bytes())?;
    Ok(())
}

fn write_image(output: &Path, source: &Path, image: &[u8]) -> Result<()> {
    match output.canonicalize() {
        Ok(path) if path == source => bail!("MEX output must not overwrite the source"),
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).with_context(|| format!("locate {}", output.display())),
    }
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut staged = tempfile::NamedTempFile::new_in(parent)
        .with_context(|| format!("create temporary MEX image in {}", parent.display()))?;
    staged.write_all(image)?;
    staged
        .persist(output)
        .with_context(|| format!("write {}", output.display()))?;
    Ok(())
}
