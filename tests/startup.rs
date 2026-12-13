use core::time::Duration;

use commkit::{Instant, MessageChannel, Received};
use vgbl::boot::{BootCandidate, LaunchTarget};
use vgbl::diagnostics::{DiagnosticChannel, DiagnosticSession};
use vgbl::hal::{Clock, ExecutionContext, Hal, Launch, NoWatchdog};
use vgbl::policy::{BootPolicy, DiagnosticsStartup};
use vgbl::segment::{ChecksumAlgorithm, ChecksumEntry, Entry, HeaderWriter};
use vgbl::validation::ValidationTriggers;
use vgbl::{BootReason, BootState, Bootloader};

use vgbl::diagnostics::{BootEngine, DiagnosticBuffers};

fn new_boot(hal: TestHal) -> Bootloader<'static, TestHal, BootEngine<TestHal>> {
    Bootloader::new(hal, BootEngine::default(), Box::leak(Box::new(DiagnosticBuffers::default())))
}

const POLICY: BootPolicy<'static> = BootPolicy {
    diagnostics: DiagnosticsStartup::Window {
        minimum: Duration::from_millis(500),
    },
    target: "test",
};

struct TestHal {
    image: Option<[u8; 521]>,
    boot_at_risk: bool,
    micros: u64,
    watchdog: NoWatchdog,
}

impl Clock for TestHal {
    fn now(&mut self) -> Instant {
        Instant::from_ticks(self.micros)
    }
}

impl Hal for TestHal {
    type Clock = Self;
    type Flash = Self;
    type Watchdog = NoWatchdog;

    fn get_execution_context() -> ExecutionContext {
        ExecutionContext::Flash
    }

    fn get_clock(&mut self) -> &mut Self {
        self
    }

    fn get_flash(&mut self) -> &mut Self {
        self
    }

    fn get_watchdog(&mut self) -> &mut NoWatchdog {
        &mut self.watchdog
    }
}

impl vgbl::hal::Flash for TestHal {
    const MAX_WRITE: usize = 0;
    const WRITE_ALIGN: usize = 1;

    fn is_busy(&self) -> bool {
        false
    }

    fn boot_at_risk(&self) -> bool {
        self.boot_at_risk
    }

    fn get_regions(&self) -> &[vgbl::hal::Region] {
        &[]
    }

    fn start_erase_sector(&mut self, _: usize) -> Result<(), vgbl::hal::EraseError> {
        unreachable!()
    }

    fn start_write(&mut self, _: usize, _: &[u8]) -> Result<(), vgbl::hal::WriteError> {
        unreachable!()
    }

    fn poll(&mut self) -> nb::Result<(), vgbl::hal::FlashError> {
        unreachable!()
    }
}

impl Launch for TestHal {
    fn application(&self) -> Option<BootCandidate<'_>> {
        Some(BootCandidate {
            address: 0,
            bytes: self.image.as_ref()?,
        })
    }

    fn can_launch(&self, _: LaunchTarget) -> bool {
        true
    }

    unsafe fn launch(&mut self, _: LaunchTarget) -> ! {
        unreachable!("tests stop before handoff")
    }
}

#[derive(Default)]
struct Channel {
    request: Option<Vec<u8>>,
    response: Vec<u8>,
    fail_send: bool,
}

impl MessageChannel for Channel {
    type RxMetadata = ();
    type TxMetadata = ();
    type Error = ();
    fn poll_receive(&mut self, request: &mut [u8]) -> Result<Option<Received<()>>, ()> {
        let Some(payload) = self.request.take() else {
            return Ok(None);
        };
        request[..payload.len()].copy_from_slice(&payload);
        Ok(Some(Received {
            metadata: (),
            len: payload.len(),
        }))
    }
    fn send(&mut self, _: &(), response: &[u8]) -> Result<(), ()> {
        if self.fail_send {
            return Err(());
        }
        self.response = response.to_vec();
        Ok(())
    }
    fn poll_transmit(&mut self, now: Instant) -> Result<Option<Instant>, ()> {
        Ok(Some(now))
    }
}
impl DiagnosticChannel for Channel {
    fn poll(&mut self, _: Instant) {}
    fn is_idle(&self) -> bool {
        true
    }
    fn shutdown(&mut self) {}
}
#[test]
fn programming_request_wins_when_window_expires() {
    let mut boot = new_boot(TestHal {
        image: None,
        boot_at_risk: false,
        micros: 0,
        watchdog: NoWatchdog,
    });
    let mut channel = Channel::default();
    boot.poll(&mut channel, &POLICY, false).unwrap();
    assert_eq!(boot.state(), BootState::StartupWindow);

    boot.hal().micros = 500_000;
    channel.request = Some(vec![0x10, 0x02]);
    boot.poll(&mut channel, &POLICY, false).unwrap();
    assert_eq!(
        boot.state(),
        BootState::Diagnostics(BootReason::ProgrammingRequested)
    );
    assert_eq!(boot.diagnostic_session(), DiagnosticSession::Programming);
    assert_eq!(channel.response, [0x50, 0x02, 0, 0x32, 1, 0xF4]);
}

