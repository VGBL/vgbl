use crate::boot::{BootCandidate, LaunchTarget};
use crate::segment::{Entry, Header, ParseError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidationError {
    Header(ParseError),
    PayloadRange,
    TargetMismatch,
    UnsupportedImage,
    MissingEntryPoint,
    MissingChecksum,
    ChecksumMismatch,
}

/// Initial XIP profile for development boards. CRC checks payload integrity.
/// Signature verification, header digest verification, and load steps need a later profile.
pub struct ImageValidator;

impl ImageValidator {
    pub fn validate(
        candidate: &BootCandidate<'_>,
        expected_target: &str,
    ) -> Result<LaunchTarget, ValidationError> {
        let header = Header::parse(candidate.bytes).map_err(ValidationError::Header)?;
        let offset = header.data_offset();
        let len = header.data_len();
        let payload_end = offset
            .checked_add(len)
            .ok_or(ValidationError::PayloadRange)?;
        let payload = candidate
            .bytes
            .get(offset as usize..payload_end as usize)
            .ok_or(ValidationError::PayloadRange)?;
        let vector_table = candidate
            .address
            .checked_add(offset)
            .ok_or(ValidationError::PayloadRange)?;
        let end = candidate
            .address
            .checked_add(payload_end)
            .ok_or(ValidationError::PayloadRange)?;

        if header.signature().is_some() {
            return Err(ValidationError::UnsupportedImage);
        }

        let mut target_matches = false;
        let mut entry_point = None;
        let mut full_checksum = false;
        for entry in header.entries() {
            match entry {
                Entry::Target(target) => target_matches = target == expected_target,
                Entry::Jump(address) => entry_point = Some(address),
                Entry::Checksum(checksum) => {
                    let start = checksum.offset as usize;
                    let data = &payload[start..start + checksum.len as usize];
                    if crc32(data) != checksum.value {
                        return Err(ValidationError::ChecksumMismatch);
                    }
                    full_checksum |= checksum.offset == 0 && checksum.len == len;
                }
                Entry::Bootloader { .. }
                | Entry::Load(_)
                | Entry::TargetSpecific(_)
                | Entry::Hash(_) => {
                    return Err(ValidationError::UnsupportedImage);
                }
                _ => {}
            }
        }
        if !target_matches {
            return Err(ValidationError::TargetMismatch);
        }
        let entry = entry_point.ok_or(ValidationError::MissingEntryPoint)?;
        if !full_checksum {
            return Err(ValidationError::MissingChecksum);
        }
        Ok(LaunchTarget {
            vector_table,
            end,
            entry,
        })
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = 0u32.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}
