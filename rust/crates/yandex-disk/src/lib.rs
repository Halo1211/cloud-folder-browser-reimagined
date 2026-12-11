//! Async client for the Yandex Disk REST API.

mod client;
pub mod models;

pub use client::{ClientError, RestClient};
