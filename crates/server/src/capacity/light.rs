//! Light turns: runs predicted to need little memory, which may start past a
//! run that waits for memory within a cap.

use super::{Capacity, Need, GIB};

/// The most memory a turn may be predicted to need and still start past a
/// run that waits for memory.
pub const LIGHT_MEMORY: u64 = GIB;

/// Whether a run with this need is light.
pub fn is_light(_need: &Need) -> bool {
    todo!("is_light")
}

/// How many light turns may run at once beside a waiting run that needs
/// `needs` bytes.
pub fn cap(_capacity: &Capacity, _needs: u64) -> u32 {
    todo!("cap")
}
