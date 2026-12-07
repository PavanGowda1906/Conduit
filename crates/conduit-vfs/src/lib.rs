//! Phone file system as seen from the Mac: path jail, macOS-metadata classifier, the
//! [`VfsBackend`] interface with a tunnel-backed implementation, a short-TTL directory cache and
//! bounded streaming transfers.

pub mod backend;
pub mod cache;
pub mod error;
pub mod memory;
pub mod meta;
pub mod path;
pub mod transfer;
pub mod tunnel;

pub use backend::{VfsBackend, VfsFuture};
pub use cache::CachingVfs;
pub use error::VfsError;
pub use meta::{is_macos_metadata_name, is_macos_metadata_path};
pub use transfer::{
    download_file, upload_file, ActiveTransfer, TransferDirection, TransferHistory, TransferProgress, TransferRecord,
    TransferState,
};
pub use tunnel::TunnelVfsBackend;
