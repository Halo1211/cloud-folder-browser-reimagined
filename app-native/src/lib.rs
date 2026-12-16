//! Native egui shell for Cloud Folder Browser Reimagined.

pub mod app;
pub mod backend;
pub mod changed_only;
pub mod credential_broker;
pub mod error;
pub mod events;
pub mod format;
pub mod model;
pub mod paths;
pub mod service;
pub mod theme;
pub mod ui;
pub mod widgets;

#[cfg(test)]
#[path = "backend_tests.rs"]
mod backend_tests;
