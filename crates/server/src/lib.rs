//! The Void server library — exposes modules so integration tests in
//! `tests/` can exercise handlers against a real database.

pub mod app;
pub mod auth;
pub mod config;
pub mod ratelimit;
pub mod version;
pub mod ws;
