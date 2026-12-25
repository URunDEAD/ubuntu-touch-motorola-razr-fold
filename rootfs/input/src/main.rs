//! Passes on input that Ubuntu Touch does not understand by itself.
//!
//! usage: `blanc-input pen [event device]`, `blanc-input wake` or `blanc-input backlight`

mod backlight;
mod evdev;
mod pen;
mod wake;

fn main() {
    let mut args = std::env::args().skip(1);
    let result = match args.next().as_deref() {
        Some("pen") => pen::run(args.next()),
        Some("wake") => wake::run(),
        Some("backlight") => backlight::run(),
        _ => {
            eprintln!("usage: blanc-input pen [event device] | wake | backlight");
            std::process::exit(2);
        }
    };
    if let Err(e) = result {
        eprintln!("failed: {e}");
        std::process::exit(1);
    }
}
