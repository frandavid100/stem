#![cfg_attr(windows, windows_subsystem = "windows")]
#[path = "../gnome/mod.rs"]
mod gnome;

fn main() -> gtk::glib::ExitCode {
    stem::system::prepare();
    gnome::run()
}
