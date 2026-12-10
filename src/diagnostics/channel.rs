use commkit::{Instant, MessageChannel};

/// Board-owned diagnostic I/O. VGBL sees complete, point-to-point messages;
/// framing, hardware progress, and shutdown remain in the platform crate.
pub trait DiagnosticChannel: MessageChannel<RxMetadata = (), TxMetadata = ()> {
    /// Progress transport timers and physical I/O, even with no new UDS request.
    fn poll(&mut self, now: Instant);
    /// No pending transmission or complete request waiting to be dispatched.
    /// TX must include physical completion, not just acceptance by the driver.
    fn is_idle(&self) -> bool;
    fn shutdown(&mut self);
}
