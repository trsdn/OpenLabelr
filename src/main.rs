mod ai;
mod cli;
mod gui;
mod lbx;
mod library;
mod mcp;
mod model;
mod ops;
mod print;
mod render;
mod settings;

use clap::Parser;

fn main() {
    let mut cli = cli::Cli::parse();
    let result = match cli.command.take() {
        Some(command) => cli::run(cli, command),
        None => gui::run(),
    };
    if let Err(e) = result {
        eprintln!("Fehler: {e:#}");
        std::process::exit(1);
    }
}