#[test]
fn window_expiry_selects_application_and_checks_payload() {
    let mut image = [0; 521];
    let mut writer = HeaderWriter::new(&mut image, 9);
    writer.push(&Entry::Target("test")).unwrap();
    writer.push(&Entry::Jump(0x221)).unwrap();
    writer
        .push(&Entry::Checksum(ChecksumEntry {
            algorithm: ChecksumAlgorithm::Crc32,
            triggers: ValidationTriggers::COLD_BOOT,
            offset: 0,
            len: 9,
            value: 0xCBF4_3926, // Standard CRC-32 check value for "123456789".
        }))
        .unwrap();
    assert_eq!(
        writer.finish(0, 512, |_| [0; 32]).unwrap().data_offset(),
        512
    );
    image[512..].copy_from_slice(b"123456789");

    for expected in [
        BootState::ReadyToLaunch,
        BootState::Diagnostics(BootReason::NoBootableApplication),
    ] {
        let mut boot = new_boot(TestHal {
            image: None,
            boot_at_risk: false,
            micros: 0,
            watchdog: NoWatchdog,
        });
        let mut channel = Channel::default();
        boot.poll(&mut channel, &POLICY, false).unwrap();
        boot.hal().micros = 499_999;
        boot.poll(&mut channel, &POLICY, false).unwrap();
        assert_eq!(boot.state(), BootState::StartupWindow);
        boot.hal().micros = 500_000;
        boot.poll(&mut channel, &POLICY, false).unwrap();
        assert_eq!(boot.state(), BootState::SelectApplication);
        boot.hal().image = Some(image);
        boot.poll(&mut channel, &POLICY, false).unwrap();
        assert_eq!(boot.state(), expected);
        image[520] ^= 1;
    }
}

#[test]
fn commkit_dispatch_handles_suppression_nrcs_and_tester_present() {
    let cases: &[(&[u8], &[u8], DiagnosticSession)] = &[
        (&[0x3e, 0], &[0x7e, 0], DiagnosticSession::Default),
        (&[0x3e, 0x80], &[], DiagnosticSession::Default),
        (&[0x3e, 1], &[0x7f, 0x3e, 0x12], DiagnosticSession::Default),
        (&[0x3e], &[0x7f, 0x3e, 0x13], DiagnosticSession::Default),
        (
            &[0x3e, 0, 0],
            &[0x7f, 0x3e, 0x13],
            DiagnosticSession::Default,
        ),
        (&[0x10, 1], &[0x7f, 0x10, 0x12], DiagnosticSession::Default),
        (&[0x10], &[0x7f, 0x10, 0x13], DiagnosticSession::Default),
        (
            &[0x10, 2, 0],
            &[0x7f, 0x10, 0x13],
            DiagnosticSession::Default,
        ),
        (&[0x10, 0x82], &[], DiagnosticSession::Programming),
        (
            &[0x22, 0xf1, 0x90],
            &[0x7f, 0x22, 0x31],
            DiagnosticSession::Default,
        ),
        (&[], &[], DiagnosticSession::Default),
    ];
    for &(request, response, session) in cases {
        let mut boot = new_boot(TestHal {
            image: None,
            boot_at_risk: false,
            micros: 0,
            watchdog: NoWatchdog,
        });
        let mut channel = Channel {
            request: Some(request.to_vec()),
            ..Default::default()
        };
        boot.poll(&mut channel, &POLICY, false).unwrap();
        assert_eq!(channel.response, response, "request {request:?}");
        assert_eq!(boot.diagnostic_session(), session);
        if session == DiagnosticSession::Programming {
            assert_eq!(
                boot.state(),
                BootState::Diagnostics(BootReason::ProgrammingRequested)
            );
        }
    }
}

#[test]
fn programming_request_keeps_bootloader_resident_even_if_reply_fails() {
    let mut boot = new_boot(TestHal {
        image: None,
        boot_at_risk: false,
        micros: 0,
        watchdog: NoWatchdog,
    });
    let mut channel = Channel {
        request: Some(vec![0x10, 2]),
        fail_send: true,
        ..Default::default()
    };
    assert!(boot.poll(&mut channel, &POLICY, false).is_err());
    assert_eq!(
        boot.state(),
        BootState::Diagnostics(BootReason::ProgrammingRequested)
    );
}

#[test]
fn reset_rejects_unverified_boot_even_when_idle_and_reply_suppressed() {
    let mut boot = new_boot(TestHal {
        image: None,
        boot_at_risk: true,
        micros: 0,
        watchdog: NoWatchdog,
    });
    let mut channel = Channel::default();
    for sub in [1, 0x81] {
        channel.request = Some(vec![0x11, sub]);
        boot.poll(&mut channel, &POLICY, false).unwrap();
        assert_eq!(channel.response, [0x7f, 0x11, 0x22]);
        assert!(!boot.reset_requested());
    }
    boot.hal().boot_at_risk = false;
    channel.request = Some(vec![0x11, 1]);
    channel.fail_send = true;
    assert!(boot.poll(&mut channel, &POLICY, false).is_err());
    assert!(!boot.reset_requested());
    channel.fail_send = false;
    channel.request = Some(vec![0x11, 0x81]);
    boot.poll(&mut channel, &POLICY, false).unwrap();
    assert!(boot.reset_requested());
}
