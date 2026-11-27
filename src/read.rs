//! What reading a run from data needs besides the names of its keys: a
//! path that has no root starts where it was written, when the data says
//! where that is.

use std::path::PathBuf;

use serde::Deserializer;

/// The program of a CLI. A name alone is looked for where the system looks
/// for programs, and anything else is a path.
pub(crate) fn program<'de, D: Deserializer<'de>>(data: D) -> Result<PathBuf, D::Error> {
    let (program, written) = cli_support::written(data)?;
    Ok(match written {
        Some(folder) if program.contains('/') => folder.join(program),
        _ => program.into(),
    })
}

/// The folder that a program starts in.
pub(crate) fn folder<'de, D: Deserializer<'de>>(data: D) -> Result<Option<PathBuf>, D::Error> {
    cli_support::path(data).map(Some)
}
