#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    if let Err(error) = desktop_organizer::platform::launch() {
        desktop_organizer::platform::report_error(error.as_ref());
        std::process::exit(1);
    }
}
