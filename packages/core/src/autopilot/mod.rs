//! Autopilot (ADR 50): a pure plan over a snapshot of the board, applied by a thin step on the cold
//! tick.
//!
//! - [`rules`]: [`rules::plan`], the pure function, and the types it reads and returns. No I/O, no
//!   clock of its own.
//! - [`snapshot`]: the database read that fills a [`rules::Snapshot`].
//! - [`batch`]: Batches, their Landing through the project's route, and the landing tick that watches
//!   the request.
//! - [`red_batch`]: what a red Merge gate of a Batch asks for, and the acts it takes.
//! - [`lane`]: the landing check that reads a Story's Risk lane from its real diff.
//! - [`shaping_lane`]: the guess at a Story's Risk lane from the paths it names, made before the landing
//!   check reads the real diff.
//! - [`shaping_run`]: the tick of unattended Shaping (ADR 55): the steps that need no session, and the
//!   session the open Stage needs.
//! - [`landing_port`]: the real git, forge and shell behind [`batch::LandingPort`].
//! - [`apply`]: the write of each [`rules::Action`], and the tick that runs plan then apply.

pub mod apply;
pub mod batch;
pub mod landing_port;
pub mod lane;
pub mod red_batch;
pub mod rules;
pub mod shaping_lane;
pub mod shaping_run;
pub mod snapshot;
