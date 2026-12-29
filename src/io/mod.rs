pub mod reader;
pub mod writer;

use crate::types::ReanimVersion;
use std::sync::Arc;

pub use reader::{
    decode, decode_console, decode_pc, decode_phone32, decode_phone64, decode_with_format,
    decode_with_version,
};
pub use writer::{encode, encode_with_format};

const POPCAP_ZLIB_MAGIC: u32 = 0xDEAD_FED4;
pub(crate) const MAX_TRACKS: usize = 1_000_000;
pub(crate) const MAX_TRANSFORMS_PER_TRACK: usize = 10_000_000;
const MAX_STRING_LENGTH: usize = 64 * 1024 * 1024;
const MAX_UNCOMPRESSED_SIZE: usize = 512 * 1024 * 1024;

/// Compiled layout, wrapper and opaque console fields retained across edits.
/// Clone this alongside the animation to preserve the original file format.
#[derive(Clone, Debug)]
pub struct ReanimFormat {
    version: ReanimVersion,
    compressed: bool,
    console: Option<Arc<ConsoleFields>>,
}

impl ReanimFormat {
    /// New console resources are raw. PC and mobile keep the PopCap zlib wrapper.
    pub fn new(version: ReanimVersion) -> Self {
        Self {
            version,
            compressed: version != ReanimVersion::Console,
            console: None,
        }
    }

    pub fn version(&self) -> ReanimVersion {
        self.version
    }

    pub fn is_compressed(&self) -> bool {
        self.compressed
    }

    pub fn with_compression(mut self, compressed: bool) -> Self {
        if self.compressed != compressed {
            self.console = None;
            self.compressed = compressed;
        }
        self
    }
}

// These words contain build-specific values in compiled console resources.
// They are never interpreted as addresses. Newly built records use zeroes.
#[derive(Debug)]
struct ConsoleFields {
    prefix: [u8; 8],
    tracks: Vec<ConsoleTrack>,
}

#[derive(Debug)]
struct ConsoleTrack {
    prefix: [u8; 8],
    transforms: Vec<[u8; 12]>,
}

#[derive(Clone, Copy)]
struct Layout {
    track_size: u32,
    transform_size: u32,
    numeric_image: bool,
    wide: bool,
}

impl Layout {
    fn for_version(version: ReanimVersion) -> Self {
        let (track_size, transform_size, numeric_image) = match version {
            ReanimVersion::PC | ReanimVersion::Console => (12, 44, false),
            ReanimVersion::Phone32 => (16, 44, true),
            ReanimVersion::Phone64 => (32, 56, true),
        };
        Self {
            track_size,
            transform_size,
            numeric_image,
            wide: version == ReanimVersion::Phone64,
        }
    }

    fn track_prefix(self) -> usize {
        self.track_size as usize - if self.wide { 8 } else { 4 }
    }
}
