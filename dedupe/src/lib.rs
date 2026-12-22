//! Files of identical bytes under a data root merged into one inode under several names. Paths, owner, group
//! and read bits stay; the shared inode carries no write bit, so a rewrite in place fails instead of reaching
//! the other names, while a replacement by rename and a deletion work as before.

pub mod index;
pub mod merge;
pub mod pass;
pub mod policy;
pub mod read;
pub mod settings;
pub mod survey;
