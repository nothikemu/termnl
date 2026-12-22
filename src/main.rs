//! termnl: a tiling terminal multiplexer that runs inside any terminal.

// Drawing helpers land before the code that uses them (milestones 2-5).
// TODO(milestone 5): remove this allow.
#![allow(dead_code)]

mod app;
mod command;
mod config;
mod error;
mod frame;
mod input;
mod keys;
mod layout;
mod notify;
mod pane;
mod render;
mod runner;
mod theme;
mod tty;
mod workspace;

fn main() {
    if let Err(e) = runner::run_local() {
        eprintln!("termnl: {e}");
        std::process::exit(1);
    }
}
