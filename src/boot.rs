/// A board-provided flash slot containing a segment header followed by its payload.
pub struct BootCandidate<'a> {
    pub address: u32,
    pub bytes: &'a [u8],
}

/// An execute-in-place payload with an architecture-specific vector table at its start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LaunchTarget {
    pub vector_table: u32,
    pub end: u32,
    pub entry: u32,
}
