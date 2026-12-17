//! MEX scripting: the `.VM` loader and interpreter compatible with Maximus v3, and the MEX
//! compiler.

pub mod compiler;
mod image;
mod vm;

/// Original v4-only MEX terminal declarations for compiler and installation tools.
pub const V4_HEADER: &str = include_str!("../include/impv4.mh");

pub use image::{Error, Program};
pub use vm::{Argument, HostCall, Intrinsics, Limits, Reference, Vm, VmError};
