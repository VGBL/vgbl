#![cfg_attr(not(test), no_std)]

pub mod boot;
mod bootloader;
pub mod diagnostics;
pub mod hal;
mod hooks;
pub mod policy;

pub use bootloader::{BootReason, BootState, Bootloader};
pub use hooks::Hooks;

pub mod segment {
    mod encode;
    mod entry;
    mod parse;

    pub use encode::{EncodeError, Encoded, HeaderWriter};
    pub use entry::{
        CRITICAL, ChecksumAlgorithm, ChecksumEntry, Entry, EntryKind, HashAlgorithm, HashEntry,
        LoadEntry, LoadFlags, Version,
    };
    pub use parse::{Entries, FOOTER_MAGIC, FORMAT_MAJOR, FORMAT_MINOR, Header, MAGIC, ParseError};

    /// The fixed header copyup reads until it moves to [`Header`]
    mod copyup_header;

    pub use copyup_header::CopyupHeader;
}

pub mod validation {
    mod image;
    mod validation_triggers;
    pub use image::{ImageValidator, ValidationError};

    pub use validation_triggers::ValidationTriggers;
}
