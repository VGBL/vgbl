mod channel;

pub use channel::DiagnosticChannel;
use commkit::Duration;
use commkit_diag_iso_14229_1::services::{
    DiagnosticSessionType, SessionParameterRecord, x3E_TesterPresent, x3E_TesterPresentRequest,
    x3E_TesterPresentResponse, x10_DiagnosticSessionControl, x10_DiagnosticSessionControlRequest,
    x10_DiagnosticSessionControlResponse,
};
use commkit_diag_iso_14229_1::{
    HandlerResult, UdsIoError, UdsNrc, UdsRequestContext, UdsRequestHandler, UdsServerChannel,
    UdsServerEntry, UdsServerOutcome, UdsSubfunction,
};

/// Current bootloader request/response limits, independent of UART packet size.
pub const REQUEST_CAPACITY: usize = 256;
pub const RESPONSE_CAPACITY: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticSession {
    Default,
    Programming,
}

struct Context {
    session: DiagnosticSession,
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
static SERVICES: [&(dyn UdsServerEntry<Context, ()> + Sync); 2] = [&SessionControl, &TesterPresent];

pub(crate) struct Diagnostics {
    server: UdsServerChannel<'static, Context, ()>,
    context: Context,
}
impl Diagnostics {
    pub const fn new() -> Self {
        Self {
            server: UdsServerChannel::new(&SERVICES, ()),
            context: Context {
                session: DiagnosticSession::Default,
            },
        }
    }
    pub fn session(&self) -> DiagnosticSession {
        self.context.session
    }
    pub fn poll<C: DiagnosticChannel>(
        &mut self,
        channel: &mut C,
    ) -> Result<Option<UdsServerOutcome>, UdsIoError<C::Error>> {
        self.server.poll(
            &mut self.context,
            channel,
            &mut [0; REQUEST_CAPACITY],
            &mut [0; RESPONSE_CAPACITY],
            |()| Some(((), false)),
        )
    }
}
