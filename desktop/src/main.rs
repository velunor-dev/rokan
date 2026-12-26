#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

fn main() {
    #[cfg(windows)]
    if std::env::args()
        .skip(1)
        .any(|arg| matches!(arg.as_str(), "--smoke" | "--smoke-real" | "--perf" | "--glyphs" | "--shot"))
    {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
    match rokan_desktop::parse_args(std::env::args().skip(1)) {
        Ok(args) => rokan_desktop::run(args),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(2);
        }
    }
}
