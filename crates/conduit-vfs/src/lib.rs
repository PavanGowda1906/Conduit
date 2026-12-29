//! Phone file system as seen from the Mac: path jail, macOS-metadata classifier, the
//! [`VfsBackend`] interface with a tunnel-backed implementation, a short-TTL directory cache and
//! bounded streaming transfers.

pub mod backend;
pub mod cache;
pub mod error;
#[cfg(any(test, feature = "test-util"))]
pub mod memory;
pub mod meta;
pub mod path;
pub mod picture;
pub mod pipeline;
pub mod settle;
pub mod transfer;
pub mod tunnel;

pub use backend::{Depth, IfExists, VfsBackend, VfsFuture};
pub use cache::CachingVfs;
pub use error::VfsError;
pub use pipeline::{AbortOnDrop, BoxFuture, Window};
pub use settle::read_file;
pub use meta::{is_macos_metadata_name, is_macos_metadata_path};
pub use transfer::{
    download_file, upload_file, StagedWrite, ActiveTransfer, RemoveOnDrop, PART_SUFFIX, TransferDirection, TransferHistory,
    TransferProgress, TransferRecord, TransferState,
};
pub use tunnel::TunnelVfsBackend;
