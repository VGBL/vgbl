use core::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticsStartup {
    OnDemand,
    Window { minimum: Duration },
    HoldUntilRequested,
}

#[derive(Clone, Copy, Debug)]
pub struct BootPolicy<'a> {
    pub diagnostics: DiagnosticsStartup,
    /// Expected value of the segment's Target entry.
    pub target: &'a str,
}
