//! MEX scripting: the `.VM` loader and interpreter compatible with Maximus v3, and the MEX
//! compiler.

mod image;
mod vm;

pub use image::{Error, Program};
pub use vm::{Vm, VmError};
