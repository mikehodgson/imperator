use std::{error::Error, fs, path::PathBuf};

use super::{check, ir};
use crate::compiler::parse;

fn cases() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/compiler/semantic/cases")
}

fn lower(name: &str) -> super::Result<ir::Module> {
    let root = cases();
    check(&parse(&root.join(name), &root)?)
}

#[test]
fn packs_struct_members_and_array_stride_with_reference_parameters() -> Result<(), Box<dyn Error>> {
    let module = lower("layout.mex")?;
    assert_eq!(module.globals[0].size, 45);
    let change = &module.functions[0];
    assert_eq!((change.locals, change.args), (7, 18));
    let ir::Stmt::Store { place, value } = &change.body[0] else {
        return Err("expected reference parameter store".into());
    };
    let ir::PlaceKind::Field { base, offset: 1 } = &place.kind else {
        return Err("expected packed field offset 1".into());
    };
    let ir::PlaceKind::Index {
        base,
        lower: 4,
        stride: 15,
        ..
    } = &base.kind
    else {
        return Err("expected open array lower bound 4 and stride 15".into());
    };
    assert!(matches!(
        base.kind,
        ir::PlaceKind::Frame {
            offset: 14,
            indirect: true
        }
    ));
    assert!(matches!(&value.kind, ir::ExprKind::Load(place)
            if matches!(place.kind, ir::PlaceKind::Frame { offset: 20, indirect: true })));
    let inspect = &module.functions[3];
    let [
        ir::Stmt::Return(Some(ir::Expr {
            kind: ir::ExprKind::Variadic(calls),
            ty: ir::Ty::WORD,
            ..
        })),
    ] = inspect.body.as_slice()
    else {
        return Err("expected a value-returning ellipsis call".into());
    };
    assert!(
        matches!(calls.as_slice(), [(name, ir::Arg::Ref(_))] if name == "__visitSTRUCT_RECORD")
    );
    Ok(())
}

#[test]
fn preserves_literal_dispatch_promotion_and_eager_logic() -> Result<(), Box<dyn Error>> {
    let module = lower("numeric.mex")?;
    let main = &module.functions[1];
    let [
        ir::Stmt::Store { value, .. },
        ir::Stmt::Eval(ir::Expr {
            kind: ir::ExprKind::Variadic(printed),
            ..
        }),
        ir::Stmt::Return(None),
    ] = main.body.as_slice()
    else {
        return Err("expected an eager assignment followed by print and bare void return".into());
    };
    assert!(
        matches!(&value.kind, ir::ExprKind::Binary { op: ir::Binary::And, right, .. }
        if matches!(&right.kind, ir::ExprKind::Call { name, .. } if name == "bump"))
    );
    assert_eq!(
        printed
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        [
            "__printCHAR",
            "__printINT",
            "__printUNSIGNED_INT",
            "__printLONG",
            "__printLONG",
            "__printUNSIGNED_LONG",
            "__printLONG",
            "__printINT",
        ]
    );
    assert!(matches!(
        &printed[4].1,
        ir::Arg::Value(ir::Expr {
            kind: ir::ExprKind::Number(0xffff_8000),
            ..
        })
    ));
    assert!(matches!(
        &printed[5].1,
        ir::Arg::Value(ir::Expr { kind: ir::ExprKind::Binary { right, .. }, .. })
            if matches!(right.kind, ir::ExprKind::Convert(_))
    ));
    assert!(matches!(
        &printed[6].1,
        ir::Arg::Value(ir::Expr {
            kind: ir::ExprKind::Cast(_),
            ..
        })
    ));
    assert!(matches!(
        &printed[7].1,
        ir::Arg::Value(ir::Expr {
            kind: ir::ExprKind::Assign { .. },
            ..
        })
    ));
    Ok(())
}

#[test]
fn resolves_forward_jump_out_of_block_without_capturing_sibling_label() -> Result<(), Box<dyn Error>>
{
    let module = lower("flow.mex")?;
    let [
        ir::Stmt::Jump(go),
        ir::Stmt::Label(inner),
        ir::Stmt::Label(outer),
        ir::Stmt::Return(None),
    ] = module.functions[0].body.as_slice()
    else {
        return Err("unexpected goto lowering".into());
    };
    assert_ne!(go, inner);
    assert_eq!(go, outer);
    Ok(())
}

#[test]
fn rejects_invalid_types_names_and_control_flow_at_the_source_location() {
    for (name, line, column, description) in [
        ("bad-conversion.mex", 3, 10, "cannot convert string to int"),
        ("bad-reference.mex", 3, 10, "assignable"),
        ("bad-prototype.mex", 2, 6, "does not match its prototype"),
        ("bad-bound.mex", 1, 1, "must have an upper bound"),
        ("bad-field.mex", 7, 16, "has no field"),
        ("bad-goto.mex", 2, 8, "undefined label"),
        ("bad-call.mex", 2, 3, "without a declaration"),
        ("bad-return.mex", 2, 3, "must return a value"),
    ] {
        let Err(diagnostic) = lower(name) else {
            panic!("{name} unexpectedly passed checking");
        };
        assert!(diagnostic.span.path.ends_with(name), "{diagnostic}");
        assert_eq!(
            (diagnostic.span.line, diagnostic.span.column),
            (line, column),
            "{diagnostic}"
        );
        assert!(diagnostic.message.contains(description), "{diagnostic}");
    }
}

#[test]
#[ignore = "requires a local Maximus source tree in IMP_V3_MEX_SOURCE"]
fn checks_all_shipped_scripts_and_main_header() -> Result<(), Box<dyn Error>> {
    let root = std::env::var_os("IMP_V3_MEX_SOURCE")
        .map(PathBuf::from)
        .ok_or("set IMP_V3_MEX_SOURCE to the Maximus source root containing m and lang")?;
    let scripts = root.join("m");
    let mut files = fs::read_dir(&scripts)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()?;
    files.retain(|path| {
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mex"))
    });
    assert_eq!(
        files.len(),
        25,
        "expected the complete Maximus script corpus"
    );
    files.push(scripts.join("max.mh"));
    files.sort();
    let failures = files
        .into_iter()
        .filter_map(|path| {
            parse(&path, &root)
                .and_then(|unit| check(&unit))
                .err()
                .map(|error| format!("{}: {error}", path.display()))
        })
        .collect::<Vec<_>>();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}
