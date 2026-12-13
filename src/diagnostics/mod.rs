mod channel;
mod engine;

pub use channel::DiagnosticChannel;
pub use engine::{BootEngine, Session};
use commkit::Instant;
use commkit_diag_iso_14229_1::UdsIoError;
use vgbl_diag_abstractions::{Delivery, DiagnosticEngine};
use vgbl_diag_abstractions::uds::{Buffers, DidLink, Event, UdsSession, error_nrc};

pub const UPTIME_DID: u16 = 0x696A;

#[derive(Clone, Copy)]
pub enum DataId {
    Uptime,
}

pub const REQUEST_CAPACITY: usize = 1024;
pub const RESPONSE_CAPACITY: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticSession {
    Default,
    Programming,
}

pub struct DiagnosticBuffers {
    request: [u8; REQUEST_CAPACITY],
    response: [u8; RESPONSE_CAPACITY],
    replay_request: [u8; REQUEST_CAPACITY],
    replay_response: [u8; RESPONSE_CAPACITY],
}

impl Default for DiagnosticBuffers {
    fn default() -> Self {
        Self {
            request: [0; REQUEST_CAPACITY],
            response: [0; RESPONSE_CAPACITY],
            replay_request: [0; REQUEST_CAPACITY],
            replay_response: [0; RESPONSE_CAPACITY],
        }
    }
}

pub(crate) struct Diagnostics<'a, E> {
    engine: E,
    context: Session,
    uds: UdsSession<'a, DataId, true>,
    transmitting: bool,
}

impl<'a, E: DiagnosticEngine<SessionContext = Session, DataId = DataId>> Diagnostics<'a, E> {
    pub fn new(engine: E, storage: &'a mut DiagnosticBuffers) -> Self {
        let uds = UdsSession::boot(&[DidLink { did: UPTIME_DID, id: DataId::Uptime }], Buffers {
            request: &mut storage.request,
            response: &mut storage.response,
            replay_request: &mut storage.replay_request,
            replay_response: &mut storage.replay_response,
        }).expect("valid boot buffers");
        Self { engine, context: Session::new(0), uds, transmitting: false }
    }

    pub fn session(&self) -> DiagnosticSession {
        if self.uds.session_mode() == 2 {
            DiagnosticSession::Programming
        } else {
            DiagnosticSession::Default
        }
    }

    pub fn busy(&self) -> bool {
        self.uds.event() != Event::Idle || self.reset_ready()
    }

    pub fn reset_ready(&self) -> bool {
        self.context.reset_ready
    }

    pub fn cancel_reset(&mut self) {
        self.context.reset_ready = false;
    }

    pub fn disconnect(&mut self) {
        self.uds.disconnect();
    }

    fn complete(&mut self, flash: &mut E::GlobalContext, delivery: Delivery, ms: u64) {
        self.transmitting = false;
        let _ = self.uds.response_complete(&mut self.engine, flash, &mut self.context, delivery, ms);
    }

    pub fn poll<C: DiagnosticChannel>(
        &mut self,
        channel: &mut C,
        now: Instant,
        flash: &mut E::GlobalContext,
    ) -> Result<(), UdsIoError<C::Error>> {
        let ms = now.as_ticks() / 1000;
        if self.transmitting {
            match channel.poll_transmit(now) {
                Ok(None) => return Ok(()),
                Ok(Some(_)) => self.complete(flash, Delivery::Sent, ms),
                Err(e) => {
                    self.complete(flash, Delivery::Failed, ms);
                    return Err(UdsIoError::Transport(e));
                }
            }
        }
        if self.reset_ready() {
            return Ok(());
        }
        self.uds.poll(&mut self.engine, flash, &mut self.context, ms)
            .map_err(|e| UdsIoError::Encode(error_nrc(e)))?;
        self.uds.poll_link(channel).map_err(UdsIoError::LinkControl)?;
        if let Some(buf) = self.uds.request_buffer() {
            let Some(rx) = channel.poll_receive(buf).map_err(UdsIoError::Transport)? else {
                return Ok(());
            };
            if rx.len == 0 {
                return Ok(());
            }
            self.uds
                .request_received_with_link(
                    &mut self.engine,
                    flash,
                    &mut self.context,
                    rx.len,
                    false,
                    ms,
                    channel.link_control(),
                )
                .map_err(|_| UdsIoError::InvalidMessageLength)?;
        }
        if let Some(response) = self.uds.response() {
            if let Err(e) = channel.send(&(), response) {
                self.complete(flash, Delivery::Failed, ms);
                return Err(UdsIoError::Transport(e));
            }
            self.transmitting = true;
        } else if self.uds.event() == Event::Suppressed {
            self.complete(flash, Delivery::Suppressed, ms);
        }
        Ok(())
    }
}
