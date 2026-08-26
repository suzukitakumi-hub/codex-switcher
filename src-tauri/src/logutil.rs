//! Panic-free diagnostic logging.

use std::io::Write;

/// Write a diagnostic line without ever panicking.
///
/// On Windows the release binary is built with `windows_subsystem = "windows"`,
/// so it has no console and no valid stdout/stderr handle. `println!` and
/// `eprintln!` unwrap the failed write and panic — which is survivable inside a
/// spawned task but kills the whole app when it happens on the main thread
/// (notably in Tauri's `setup` hook). Anything that can run at startup must use
/// this instead.
pub fn diag(args: std::fmt::Arguments<'_>) {
    let _ = writeln!(std::io::stderr(), "{args}");
}

/// `diag!` mirrors `println!`'s formatting but silently drops write errors.
#[macro_export]
macro_rules! diag {
    ($($arg:tt)*) => {{
        $crate::logutil::diag(format_args!($($arg)*));
    }};
}
