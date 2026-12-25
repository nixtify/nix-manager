//! Looks before the build whether something is in the way, so that nobody waits an hour for a system that cannot be kept.

use serde::{Deserialize, Serialize};

/// Something that can be right in spite of how it looks, so somebody has to say whether to go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Doubt {
    /// Files that Git does not know, and that the configuration needs.
    Files,
    /// Room on the disk.
    Disk,
    /// Room for what the computer needs to start.
    Boot,
    /// A server that should have the packages does not answer, so all of them would be built here.
    Cache,
}
