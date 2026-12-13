use crate::hal::{EraseError, Flash, WriteError};
use commkit::checksum::{crc32_update, sum32};
use core::{marker::PhantomData, task::Poll};
use vgbl_diag_abstractions::enforcement::TransferContext;
use vgbl_diag_abstractions::*;

pub struct Session {
    id: usize,
    pub(super) reset_ready: bool,
}

impl Session {
    pub const fn new(id: usize) -> Self {
        Self { id, reset_ready: false }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Checksums {
    crc: u32,
    sum: u32,
}

impl Checksums {
    fn update(&mut self, bytes: &[u8]) {
        self.crc = crc32_update(self.crc, bytes);
        self.sum = self.sum.wrapping_add(sum32(bytes));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Idle,
    Erasing,
    Erased,
    Downloading,
    Written,
    Validated,
    Failed,
}

pub struct BootEngine<F> {
    owner: Option<usize>,
    stage: Stage,
    region: MemoryRegion,
    offset: usize,
    received: Checksums,
    readback: Checksums,
    flash: PhantomData<F>,
}

impl<F: Flash> Default for BootEngine<F> {
    fn default() -> Self {
        Self {
            owner: None,
            stage: Stage::Idle,
            region: MemoryRegion { address: 0, size: 0 },
            offset: 0,
            received: Checksums::default(),
            readback: Checksums::default(),
            flash: PhantomData,
        }
    }
}

fn whole_sectors(flash: &impl Flash, region: MemoryRegion) -> Result<(), Error> {
    let mut next = usize::try_from(region.address).map_err(|_| Error::OutOfRange)?;
    let end = usize::try_from(region.end()?).map_err(|_| Error::OutOfRange)?;
    for sector in flash.sectors(next, end - next) {
        if sector.address != next {
            return Err(Error::OutOfRange);
        }
        next = sector.end();
    }
    if next != end {
        return Err(Error::OutOfRange);
    }
    Ok(())
}

impl<F: Flash> BootEngine<F> {
    fn require(&self, session: &Session, stage: Stage) -> Result<(), Error> {
        if self.owner != Some(session.id) || self.stage != stage {
            return Err(Error::WrongSequence);
        }
        Ok(())
    }

    fn poll_flash(&mut self, flash: &mut F) -> OperationResult<()> {
        match flash.poll() {
            Err(nb::Error::WouldBlock) => Poll::Pending,
            Err(nb::Error::Other(_)) => {
                self.stage = Stage::Failed;
                Poll::Ready(Err(Error::ProgrammingFailure))
            }
            Ok(()) => Poll::Ready(Ok(())),
        }
    }
}

impl<F: Flash> TransferContext for BootEngine<F> {
    fn transfer_region(&self, _: &F, session: &Session, direction: TransferDirection) -> Result<MemoryRegion, Error> {
        if direction != TransferDirection::Download {
            return Err(Error::NotSupported);
        }
        self.require(session, Stage::Downloading)?;
        Ok(self.region)
    }

    fn validation_region(&self, _: &F, session: &Session) -> Result<MemoryRegion, Error> {
        self.require(session, Stage::Validated)?;
        Ok(self.region)
    }
}

impl<F: Flash> DiagnosticEngine for BootEngine<F> {
    type GlobalContext = F;
    type SessionContext = Session;
    type DataId = super::DataId;

    fn read_data(&mut self, ctx: Context<'_, Self>, id: Self::DataId, out: &mut [u8]) -> OperationResult<usize> {
        let value = match id {
            super::DataId::Uptime => ctx.now_ms as u32,
        };
        out.get_mut(..4).ok_or(Error::ResponseTooLong)?.copy_from_slice(&value.to_be_bytes());
        Poll::Ready(Ok(4))
    }

    fn reset(&mut self, ctx: Context<'_, Self>, kind: ResetType) -> OperationResult<ResetResponse> {
        if kind != ResetType::Hard {
            return Poll::Ready(Err(Error::NotSupported));
        }
        if ctx.global.boot_at_risk() {
            return Poll::Ready(Err(Error::ConditionsNotCorrect));
        }
        Poll::Ready(Ok(ResetResponse::default()))
    }

    fn response_complete(&mut self, ctx: Context<'_, Self>, operation: Operation, delivery: Delivery) {
        if operation == Operation::Reset {
            ctx.session.reset_ready = delivery != Delivery::Failed;
        }
    }

    fn programming_erase(&mut self, ctx: Context<'_, Self>, region: MemoryRegion) -> OperationResult<()> {
        let flash = ctx.global;
        if ctx.phase == Phase::Initial {
            if self.owner.is_some_and(|id| id != ctx.session.id) || flash.is_busy() {
                return Poll::Ready(Err(Error::Busy));
            }
            whole_sectors(flash, region)?;
        } else {
            self.require(ctx.session, Stage::Erasing)?;
            core::task::ready!(self.poll_flash(flash))?;
            if self.offset == self.region.size as usize {
                self.stage = Stage::Erased;
                return Poll::Ready(Ok(()));
            }
        }

        let offset = if ctx.phase == Phase::Initial { 0 } else { self.offset };
        let sector = flash.sector_at(region.address as usize + offset).ok_or(Error::OutOfRange)?;
        if let Err(error) = flash.start_erase_sector(sector.index) {
            if ctx.phase == Phase::Pending {
                self.stage = Stage::Failed;
            }
            return Poll::Ready(Err(match error {
                EraseError::Busy => Error::Busy,
                EraseError::OutOfRange | EraseError::Protected => Error::OutOfRange,
            }));
        }
        self.owner = Some(ctx.session.id);
        self.stage = Stage::Erasing;
        self.region = region;
        self.offset = offset + sector.size;
        Poll::Pending
    }

    fn transfer_limits(&self, direction: TransferDirection, _: TransferRequest) -> Result<TransferLimits, Error> {
        if direction != TransferDirection::Download {
            return Err(Error::NotSupported);
        }
        Ok(TransferLimits { max_block_data: F::MAX_WRITE, alignment: F::WRITE_ALIGN })
    }

    fn programming_begin(&mut self, ctx: Context<'_, Self>, request: TransferRequest) -> OperationResult<()> {
        self.require(ctx.session, Stage::Erased)?;
        if request.compression != 0 || request.encryption != 0 || !self.region.contains(request.region) {
            return Poll::Ready(Err(Error::OutOfRange));
        }
        whole_sectors(ctx.global, request.region)?;
        self.region = request.region;
        self.offset = 0;
        self.received = Checksums::default();
        self.stage = Stage::Downloading;
        Poll::Ready(Ok(()))
    }

    fn programming_write(&mut self, ctx: Context<'_, Self>, offset: u64, data: &[u8]) -> OperationResult<()> {
        self.require(ctx.session, Stage::Downloading)?;
        if offset != self.offset as u64 {
            return Poll::Ready(Err(Error::WrongSequence));
        }
        if ctx.phase == Phase::Initial {
            let block = self.region.subregion(offset, data.len() as u64)?;
            if let Err(error) = ctx.global.start_write(block.address as usize, data) {
                return Poll::Ready(Err(match error {
                    WriteError::Busy => Error::Busy,
                    WriteError::NotErased => {
                        self.stage = Stage::Failed;
                        Error::ProgrammingFailure
                    }
                    _ => Error::OutOfRange,
                }));
            }
            return Poll::Pending;
        }
        core::task::ready!(self.poll_flash(ctx.global))?;
        self.received.update(data);
        self.offset += data.len();
        Poll::Ready(Ok(()))
    }

    fn programming_end(&mut self, ctx: Context<'_, Self>, parameters: &[u8], _: &mut [u8]) -> OperationResult<usize> {
        self.require(ctx.session, Stage::Downloading)?;
        if !parameters.is_empty() {
            return Poll::Ready(Err(Error::InvalidArgument));
        }
        if self.offset as u64 != self.region.size {
            return Poll::Ready(Err(Error::WrongSequence));
        }
        self.stage = Stage::Written;
        Poll::Ready(Ok(0))
    }

    fn programming_validate(&mut self, ctx: Context<'_, Self>, v: ProgrammingValidation) -> OperationResult<()> {
        self.require(ctx.session, Stage::Written)?;
        if v.region != self.region {
            return Poll::Ready(Err(Error::OutOfRange));
        }
        if ctx.phase == Phase::Initial {
            if v.crc32 != self.received.crc || v.sum32 != self.received.sum {
                return Poll::Ready(Err(Error::ProgrammingFailure));
            }
            self.offset = 0;
            self.readback = Checksums::default();
        }
        let len = (self.region.size as usize - self.offset).min(1024);
        let bytes = ctx.global.read(self.region.address as usize + self.offset, len)
            .filter(|bytes| bytes.len() == len).ok_or(Error::ProgrammingFailure)?;
        self.readback.update(bytes);
        self.offset += len;
        if self.offset < self.region.size as usize {
            return Poll::Pending;
        }
        if self.readback != self.received {
            return Poll::Ready(Err(Error::ProgrammingFailure));
        }
        self.stage = Stage::Validated;
        Poll::Ready(Ok(()))
    }

    fn programming_commit(&mut self, ctx: Context<'_, Self>) -> OperationResult<()> {
        self.require(ctx.session, Stage::Validated)?;
        *self = Self::default();
        Poll::Ready(Ok(()))
    }

    fn session_changed(&mut self, ctx: Context<'_, Self>, _: SessionChange) -> OperationResult<()> {
        ctx.session.reset_ready = false;
        if self.owner == Some(ctx.session.id) {
            if matches!(self.stage, Stage::Erasing | Stage::Downloading) && ctx.global.is_busy() {
                let _ = core::task::ready!(self.poll_flash(ctx.global));
            }
            *self = Self::default();
        }
        Poll::Ready(Ok(()))
    }
}
