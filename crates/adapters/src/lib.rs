//! Culla adapters: the only crate that touches the user's files.
//!
//! The audited removal module `winfs::remove_verified` lands in M2
//! (`docs/design/file-engine.md` §9.7). Until then this crate holds no file operations; it only
//! lists folders (`scan`), reads files (`metadata`: EXIF and NEF previews), turns JPEG bytes
//! into screen previews in memory (`preview`), runs them on reader threads and decode workers
//! with prefetch and an in-memory cache (`pipeline`) and makes read-only Win32 lookups
//! (`winfs`: a folder's volume identity, the PC's UTC offset), and makes the read-only lookups
//! of a dry-run plan and preflight (`facts`). The session store (`store`, SQLite) writes only
//! its own databases and lock files, in the injected sessions folder on the internal disk.

pub mod facts;
pub mod metadata;
pub mod pipeline;
pub mod preview;
pub mod scan;
pub mod store;
pub mod winfs;

pub use culla_core::VERSION;
