//! The figures Autopilot's plan runs by and the board's Autopilot band shows: one place, so the band
//! never says "of 4" while the plan stops at another number.

/// Most unattended sessions running at once, across every project.
pub const SESSION_CAP: usize = 4;
/// A Batch closes when it holds this many Stories.
pub const BATCH_SIZE: usize = 4;
/// A Batch closes this many minutes after its first Story joined, with fewer Stories.
pub const BATCH_WAIT_MINUTES: i64 = 10;
