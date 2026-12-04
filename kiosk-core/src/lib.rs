//! Healing Hideaway kiosk booking logic.
//!
//! - [`domain`]: shared types, serialized to the UI in camelCase.
//! - [`availability`]: Lindsey's schedule and slot math.
//! - [`store`]: in-memory data plus the booking rules.
//! - [`staff`]: staff PIN gate for staff-only actions.
//!
//! Nothing here reads the clock: callers pass `now`, so every rule is testable.

pub mod availability;
pub mod domain;
pub mod error;
pub mod mssql;
pub mod staff;
pub mod store;

pub use error::{StoreError, Result};
