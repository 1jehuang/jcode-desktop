//! Platform layer for Jcode Desktop.
//!
//! Every raw OS call that needs `unsafe` belongs here (or in `jcode-sys`,
//! re-exported below), behind a safe function whose `// SAFETY:` comment
//! explains why callers cannot misuse it. Other crates deny `unsafe_code`.
#![deny(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]

pub use jcode_sys::*;

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;
