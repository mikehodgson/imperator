//! Compile and inspect an original source file through the CLI.
#![allow(clippy::unwrap_used)]

use std::{fs, process::Command};

use imp_mex::{Limits, Program, Vm, compiler};

#[test]
fn compile_and_list_preserve_the_vm_and_legacy_memory_options() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("entry.mex");
    fs::write(
        &source,
        b"int: number;\nint main() { number := 42; return number; }\n",
    )
    .unwrap();
    let cli = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_imp-tools"));
        command.current_dir(dir.path()).arg("mex");
        command
    };
    let listed = cli()
        .args(["-qa", "-s4096", "--heap-size", "16384", "entry"])
        .output()
        .unwrap();
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    let text = String::from_utf8(listed.stdout).unwrap();
    assert!(text.contains("4096 stack bytes, 16384 heap bytes"));
    assert!(text.contains("[00, 00, 00, 00, 00, 00]"));
    assert!(!text.contains("number+0x"));
    assert!(!dir.path().join("entry.vm").exists());
    let compiled = cli().args(["entry", "-o", "result.vm"]).output().unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let image = fs::read(dir.path().join("result.vm")).unwrap();
    let program = Program::parse(&image).unwrap();
    assert_eq!(
        Vm::new(&program)
            .unwrap()
            .run(b"", &mut (), Limits::default())
            .unwrap(),
        42
    );
    let listed = cli().args(["--disasm", "result.vm"]).output().unwrap();
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    assert!(
        String::from_utf8(listed.stdout)
            .unwrap()
            .contains("number+0x0")
    );
}

#[test]
fn invalid_source_reports_location_without_replacing_existing_output() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("bad.mex"),
        b"int main() {\n    return missing;\n}\n",
    )
    .unwrap();
    let existing = dir.path().join("bad.vm");
    fs::write(&existing, b"existing output").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_imp-tools"))
        .current_dir(dir.path())
        .args(["mex", "bad.mex"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(
        String::from_utf8(result.stderr)
            .unwrap()
            .contains("bad.mex:2:12")
    );
    assert_eq!(fs::read(existing).unwrap(), b"existing output");
}

#[test]
fn generated_frames_keep_nested_results_and_resolve_packed_reference_fields() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("frames.mex");
    fs::write(
        &source,
        br#"
struct cell {
    int: count;
    string: text;
};
array [3..6] of struct cell: cells;
int: sequence;

int mark(int: digit) {
    sequence := sequence * 10 + digit;
    return digit;
}

int combine(int: first, int: second) {
    return first * 10 + second;
}

void change(ref struct cell: target, int: amount) {
    target.count := amount;
    target.text[4] := 'X';
}

int main(string: text) {
    int: result;
    result := combine(mark(1), mark(2));
    if (0 and mark(3))
        return -1;
    cells[3].text := text + "-";
    change(cells[3], 7);
    if (cells[3].text = "hi-X" and cells[3].count = 7 and sequence = 123)
        return result;
    return -2;
}
"#,
    )
    .unwrap();
    let image = compiler::compile(&source, dir.path(), compiler::Options::default()).unwrap();
    let program = Program::parse(&image).unwrap();
    let mut vm = Vm::new(&program).unwrap();
    assert_eq!(vm.run(b"hi", &mut (), Limits::default()).unwrap(), 12);
    assert_eq!(vm.global_string("cells", 2).unwrap(), b"hi-X");
}

#[test]
fn implicit_widening_waits_for_side_effects_but_an_explicit_cast_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("conversions.mex");
    fs::write(
        &source,
        br"
int: state;
long replace(long: next) {
    state := next;
    return next;
}
long total(long: a, long: b) {
    return a + b;
}
int main() {
    long: implicit, explicit, passed;
    state := 3;
    implicit := state + replace(7L);
    state := 3;
    explicit := (long)state + replace(7L);
    state := 3;
    passed := total(state, replace(7L));
    if (implicit = 14L and explicit = 10L and passed = 14L)
        return 42;
    return 0;
}
",
    )
    .unwrap();
    let image = compiler::compile(&source, dir.path(), compiler::Options::default()).unwrap();
    let program = Program::parse(&image).unwrap();
    assert_eq!(
        Vm::new(&program)
            .unwrap()
            .run(b"", &mut (), Limits::default())
            .unwrap(),
        42
    );
}
