use crate::boot::LaunchTarget;
use vgbl_diag_abstractions::DiagnosticEngine;
use crate::diagnostics::{DiagnosticChannel, DiagnosticSession, Diagnostics, DiagnosticBuffers, Session};
use crate::hal::{Clock, Flash, Hal, Launch};
use crate::policy::{BootPolicy, DiagnosticsStartup};
use crate::validation::ImageValidator;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootReason {
    BoardHold,
    BoardRequested,
    NoBootableApplication,
    ProgrammingRequested,
    BootAtRisk,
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
pub struct Bootloader<'a, H: Hal, E> {
    hal: H,
    state: BootState,
    diagnostics: Diagnostics<'a, E>,
    window_started: u64,
    launch_pending: Option<LaunchTarget>,
}

impl<'a, H: Hal, E> Bootloader<'a, H, E>
where E: DiagnosticEngine<GlobalContext = H::Flash, SessionContext = Session, DataId = crate::diagnostics::DataId> {
    pub fn new(hal: H, engine: E, buffers: &'a mut DiagnosticBuffers) -> Self {
        Self {
            hal,
            state: BootState::Init,
            diagnostics: Diagnostics::new(engine, buffers),
            window_started: 0,
            launch_pending: None,
        }
    }

    /// The implementation, for anything chip-specific outside the HAL traits
    pub fn hal(&mut self) -> &mut H {
        &mut self.hal
    }

    pub fn state(&self) -> BootState {
        self.state
    }

    pub fn diagnostic_session(&self) -> DiagnosticSession {
        self.diagnostics.session()
    }
    /// A reset reply was delivered or deliberately suppressed.
    pub fn reset_requested(&self) -> bool {
        self.state == BootState::Diagnostics(BootReason::ResetRequested)
    }

    /// Explicitly retry application boot from the board's diagnostics handling.
    pub fn continue_boot(&mut self) {
        if matches!(self.state, BootState::Diagnostics(_)) && !self.diagnostics.busy() {
            self.diagnostics.disconnect();
            self.state = BootState::SelectApplication;
        }
    }
}

impl<'a, H: Hal + Launch, E> Bootloader<'a, H, E>
where E: DiagnosticEngine<GlobalContext = H::Flash, SessionContext = Session, DataId = crate::diagnostics::DataId> {
    /// Call from the main loop after the channel has been initialized.
    pub fn poll<C: DiagnosticChannel>(
        &mut self,
        channel: &mut C,
        policy: &BootPolicy<'_>,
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
                        self.window_started = now.as_ticks();
                        BootState::StartupWindow
                    }
                    DiagnosticsStartup::HoldUntilRequested => {
                        BootState::Diagnostics(BootReason::BoardHold)
                    }
                }
            };
        }

        let flash = self.hal.get_flash();
        let flash_busy = flash.is_busy();
        if flash_busy && self.state == BootState::ReadyToLaunch {
            self.launch_pending = None;
            self.state = BootState::SelectApplication;
        }

        let diagnostic_result = if !matches!(policy.diagnostics, DiagnosticsStartup::OnDemand)
            || matches!(self.state, BootState::Diagnostics(_))
            || self.diagnostics.busy()
            || !channel.is_idle()
        {
            channel.poll(now);
            self.diagnostics.poll(channel, now, flash)
        } else {
            Ok(())
        };
        // A programming request keeps us resident even if sending its reply fails.
        if self.diagnostics.session() == DiagnosticSession::Programming {
            self.launch_pending = None;
            self.state = BootState::Diagnostics(BootReason::ProgrammingRequested);
        }

        match self.state {
            BootState::Init | BootState::Diagnostics(_) => {}
            BootState::StartupWindow => {
                if let DiagnosticsStartup::Window { minimum } = policy.diagnostics {
                    let elapsed = now.as_ticks().saturating_sub(self.window_started);
                    if core::time::Duration::from_micros(elapsed) >= minimum {
                        self.state = BootState::SelectApplication;
                    }
                }
            }
            BootState::SelectApplication if flash_busy => {}
            BootState::SelectApplication => {
                self.launch_pending = self
                    .hal
                    .application()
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
                if !self.diagnostics.busy() && channel.is_idle() && diagnostic_result.is_ok() {
                    let target = self.launch_pending.take().expect("validated launch target");
                    channel.shutdown();
                    // SAFETY: the image and platform checks succeeded. The channel is shut down.
                    unsafe { self.hal.launch(target) }
                }
            }
        }
        if self.diagnostics.reset_ready() {
            self.launch_pending = None;
            let reason = if self.hal.get_flash().boot_at_risk() {
                self.diagnostics.cancel_reset();
                BootReason::BootAtRisk
            } else {
                BootReason::ResetRequested
            };
            self.state = BootState::Diagnostics(reason);
        }
        diagnostic_result
    }
}
