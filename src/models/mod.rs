//! The package's tables: tags, taggings and the tree locks.

mod tag;
mod tag_lock;
mod tagging;

pub use tag::{Tag, TagFactory};
pub use tag_lock::{TagLock, TagLockFactory};
pub use tagging::Tagging;
