use crate::image::{MAGIC, Program, QUAD_SIZE};

use super::{Diagnostic, Span};

pub(super) fn count(length: usize, span: &Span) -> Result<u32, Diagnostic> {
    u32::try_from(length)
        .map_err(|_| Diagnostic::new(span.clone(), "MEX image count exceeds 32 bits"))
}

fn put(image: &mut Vec<u8>, number: u32) {
    image.extend(number.to_le_bytes());
}

fn symbol(image: &mut Vec<u8>, name: &str, span: &Span) -> Result<(), Diagnostic> {
    if name.len() >= 32 || !name.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(Diagnostic::new(
            span.clone(),
            format!("invalid MEX image symbol {name:?}"),
        ));
    }
    image.extend_from_slice(name.as_bytes());
    image.resize(image.len() + (32 - name.len()), 0);
    Ok(())
}

pub(super) fn encode(program: &Program, span: &Span) -> Result<Vec<u8>, Diagnostic> {
    let mut image = Vec::with_capacity(48 + program.code.len() * QUAD_SIZE);
    image.extend_from_slice(MAGIC);
    for size in [
        count(program.code.len(), span)?,
        count(program.globals.len(), span)?,
        count(program.functions.len(), span)?,
        count(program.imports.len(), span)?,
        program.heap_size,
        program.stack_size,
        program.global_size,
    ] {
        put(&mut image, size);
    }
    for quad in &program.code {
        image.extend([quad.op as u8, quad.form as u8, quad.flags, 0]);
        image.extend(quad.args[0].0);
        image.extend(quad.args[1].0);
        image.extend(quad.result.0);
    }
    for global in &program.globals {
        symbol(&mut image, &global.name, span)?;
        put(&mut image, global.size);
        image.extend([u8::from(global.exported), u8::from(global.data.is_some())]);
        put(&mut image, count(global.patches.len(), span)?);
        if let Some(bytes) = &global.data {
            if count(bytes.len(), span)? != global.size {
                return Err(Diagnostic::new(
                    span.clone(),
                    "wrong MEX global initializer size",
                ));
            }
            image.extend_from_slice(bytes);
        }
        for &(ip, index) in &global.patches {
            image.extend(if index == 0 { 1_u16 } else { 2_u16 }.to_le_bytes());
            put(&mut image, count(ip, span)?);
        }
    }
    for function in &program.functions {
        symbol(&mut image, &function.name, span)?;
        put(&mut image, count(function.entry, span)?);
    }
    for import in &program.imports {
        symbol(&mut image, &import.name, span)?;
        put(&mut image, count(import.sites.len(), span)?);
        for &ip in &import.sites {
            put(&mut image, count(ip, span)?);
        }
    }
    if image.len() > 16 * 1024 * 1024 {
        return Err(Diagnostic::new(span.clone(), "MEX image exceeds 16 MiB"));
    }
    Ok(image)
}
