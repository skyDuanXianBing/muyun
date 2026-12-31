// The opt-in window_probe example supplies the only implementation. No
// clocks, samples, or instrumentation branches in the shipped executable.
#[cfg(target_os = "macos")]
macro_rules! probe_frame {
    ($($tokens:tt)*) => {};
}
#[cfg(target_os = "macos")]
mod platform;
#[cfg(target_os = "macos")]
mod pty;
#[cfg(target_os = "macos")]
mod vt;

#[cfg(target_os = "macos")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    if platform::run().is_err() {
        eprintln!("Desktop startup failed.");
        std::process::exit(1)
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("Desktop requires macOS.");
    std::process::exit(1);
}
