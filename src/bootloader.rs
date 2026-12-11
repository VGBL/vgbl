use crate::boot::{BootCandidate, LaunchTarget};
use crate::diagnostics::{DiagnosticChannel, DiagnosticSession, Diagnostics};
use crate::hal::{Clock, Hal, Launch};
use crate::hooks::Hooks;
use crate::policy::{BootPolicy, DiagnosticsStartup};
use crate::validation::ImageValidator;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootReason {
    BoardHold,
    BoardRequested,
    NoBootableApplication,
    ProgrammingRequested,
    ResetRequested,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootState {
    Init,
    StartupWindow,
    SelectApplication,
    Diagnostics(BootReason),
    ReadyToLaunch,
}

/// The core bootloader
///
/// Owns everything the application sets up and drives it from `poll`, which the application calls from its main
/// loop. The functionality itself lives in sub-modules
pub struct Bootloader<H: Hal> {
    hal: H,
    state: BootState,
    diagnostics: Diagnostics,
    window_started: u64,
    launch_pending: Option<LaunchTarget>,
}

impl<H: Hal> Bootloader<H> {
    pub fn new(hal: H) -> Self {
        Self {
            hal,
            state: BootState::Init,
            diagnostics: Diagnostics::new(),
            window_started: 0,
            launch_pending: None,
        }
    }

    /// The implementation, for anything chip-specific outside the HAL traits
    pub fn hal(&mut self) -> &mut H {
        &mut self.hal
    }

    /// Call once before the first `poll`
    pub fn init(&mut self, hooks: &mut impl Hooks<H>) {
        hooks.init(self);
    }

    pub fn state(&self) -> BootState {
        self.state
    }

    pub fn diagnostic_session(&self) -> DiagnosticSession {
        self.diagnostics.session()
    }
    /// The board must reset after the channel's outstanding transmission drains.
    pub fn reset_requested(&self) -> bool {
        self.diagnostics.reset_requested()
    }

    /// Explicitly retry application boot from the board's diagnostics handling.
    pub fn continue_boot(&mut self) {
        if matches!(self.state, BootState::Diagnostics(_)) {
            self.diagnostics = Diagnostics::new();
            self.state = BootState::SelectApplication;
        }
    }
}

impl<H: Hal + Launch> Bootloader<H> {
    /// Call from the main loop after the channel has been initialized.
    pub fn poll<C: DiagnosticChannel>(
        &mut self,
        hooks: &mut impl Hooks<H>,
        channel: &mut C,
        policy: &BootPolicy<'_>,
        application: Option<BootCandidate<'_>>,
        diagnostics_requested: bool,
    ) -> Result<(), commkit_diag_iso_14229_1::UdsIoError<C::Error>> {
        let now = self.hal.get_clock().now();
        if self.state == BootState::Init {
            self.state = if diagnostics_requested {
                BootState::Diagnostics(BootReason::BoardRequested)
            } else {
                match policy.diagnostics {
                    DiagnosticsStartup::OnDemand => BootState::SelectApplication,
                    DiagnosticsStartup::Window { .. } => {
                        self.window_started = self.hal.get_clock().now().as_ticks();
                        BootState::StartupWindow
                    }
                    DiagnosticsStartup::HoldUntilRequested => {
                        BootState::Diagnostics(BootReason::BoardHold)
                    }
                }
            };
        }

        let diagnostic_result = if !matches!(policy.diagnostics, DiagnosticsStartup::OnDemand)
            || matches!(self.state, BootState::Diagnostics(_))
            || !channel.is_idle()
        {
            channel.poll(now);
            self.diagnostics.poll(channel)
        } else {
            Ok(None)
        };
        // A programming request keeps us resident even if sending its reply fails.
        if self.diagnostics.session() == DiagnosticSession::Programming {
            self.launch_pending = None;
            self.state = BootState::Diagnostics(BootReason::ProgrammingRequested);
        }

        if self.reset_requested() {
            self.launch_pending = None;
            self.state = BootState::Diagnostics(BootReason::ResetRequested);
        }
        match self.state {
            BootState::Init | BootState::Diagnostics(_) => {}
            BootState::StartupWindow => {
                if let DiagnosticsStartup::Window { minimum } = policy.diagnostics {
                    let elapsed = self
                        .hal
                        .get_clock()
                        .now()
                        .as_ticks()
                        .saturating_sub(self.window_started);
                    if core::time::Duration::from_micros(elapsed) >= minimum {
                        self.state = BootState::SelectApplication;
                    }
                }
            }
            BootState::SelectApplication => {
                self.launch_pending = application
                    .and_then(|candidate| ImageValidator::validate(&candidate, policy.target).ok())
                    .filter(|target| self.hal.can_launch(*target));
                self.state = if self.launch_pending.is_some() {
                    BootState::ReadyToLaunch
                } else {
                    BootState::Diagnostics(BootReason::NoBootableApplication)
                };
            }
            BootState::ReadyToLaunch => {
                // Let the transport drain any response queued before the window expired.
                if channel.is_idle() && diagnostic_result.is_ok() {
                    let target = self.launch_pending.take().expect("validated launch target");
                    hooks.exit(self);
                    channel.shutdown();
                    // SAFETY: the image and platform checks succeeded. Exit and shutdown stop board services.
                    unsafe { self.hal.launch(target) }
                }
            }
        }
        hooks.poll(self);
        diagnostic_result.map(|_| ())
    }
}
