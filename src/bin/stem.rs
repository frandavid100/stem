#![cfg_attr(windows, windows_subsystem = "windows")]
#[path = "../gnome/mod.rs"]
mod gnome;

fn main() -> gtk::glib::ExitCode {
    stem::memory::prepare();
    stem::system::prepare();
    stem::graphics::choose_renderer();
    gnome::run()
}
