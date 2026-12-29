#[path = "../gnome/mod.rs"]
mod gnome;

fn main() -> gtk::glib::ExitCode {
    gnome::run()
}
