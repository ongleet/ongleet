#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
fn main() {
    ongleet::launch(ongleet::system::services());
}
