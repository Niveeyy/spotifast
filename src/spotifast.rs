//! Spotifast desktop command.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod entrypoint;

fn main() -> eframe::Result<()> {
    let result = entrypoint::run();
    // Nothing of this copy runs any more, so the one it installed can.
    spotifast::updates::setup::start_next();
    result
}
