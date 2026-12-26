// Isolate the descriptor count from other PTY tests.
#![cfg(all(unix, feature = "local-pty"))]

use rokan_term::event::WindowSize;
use rokan_term::tty::{self, Options, Shell};

#[test]
fn failed_spawns_release_the_signal_pipe() {
    let options = Options {
        shell: Some(Shell::new("/dev/null/invalid-shell".into(), vec![])),
        ..Options::default()
    };
    let size = WindowSize {
        num_lines: 24,
        num_cols: 80,
        cell_width: 8,
        cell_height: 16,
    };
    let fail = || {
        let error = tty::new(&options, size, 0).err().unwrap();
        assert!(error.to_string().contains("Failed to spawn command"));
    };
    let open = || (0..256).filter(|&fd| unsafe { libc::fcntl(fd, libc::F_GETFD) } >= 0).count();
    fail();
    let before = open();
    for _ in 0..8 {
        fail();
    }
    assert_eq!(open(), before);
}
