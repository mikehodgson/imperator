//! Original, self-contained MEX grammar fixtures.

use std::{
    error::Error,
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use max_mex::compiler::{
    parse,
    syntax::{BinaryOp, DeclKind, ExprKind, Item, StmtKind, TypeKind, Width},
};

type TestResult = Result<(), Box<dyn Error>>;

struct Fixture {
    dir: PathBuf,
}

impl Fixture {
    fn new() -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let target = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target");
        fs::create_dir_all(&target)?;
        loop {
            let dir = target.join(format!(
                "mex-parser-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&dir) {
                Ok(()) => return Ok(Self { dir }),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
    }

    fn write(&self, path: impl AsRef<Path>, text: impl AsRef<[u8]>) -> io::Result<PathBuf> {
        let path = self.dir.join(path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&path, text)?;
        Ok(path)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn declarations_control_flow_and_literals() -> TestResult {
    let fixture = Fixture::new()?;
    let source = fixture.write(
        "original.mex",
        b"STRUCT Sample { signed char: marker; array[1..3] of string: names; };
long combine(ref struct Sample: sample, unsigned long: value, ...);
int main() {
  int: first := 2, second;
  second := first := 1 or 2 and 3;
  note(\"a\\x82\" // joined even across a comment
       \"c\", '\\n', 1L, 0x10000, ''');
  for (; second > 1; second := second - 1) if (first) goto done;
  do ; while (second);
  done: return (int) sizeof(struct Sample);
}",
    )?;
    let unit = parse(&source, &fixture.dir)?;
    let [
        Item::Decl(record),
        Item::Function(prototype),
        Item::Function(main),
    ] = &unit.items[..]
    else {
        panic!("unexpected file structure");
    };
    assert!(matches!(
        &record.kind,
        DeclKind::Struct { name, fields } if name.text == "Sample" && fields.len() == 2
    ));
    assert!(prototype.variadic && prototype.body.is_none() && prototype.params[0].by_ref);
    assert!(matches!(
        prototype.params[1].ty.kind,
        TypeKind::Integer {
            width: Width::Long,
            signed: false
        }
    ));
    let body = main.body.as_ref().ok_or("missing main body")?;
    assert!(matches!(
        &body.declarations[0].kind, DeclKind::Variables { variables, .. }
        if variables[0].initializer.is_some() && variables[1].initializer.is_none()
    ));
    let StmtKind::Expr(assignment) = &body.statements[0].kind else {
        panic!("missing assignment")
    };
    let ExprKind::Assign { value, .. } = &assignment.kind else {
        panic!("missing outer assignment")
    };
    let ExprKind::Assign { value, .. } = &value.kind else {
        panic!("assignment should associate to the right")
    };
    assert!(
        matches!(&value.kind, ExprKind::Binary { op: BinaryOp::And, left, .. }
        if matches!(left.kind, ExprKind::Binary { op: BinaryOp::Or, .. }))
    );
    let StmtKind::Expr(call) = &body.statements[1].kind else {
        panic!("missing call")
    };
    let ExprKind::Call { args, .. } = &call.kind else {
        panic!("missing call arguments")
    };
    assert!(matches!(&args[0].kind, ExprKind::String(bytes) if bytes == b"a\x82c"));
    assert!(matches!(
        args[1].kind,
        ExprKind::Integer {
            value: 10,
            width: Width::Char
        }
    ));
    assert!(matches!(
        args[2].kind,
        ExprKind::Integer {
            value: 1,
            width: Width::Long
        }
    ));
    assert!(matches!(
        args[3].kind,
        ExprKind::Integer {
            value: 65536,
            width: Width::Long
        }
    ));
    assert!(matches!(
        args[4].kind,
        ExprKind::Integer {
            value: 39,
            width: Width::Char
        }
    ));
    assert!(
        matches!(&body.statements[2].kind, StmtKind::For { init: None, body, .. }
        if matches!(&body.kind, StmtKind::If { then_branch, .. } if matches!(then_branch.kind, StmtKind::Goto(_))))
    );
    assert!(matches!(body.statements[3].kind, StmtKind::DoWhile { .. }));
    assert!(
        matches!(&body.statements[4].kind, StmtKind::Label(_, target)
        if matches!(&target.kind, StmtKind::Return(Some(value))
            if matches!(&value.kind, ExprKind::Cast { value, .. } if matches!(value.kind, ExprKind::SizeOf(_)))))
    );
    Ok(())
}

#[test]
fn included_and_expanded_tokens_keep_locations() -> TestResult {
    let fixture = Fixture::new()?;
    let header = fixture.write(
        Path::new("headers").join("Shared.mh"),
        "#ifdef OFF\n\
         #include \"does-not-exist.mh\"\n\
         #elifdef ON\n\
         #include <RootOnly.mh>\n\
         #define PICK emit(\"https://example.test\") // not part of replacement\n\
         int: included;\n\
         #else\n\
         #error unexpected branch\n\
         #endif\n",
    )?;
    fixture.write("rootonly.mh", "#define FOUND_ROOT\n")?;
    let source = fixture.write(
        Path::new("scripts").join("original.mex"),
        "#define ON\n\
         #include <..\\HEADERS/sHARED.mh>\n\
         #undef ON\n\
         #ifndef ON\n\
         #ifdef FOUND_ROOT\n\
         void main() {\n  PICK;\n}\n\
         #endif\n\
         #endif\n",
    )?;
    let unit = parse(&source, &fixture.dir)?;
    let [Item::Decl(decl), Item::Function(main)] = &unit.items[..] else {
        panic!("missing included declaration or main")
    };
    assert_eq!(decl.span.path.as_ref(), header.canonicalize()?);
    assert_eq!((decl.span.line, decl.span.column), (6, 1));
    let call = &main.body.as_ref().ok_or("missing main body")?.statements[0];
    assert_eq!(call.span.path.as_ref(), source.canonicalize()?);
    assert_eq!((call.span.line, call.span.column), (7, 3));
    assert!(matches!(&call.kind, StmtKind::Expr(expr) if
        matches!(&expr.kind, ExprKind::Call { callee, args }
            if callee.text == "emit" && args[0].span == call.span)));
    Ok(())
}

#[test]
fn included_syntax_error_has_file_line_and_column() -> TestResult {
    let fixture = Fixture::new()?;
    let source = fixture.write("original.mex", "#include \"bad.mh\"\n")?;
    let bad = fixture.write("bad.mh", "int: valid;\r\nint: ;\r\n")?;
    let error = parse(&source, &fixture.dir)
        .err()
        .ok_or("invalid file parsed")?;
    assert_eq!(error.span.path.as_ref(), bad.canonicalize()?);
    assert_eq!((error.span.line, error.span.column), (2, 6));
    assert!(error.to_string().contains(":2:6: expected a name"));
    Ok(())
}

#[test]
fn rejects_include_escape_cycles_and_unbounded_expression_spines() -> TestResult {
    let fixture = Fixture::new()?;
    let root = fixture.dir.join("system");
    fixture.write("outside.mh", "int: forbidden;\n")?;
    let source = fixture.write(root.join("original.mex"), "#include \"../outside.mh\"\n")?;
    let error = parse(&source, &root)
        .err()
        .ok_or("escaped the system root")?;
    assert!(error.message.contains("escapes the system root"));
    assert_eq!(error.span.line, 1);
    fixture.write(&source, "#include \"original.mex\"\n")?;
    let error = parse(&source, &root)
        .err()
        .ok_or("cyclic include was accepted")?;
    assert!(error.message.contains("cyclic include"));
    fixture.write(
        &source,
        format!("int main() {{ return {}1; }}\n", "1 + ".repeat(128)),
    )?;
    let error = parse(&source, &root)
        .err()
        .ok_or("unbounded expression spine")?;
    assert!(error.message.contains("nesting limit"));
    Ok(())
}

#[test]
fn limits_expanded_macro_bytes_even_when_token_count_is_small() -> TestResult {
    let fixture = Fixture::new()?;
    let source = fixture.write(
        "original.mex",
        format!(
            "#define BLOB \"{}\"\nstring: value := {};\n",
            "x".repeat(100_000),
            "BLOB ".repeat(45)
        ),
    )?;
    let error = parse(&source, &fixture.dir)
        .err()
        .ok_or("unbounded macro expansion")?;
    assert_eq!(error.span.line, 2);
    assert!(error.message.contains("macro expansion byte limit"));
    Ok(())
}

#[cfg(unix)]
#[test]
fn rejects_symlink_escape() -> TestResult {
    let fixture = Fixture::new()?;
    let root = fixture.dir.join("system");
    let source = fixture.write(root.join("original.mex"), "#include \"outside.mh\"\n")?;
    let outside = fixture.write("outside.mh", "int: forbidden;\n")?;
    std::os::unix::fs::symlink(outside, root.join("outside.mh"))?;
    let error = parse(&source, &root)
        .err()
        .ok_or("followed a symlink out of the system root")?;
    assert!(error.message.contains("escapes the system root"));
    Ok(())
}
