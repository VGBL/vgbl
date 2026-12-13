use crate::boot::{BootCandidate, LaunchTarget};

/// Platform checks and handoff for an executable that runs in place.
pub trait Launch {
    fn application(&self) -> Option<BootCandidate<'_>>;
    fn can_launch(&self, target: LaunchTarget) -> bool;

    /// # Safety
    /// The target must have passed image and platform validation and remain unchanged.
    /// The caller must quiesce any bootloader peripherals that could affect the application.
    unsafe fn launch(&mut self, target: LaunchTarget) -> !;
}

pub fn valid_cortex_m_vectors(
    image: &BootCandidate<'_>,
    target: LaunchTarget,
    sram: core::ops::Range<u32>,
    alignment: u32,
) -> bool {
    let start = target.vector_table;
    if start < image.address
        || alignment == 0
        || !start.is_multiple_of(alignment)
        || target.end.saturating_sub(start) < 8
        || (target.end - image.address) as usize > image.bytes.len()
        || target.entry & 1 == 0
        || !(start..target.end).contains(&(target.entry & !1))
    {
        return false;
    }

    let offset = (start - image.address) as usize;
    let vectors = &image.bytes[offset..offset + 8];
    let stack = u32::from_le_bytes(vectors[..4].try_into().unwrap());
    let reset = u32::from_le_bytes(vectors[4..].try_into().unwrap());
    stack > sram.start && stack <= sram.end && stack.is_multiple_of(8) && reset == target.entry
}
