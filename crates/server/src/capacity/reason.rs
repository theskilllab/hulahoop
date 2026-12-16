//! Why a queued run waits, or a running one waits for build room, in the
//! words its task shows: a short sentence that says what is missing, and,
//! where there are figures, a breakdown for the tooltip. Every wait reason
//! the claim loop writes is worded here.

use super::{gb, ShortOf};

/// Why a queued run has not started.
#[derive(Debug, Clone, PartialEq)]
pub enum Reason {
    /// Too little memory left beside the live runs. `needs` and `left` are
    /// bytes; `reserve` and `host_free` are said when the runner reports
    /// them, and `cores` when the run would start too narrow.
    Memory {
        needs: u64,
        left: u64,
        reserve: Option<u64>,
        host_free: Option<u64>,
        cores: Option<Cores>,
    },
    /// A run started light asked for build room, and too little memory is
    /// left for it: `left` counts the room the run already holds. The
    /// figures are those of [`Reason::Memory`].
    BuildRoom {
        needs: u64,
        left: u64,
        reserve: Option<u64>,
        host_free: Option<u64>,
        cores: Option<Cores>,
    },
    /// Too little disk left beside the live runs.
    Disk {
        needs: u64,
        left: u64,
        reserve: Option<u64>,
        host_free: Option<u64>,
    },
    /// Too few free cores on a runner that does not split them.
    Cpu { needs: f64, free: f64 },
    /// A runner that splits its cores has none to give one more run.
    EveryCore,
    /// The runner has as many live runs as it may.
    Slots { running: u32, max: u32 },
    /// The host is inside its memory reserve.
    Pressure,
    /// The run's task already has a run going.
    OtherRun,
    /// A run ahead in the line waits for room, and holds the line.
    Behind { key: String },
    /// A light turn that would start past the run of `key`, which waits for
    /// memory, were not as many light turns running as leave that run its room.
    KeptFor { key: String },
}

/// The cores a run too narrow to start would get: it starts on `start` of
/// its even `share`, and only `room` fit the memory left now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cores {
    pub start: u32,
    pub share: u32,
    pub room: u32,
}

/// A reason as it is stored on the run: the sentence, with the run's place
/// in the queue, and the breakdown for its tooltip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wait {
    pub reason: String,
    pub detail: Option<String>,
}

impl Reason {
    /// The short sentence a person reads.
    pub fn sentence(&self) -> String {
        match self {
            Reason::Memory { needs, left, .. } => {
                format!("Needs {} more memory to start", gb(missing(*needs, *left)))
            }
            Reason::BuildRoom { needs, left, .. } => {
                format!("Needs {} more memory to build", gb(missing(*needs, *left)))
            }
            Reason::Disk { needs, left, .. } => {
                format!(
                    "Needs {} more disk space to start",
                    gb(missing(*needs, *left))
                )
            }
            Reason::Cpu { needs, free } => format!(
                "Needs {:.1} more CPU cores to start",
                (needs - free.max(0.0)).max(0.0)
            ),
            Reason::EveryCore => "Every CPU core is in use".to_string(),
            Reason::Slots { max, .. } => format!("All {max} run slots are in use"),
            Reason::Pressure => "The host is low on memory".to_string(),
            Reason::OtherRun => "Waiting for this task's other run to finish".to_string(),
            Reason::Behind { key } => format!("Behind {key} in the queue"),
            Reason::KeptFor { key } => format!("The room left is kept for {key}"),
        }
    }

    /// The figures behind the sentence, for its tooltip; none for a reason
    /// that has no figures.
    pub fn detail(&self) -> Option<String> {
        match self {
            Reason::Memory {
                needs,
                left,
                reserve,
                host_free,
                cores,
            }
            | Reason::BuildRoom {
                needs,
                left,
                reserve,
                host_free,
                cores,
            } => {
                let room = room_detail(*needs, *left, reserve.zip(*host_free), "the host");
                Some(match cores {
                    Some(cores) => format!(
                        "{room} It starts on {} of its {} cores; there is room for {}.",
                        cores.start, cores.share, cores.room
                    ),
                    None => room,
                })
            }
            Reason::Disk {
                needs,
                left,
                reserve,
                host_free,
            } => Some(room_detail(
                *needs,
                *left,
                reserve.zip(*host_free),
                "the disk",
            )),
            Reason::Cpu { needs, free } => Some(format!(
                "Needs about {needs:.1} cores; {:.1} are free.",
                free.max(0.0)
            )),
            _ => None,
        }
    }

    /// What the run is short of and by how many bytes, for the Tasks bar;
    /// none when it waits for something other than room.
    pub fn short(&self) -> Option<(ShortOf, u64)> {
        match self {
            Reason::Memory { needs, left, .. } | Reason::BuildRoom { needs, left, .. } => {
                Some((ShortOf::Memory, missing(*needs, *left)))
            }
            Reason::Disk { needs, left, .. } => Some((ShortOf::Disk, missing(*needs, *left))),
            _ => None,
        }
    }

    /// A wait for memory raised to `needs` bytes; any other reason as it is.
    pub fn needing(self, needs: u64) -> Reason {
        match self {
            Reason::Memory {
                needs: own,
                left,
                reserve,
                host_free,
                cores,
            } => Reason::Memory {
                needs: own.max(needs),
                left,
                reserve,
                host_free,
                cores,
            },
            other => other,
        }
    }

    /// The reason as stored for a run at `position` in the queue: a run
    /// that is not first is told its place, on the sentence only.
    pub fn said(&self, position: usize) -> Wait {
        let sentence = self.sentence();
        let reason = if position > 1 {
            format!("{sentence} · {} in the queue", ordinal(position))
        } else {
            sentence
        };
        Wait {
            reason,
            detail: self.detail(),
        }
    }
}

/// `n` as English writes a place: 1st, 2nd, 3rd, 4th, 11th, 21st.
pub fn ordinal(n: usize) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

fn missing(needs: u64, left: u64) -> u64 {
    needs.saturating_sub(left)
}

/// The tooltip of a wait for room. `left` is what remains after the reserve
/// and the live runs' expected growth, which is not what the host has free,
/// so a runner that reports both has both said.
fn room_detail(needs: u64, left: u64, reported: Option<(u64, u64)>, holder: &str) -> String {
    match reported {
        Some((reserve, host_free)) => format!(
            "Needs about {}. {} is left after the {} reserve and running builds; {holder} has {} free.",
            gb(needs),
            gb(left),
            gb(reserve),
            gb(host_free)
        ),
        None => format!("Needs about {}; {} is left for it.", gb(needs), gb(left)),
    }
}
