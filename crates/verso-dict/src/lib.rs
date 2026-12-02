//! Verso's StarDict index: the on-disk hash index the app looks words up in,
//! the `.ifo` metadata it is built from, and prebuilt indexes that
//! dictionary packs ship. One crate, so the pack builder writes exactly what
//! the app reads.
mod index;
mod stardict;

#[cfg(feature = "build")]
pub mod build;

pub use index::{INDEX_FORMAT, Index, adopt, build_prebuilt, fold, query_fits, remove_cache};
pub use stardict::{Info, basename, companion, is_gzip, sibling};
