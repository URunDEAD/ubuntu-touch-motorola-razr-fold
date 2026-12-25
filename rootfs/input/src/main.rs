//! Passes on input that Ubuntu Touch does not understand by itself.
//!
//! usage: `blanc-input pen [event device]`, `blanc-input pen-off`, `blanc-input wake`,
//! `blanc-input search-key` or `blanc-input backlight`

mod backlight;
mod evdev;
mod pen;
mod search;
mod wake;

fn main() {
    let mut args = std::env::args().skip(1);
    let result = match args.next().as_deref() {
        Some("pen") => pen::run(args.next()),
        Some("pen-off") => pen::off(),
        Some("wake") => wake::run(),
        Some("search-key") => search::run(),
        Some("backlight") => backlight::run(),
        _ => {
            eprintln!("usage: blanc-input pen [event device] | pen-off | wake | search-key | backlight");
            std::process::exit(2);
        }
    };
    if let Err(e) = result {
        eprintln!("failed: {e}");
        std::process::exit(1);
    }
}
