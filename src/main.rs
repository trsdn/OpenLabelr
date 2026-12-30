mod ai;
mod apple;
mod cli;
mod code;
mod edit;
mod gui;
mod history;
mod lbx;
mod library;
mod menu;
mod mcp;
mod model;
mod numbers;
mod ops;
mod print;
mod render;
mod settings;
mod suggest;
mod symbols;
mod update;

use clap::Parser;

fn main() {
    let mut cli = cli::Cli::parse();
    let result = match cli.command.take() {
        Some(command) => cli::run(cli, command),
        None => gui::run(cli.start_text),
    };
    if let Err(e) = result {
        eprintln!("Fehler: {e:#}");
        std::process::exit(1);
    }
}
