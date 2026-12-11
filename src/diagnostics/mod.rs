mod channel;

pub use channel::DiagnosticChannel;
use commkit::Duration;
use commkit_diag_iso_14229_1::services::{
    DiagnosticSessionType, ResetType, SessionParameterRecord, x3E_TesterPresent,
    x3E_TesterPresentRequest, x3E_TesterPresentResponse, x10_DiagnosticSessionControl,
    x10_DiagnosticSessionControlRequest, x10_DiagnosticSessionControlResponse, x11_EcuReset,
    x11_EcuResetRequest, x11_EcuResetResponse,
};
use commkit_diag_iso_14229_1::{
    HandlerResult, UdsIoError, UdsNrc, UdsRequestContext, UdsRequestHandler, UdsServerChannel,
    UdsServerEntry, UdsServerOutcome, UdsSubfunction,
};

/// Current bootloader request/response limits, independent of UART packet size.
pub const REQUEST_CAPACITY: usize = 1024;
pub const RESPONSE_CAPACITY: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticSession {
    Default,
    Programming,
}

struct Context {
    session: DiagnosticSession,
    reset_requested: bool,
}
struct EcuReset;
impl UdsRequestHandler<Context, ()> for EcuReset {
    type Service = x11_EcuReset;
    fn request_handle(
        &self,
        context: &mut Context,
        _: &UdsRequestContext<'_, ()>,
        request: x11_EcuResetRequest,
    ) -> HandlerResult<x11_EcuResetResponse> {
        if request.reset_type() != Some(ResetType::HardReset) {
            return HandlerResult::Negative(UdsNrc::SUB_FUNCTION_NOT_SUPPORTED);
        }
        context.reset_requested = true;
        HandlerResult::Positive(x11_EcuResetResponse {
            subfunction: UdsSubfunction::from_parts(1, false),
            power_down_time: None,
        })
    }
}
struct SessionControl;
struct TesterPresent;

impl UdsRequestHandler<Context, ()> for SessionControl {
    type Service = x10_DiagnosticSessionControl;
    fn request_handle(
        &self,
        context: &mut Context,
        _: &UdsRequestContext<'_, ()>,
        request: x10_DiagnosticSessionControlRequest,
    ) -> HandlerResult<x10_DiagnosticSessionControlResponse> {
        if request.diagnostic_session_type() != Some(DiagnosticSessionType::ProgrammingSession) {
            return HandlerResult::Negative(UdsNrc::SUB_FUNCTION_NOT_SUPPORTED);
        }
        context.session = DiagnosticSession::Programming;
        HandlerResult::Positive(x10_DiagnosticSessionControlResponse {
            subfunction: UdsSubfunction::from_parts(0x02, false),
            session_parameter_record: Some(SessionParameterRecord {
                p2_server_max: Duration::from_ticks(50_000),
                p2_star_server_max: Duration::from_ticks(5_000_000),
            }),
        })
    }
}

/// TesterPresent policy belongs to VGBL, not the commkit dispatcher.
impl UdsRequestHandler<Context, ()> for TesterPresent {
    type Service = x3E_TesterPresent;
    fn request_handle(
        &self,
        _: &mut Context,
        _: &UdsRequestContext<'_, ()>,
        request: x3E_TesterPresentRequest,
    ) -> HandlerResult<x3E_TesterPresentResponse> {
        if request.is_zero_sub_function() {
            HandlerResult::Positive(x3E_TesterPresentResponse::new())
        } else {
            HandlerResult::Negative(UdsNrc::SUB_FUNCTION_NOT_SUPPORTED)
        }
    }
}
static SERVICES: [&(dyn UdsServerEntry<Context, ()> + Sync); 3] =
    [&SessionControl, &TesterPresent, &EcuReset];

pub(crate) struct Diagnostics {
    server: UdsServerChannel<'static, Context, ()>,
    context: Context,
    // Retain scratch storage: clearing 2 KiB on every idle poll can starve UART RX.
    request: [u8; REQUEST_CAPACITY],
    response: [u8; RESPONSE_CAPACITY],
}
impl Diagnostics {
    pub const fn new() -> Self {
        Self {
            server: UdsServerChannel::new(&SERVICES, ()),
            context: Context {
                session: DiagnosticSession::Default,
                reset_requested: false,
            },
            request: [0; REQUEST_CAPACITY],
            response: [0; RESPONSE_CAPACITY],
        }
    }
    pub fn session(&self) -> DiagnosticSession {
        self.context.session
    }
    pub fn reset_requested(&self) -> bool {
        self.context.reset_requested
    }
    pub fn poll<C: DiagnosticChannel>(
        &mut self,
        channel: &mut C,
    ) -> Result<Option<UdsServerOutcome>, UdsIoError<C::Error>> {
        if self.context.reset_requested {
            return Ok(None);
        }
        let result = self.server.poll(
            &mut self.context,
            channel,
            &mut self.request,
            &mut self.response,
            |()| Some(((), false)),
        );
        if result.is_err() {
            self.context.reset_requested = false;
        }
        result
    }
}
