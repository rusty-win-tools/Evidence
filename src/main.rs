#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod review;
mod search;
mod source;
#[cfg(test)]
mod tests;

fn main() {
    pulse_ui::run("Evidence", app::Evidence::new);
}
