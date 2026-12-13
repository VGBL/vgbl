use vgbl::hal::{EraseError, Flash, FlashError, Region, Sector, Sectors, WriteError};

struct Layout(&'static [Region]);

impl Flash for Layout {
    const MAX_WRITE: usize = 0;
    const WRITE_ALIGN: usize = 1;

    fn is_busy(&self) -> bool {
        false
    }

    fn boot_at_risk(&self) -> bool {
        false
    }

    fn get_regions(&self) -> &[Region] {
        self.0
    }

    fn start_erase_sector(&mut self, _sector: usize) -> Result<(), EraseError> {
        unimplemented!()
    }

    fn start_write(&mut self, _address: usize, _data: &[u8]) -> Result<(), WriteError> {
        unimplemented!()
    }

    fn poll(&mut self) -> nb::Result<(), FlashError> {
        unimplemented!()
    }
}

/// STM32F446: 4x16K, 1x64K, 3x128K
const F446: Layout = Layout(&[
    Region {
        address: 0x0800_0000,
        sector_size: 0x4000,
        count: 4,
    },
    Region {
        address: 0x0801_0000,
        sector_size: 0x1_0000,
        count: 1,
    },
    Region {
        address: 0x0802_0000,
        sector_size: 0x2_0000,
        count: 3,
    },
]);

/// Two banks with a gap between them
const GAPPED: Layout = Layout(&[
    Region {
        address: 0x1000,
        sector_size: 0x100,
        count: 2,
    },
    Region {
        address: 0x2000,
        sector_size: 0x100,
        count: 2,
    },
]);

fn addresses(sectors: Sectors) -> Vec<(usize, usize)> {
    sectors.map(|s| (s.index, s.address)).collect()
}

#[test]
fn sector_by_index() {
    assert_eq!(
        F446.sector(0),
        Some(Sector {
            index: 0,
            address: 0x0800_0000,
            size: 0x4000
        })
    );
    assert_eq!(
        F446.sector(4),
        Some(Sector {
            index: 4,
            address: 0x0801_0000,
            size: 0x1_0000
        })
    );
    assert_eq!(
        F446.sector(7),
        Some(Sector {
            index: 7,
            address: 0x0806_0000,
            size: 0x2_0000
        })
    );
    assert_eq!(F446.sector(8), None);
}

#[test]
fn sector_by_address() {
    assert_eq!(F446.sector_at(0x0800_0000).map(|s| s.index), Some(0));
    assert_eq!(F446.sector_at(0x0800_7FFF).map(|s| s.index), Some(1));
    assert_eq!(F446.sector_at(0x0802_0000).map(|s| s.index), Some(5));
    assert_eq!(F446.sector_at(0x0807_FFFF).map(|s| s.index), Some(7));
    assert_eq!(F446.sector_at(0x0808_0000), None);
    assert_eq!(F446.sector_at(0x07FF_FFFF), None);
    assert_eq!(GAPPED.sector_at(0x1800), None);
    assert_eq!(GAPPED.sector_at(0x2100).map(|s| s.index), Some(3));
}

#[test]
fn sectors_in_range() {
    // Exact sectors
    assert_eq!(
        addresses(F446.sectors(0x0800_4000, 0x8000)),
        [(1, 0x0800_4000), (2, 0x0800_8000)]
    );
    // Partial sectors at both ends, across a region boundary
    assert_eq!(
        addresses(F446.sectors(0x0800_C100, 0x1_4000)),
        [(3, 0x0800_C000), (4, 0x0801_0000), (5, 0x0802_0000)]
    );
    // Starting before flash, running off the end
    assert_eq!(
        addresses(F446.sectors(0x0700_0000, 0x0100_4000)),
        [(0, 0x0800_0000)]
    );
    assert_eq!(
        addresses(F446.sectors(0x0806_0000, usize::MAX)),
        [(7, 0x0806_0000)]
    );
    // Across a gap
    assert_eq!(
        addresses(GAPPED.sectors(0x1100, 0x1000)),
        [(1, 0x1100), (2, 0x2000)]
    );
    // Nothing
    assert_eq!(addresses(F446.sectors(0x0800_0000, 0)), []);
    assert_eq!(addresses(F446.sectors(0x0808_0000, 0x100)), []);
    assert_eq!(addresses(GAPPED.sectors(0x1400, 0x100)), []);
}
