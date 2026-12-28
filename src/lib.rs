//! Skola Qyal: coding agent da terminale. Jyaq pensa e risponde, Kimih lo segue.

pub mod agent;
pub mod app;
pub mod commands;
pub mod jyaq;
pub mod kimih;
pub mod media;
pub mod net;
pub mod plain;
pub mod screen;
pub mod shell;
pub mod store;
pub mod tools;
pub mod tui;
pub mod ui;

pub const VERSION: &str = "1.0.0";

pub fn run() -> Result<(), String> {
    app::run()
}
