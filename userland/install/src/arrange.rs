use hxfs_volume::Disk;
use hxparts::{Guid, Kind, Range, Scheme, Table};

use crate::MEBIBYTE;
use crate::plan::{Layout, NewPart, PlanError};

const FIRST_PART: u64 = 16 * MEBIBYTE;
pub const ROOMY_BOOT: u64 = 256 * MEBIBYTE;
const ROOMY_DISK: u64 = 8192 * MEBIBYTE;
pub const LEAST_SWAP: u64 = 64 * MEBIBYTE;

#[derive(Clone, Copy, Debug)]
pub struct Needs {
    pub boot: u64,
    pub system: u64,
}

#[derive(Debug)]
pub struct Arrangement {
    pub table: Table,
    pub boot: Range,
    pub system: Range,
    pub swap: Option<Range>,
    pub is_whole: bool,
}

fn whole(
    disk: &impl Disk,
    swap: u64,
    needs: &Needs,
    id: &mut impl FnMut() -> Guid,
) -> Result<(Table, [Option<NewPart>; 3]), PlanError> {
    let sectors = disk.blocks().saturating_mul(hxparts::SECTORS_PER_BLOCK);
    let scheme = match u32::try_from(sectors) {
        Ok(_) => Scheme::Classic,
        Err(_) => Scheme::Guid,
    };
    let table = Table::empty(scheme, disk, id())?;
    let end = table.free().last().map_or(0, |free| free.end());
    let boot = match sectors >= ROOMY_DISK {
        true => needs.boot.max(ROOMY_BOOT),
        false => needs.boot,
    };
    let boot = Range {
        start: FIRST_PART,
        sectors: boot.next_multiple_of(MEBIBYTE),
    };
    let swap = swap.checked_mul(MEBIBYTE).ok_or(PlanError::DiskTooSmall)?;
    let system = end
        .checked_sub(boot.end())
        .and_then(|rest| rest.checked_sub(swap))
        .filter(|&system| system >= needs.system)
        .ok_or(PlanError::DiskTooSmall)?;
    let system = Range {
        start: boot.end(),
        sectors: system,
    };
    let swap = Range {
        start: system.end(),
        sectors: swap,
    };
    let part = |kind, range| Some(NewPart { kind, range });
    let swap = (swap.sectors > 0)
        .then_some(swap)
        .and_then(|range| part(Kind::Swap, range));
    Ok((table, [part(Kind::Boot, boot), part(Kind::Volume, system), swap]))
}

fn only(created: &[NewPart], kind: Kind) -> Result<Option<Range>, PlanError> {
    let mut found = created.iter().filter(|part| part.kind == kind).map(|part| part.range);
    match (found.next(), found.next()) {
        (_, Some(_)) => Err(PlanError::Twice(kind)),
        (first, None) => Ok(first),
    }
}

pub fn arrange(
    layout: &Layout,
    found: Option<Table>,
    disk: &impl Disk,
    needs: &Needs,
    mut id: impl FnMut() -> Guid,
) -> Result<Arrangement, PlanError> {
    let (mut table, parts) = match layout {
        Layout::Whole { swap } => whole(disk, *swap, needs, &mut id)?,
        Layout::Manual {
            label,
            removed,
            created,
        } => {
            let mut table = match label {
                Some(scheme) => Table::empty(*scheme, disk, id())?,
                None => found.ok_or(PlanError::NoTable)?,
            };
            for &number in removed {
                table.remove(number)?;
            }
            let part = |kind| Ok::<_, PlanError>(only(created, kind)?.map(|range| NewPart { kind, range }));
            (table, [part(Kind::Boot)?, part(Kind::Volume)?, part(Kind::Swap)?])
        }
    };
    let [boot, system, swap] = parts;
    let boot = boot.ok_or(PlanError::Missing(Kind::Boot))?;
    let system = system.ok_or(PlanError::Missing(Kind::Volume))?;
    for (part, least) in [
        (Some(boot), needs.boot),
        (Some(system), needs.system),
        (swap, LEAST_SWAP),
    ] {
        let Some(part) = part else {
            continue;
        };
        if part.range.sectors < least {
            return Err(PlanError::TooSmall(part.kind));
        }
        table.add(part.kind, part.range, id())?;
    }
    Ok(Arrangement {
        table,
        boot: boot.range,
        system: system.range,
        swap: swap.map(|part| part.range),
        is_whole: matches!(layout, Layout::Whole { .. }),
    })
}
