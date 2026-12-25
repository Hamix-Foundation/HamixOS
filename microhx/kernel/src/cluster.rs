use crate::boot::{Region, RegionSet};
use crate::smp::{self, MAX_CPUS};
use crate::sync::Global;

pub const MAX_CLUSTERS: usize = MAX_CPUS;
const MAX_RANGES: usize = 64;
const GRANULE: usize = 2 << 20;

struct Map {
    requested: usize,
    count: usize,
    cpu: [u8; MAX_CPUS],
    masks: [usize; MAX_CLUSTERS],
    ranges: [(usize, usize, u8); MAX_RANGES],
    len: usize,
}

static MAP: Global<Map> = Global::new(Map {
    requested: 1,
    count: 1,
    cpu: [0; MAX_CPUS],
    masks: [1; MAX_CLUSTERS],
    ranges: [(0, 0, 0); MAX_RANGES],
    len: 0,
});

pub fn configure(cmdline: &str) {
    let m = MAP.get();
    for arg in cmdline.split_ascii_whitespace() {
        if let Some(v) = arg.strip_prefix("clusters=") {
            match v.parse::<usize>() {
                Ok(n) if (1..=MAX_CLUSTERS).contains(&n) => m.requested = n,
                _ => crate::kwarn!("cluster: ignoring clusters={v}"),
            }
        }
    }
}

pub fn setup() {
    let m = MAP.get();
    let cpus = smp::count();
    m.count = m.requested.min(cpus);
    m.masks = [0; MAX_CLUSTERS];
    for c in 0..cpus {
        m.cpu[c] = (c * m.count / cpus) as u8;
        m.masks[m.cpu[c] as usize] |= 1 << c;
    }
    if m.count > 1 {
        for k in 0..m.count {
            let mask = cpus_of(k);
            crate::kprintln!(
                "cluster {k}: cpus {}-{}",
                mask.trailing_zeros(),
                usize::BITS - 1 - mask.leading_zeros()
            );
        }
    }
}

pub fn count() -> usize {
    MAP.get().count
}

pub fn of_cpu(cpu: usize) -> usize {
    MAP.get().cpu[crate::nospec::index(cpu, MAX_CPUS)] as usize
}

pub fn mine() -> usize {
    of_cpu(smp::cpu_id())
}

pub fn cpus_of(cluster: usize) -> usize {
    MAP.get().masks[crate::nospec::index(cluster, MAX_CLUSTERS)]
}

pub fn of_paddr(pa: usize) -> usize {
    let m = MAP.get();
    m.ranges[..m.len]
        .iter()
        .find(|&&(s, e, _)| s <= pa && pa < e)
        .map_or(0, |r| r.2 as usize)
}

pub fn of_object<T>(p: *const T) -> usize {
    if count() == 1 {
        return 0;
    }
    of_paddr(crate::mem::virt_to_phys(p as usize))
}

pub fn local_pa(pa: usize) -> bool {
    count() == 1 || of_paddr(pa) == mine()
}

pub fn local<T>(p: *const T) -> bool {
    count() == 1 || of_object(p) == mine()
}

pub fn same<A, B>(a: *const A, b: *const B) -> bool {
    count() == 1 || of_object(a) == of_object(b)
}

fn assign(r: Region, cluster: usize) {
    let m = MAP.get();
    if cluster == 0 || r.is_empty() {
        return;
    }
    if m.len > 0 {
        let last = &mut m.ranges[m.len - 1];
        if last.1 == r.start && last.2 as usize == cluster {
            last.1 = r.end;
            return;
        }
    }
    assert!(m.len < MAX_RANGES, "cluster: too many memory ranges");
    m.ranges[m.len] = (r.start, r.end, cluster as u8);
    m.len += 1;
}

pub fn partition(free: &RegionSet, mut out: impl FnMut(Region, usize)) {
    let n = count();
    let cpus = smp::count();
    let total = free.total();
    let share = |k: usize| total / cpus * cpus_of(k).count_ones() as usize;
    let mut cluster = 0;
    let mut quota = share(0);
    for &r in free.iter() {
        let mut start = r.start;
        while start < r.end {
            let mut end = r.end;
            if cluster + 1 < n && end - start > quota {
                end = (start + quota).next_multiple_of(GRANULE).min(r.end);
            }
            let piece = Region::new(start, end);
            assign(piece, cluster);
            out(piece, cluster);
            quota = quota.saturating_sub(piece.len());
            start = end;
            if quota == 0 && cluster + 1 < n {
                cluster += 1;
                quota = share(cluster);
            }
        }
    }
    if n > 1 {
        let m = MAP.get();
        for k in 0..n {
            let bytes: usize = if k == 0 {
                total - m.ranges[..m.len].iter().map(|r| r.1 - r.0).sum::<usize>()
            } else {
                m.ranges[..m.len]
                    .iter()
                    .filter(|r| r.2 as usize == k)
                    .map(|r| r.1 - r.0)
                    .sum()
            };
            crate::kprintln!("cluster {k}: {} MiB of untyped memory", bytes >> 20);
        }
    }
}
