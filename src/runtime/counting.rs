//! The import of a module made to count what it allocates
//! ([`crate::counts`]).

use anyhow::{Result, anyhow};
use greent_wasmtime::wasmtime::Linker;

pub(super) fn link<T: 'static>(linker: &mut Linker<T>) -> Result<()> {
    linker
        .func_wrap(crate::counts::MODULE, "add", crate::counts::add)
        .map(|_| ())
        .map_err(|e| anyhow!("{e}"))
}
