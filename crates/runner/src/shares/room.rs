//! Cores and memory limits for runs that start light: such a run is left
//! out of the split of cores and is held near its allowance.

use super::core_shares;

/// 512 MiB over the allowance: where the kernel stops a light run.
pub const LIGHT_HEADROOM: u64 = 512 << 20;

/// One share per run, in order. A light run gets every core; the others
/// split `cores` as `core_shares` does, among themselves only.
pub fn room_shares(cores: &[usize], limits: &[Option<usize>], light: &[bool]) -> Vec<Vec<usize>> {
    let heavy_limits: Vec<Option<usize>> = limits
        .iter()
        .zip(light)
        .filter(|(_, light)| !**light)
        .map(|(limit, _)| *limit)
        .collect();
    let mut heavy = core_shares(cores, &heavy_limits).into_iter();
    light
        .iter()
        .map(|light| {
            if *light {
                cores.to_vec()
            } else {
                heavy.next().unwrap_or_default()
            }
        })
        .collect()
}

/// (hard, soft) for a capped run: the lower of `hard` and the allowance with
/// its headroom, and no soft limit.
pub fn light_limits(hard: u64, allowance: u64) -> (u64, Option<u64>) {
    (hard.min(allowance.saturating_add(LIGHT_HEADROOM)), None)
}
