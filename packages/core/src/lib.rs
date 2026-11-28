//! Flywheel domain crate: schema, persistence, and the store-of-record write path.
//!
//! Owns the SQLite connection exclusively (no other crate in this workspace opens the
//! database file directly, per `ARCHITECTURE.md` Anti-Pattern 3 and D-03).

pub mod autopilot;
pub mod branch;
pub mod check_runner;
pub mod context_packet;
pub mod credentials;
pub mod db;
pub mod destructive;
pub mod domain;
pub mod environment;
pub mod forge;
pub mod git;
pub mod git_facts;
pub mod git_hooks;
pub mod git_identity;
pub mod git_retry;
pub mod git_tick;
pub mod ids;
pub mod issue_forge;
pub mod launch;
pub mod login_path;
pub mod marker;
pub mod notice;
pub mod permission_pattern;
pub mod proc;
pub mod query;
pub mod ranking;
pub mod roadmap_packet;
pub mod runtime_protocol;
pub mod schema_classification;
pub mod session_log;
pub mod shaping_packet;
pub mod shim;
pub mod timestamp;
pub mod worktree_include;
