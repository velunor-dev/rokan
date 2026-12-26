//! Measure retained replay state after hostile output. Keep this test alone in its binary
//! because the allocator counts globally. Test feature unification enables std in rokan-vte,
//! unlike the shipped agent. Sampling after the long OSC misses peak use.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering};

use rokan_agent::session::modes::Screen;

struct Counting;

static LIVE: AtomicIsize = AtomicIsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE.fetch_add(layout.size() as isize, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size() as isize, Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        LIVE.fetch_add(new_size as isize - layout.size() as isize, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

struct Session {
    screen: Screen,
    fed: u64,
}

impl Session {
    fn feed(&mut self, bytes: &[u8]) {
        let Session { screen, fed } = self;
        screen.feed(bytes, &mut |main| *fed += main.len() as u64);
        self.screen.prune(self.fed.saturating_sub(WINDOW));
    }
}

const WINDOW: u64 = 16 << 10;

#[test]
fn hostile_sequences_do_not_grow_the_tracker() {
    let mut session = Session {
        screen: Screen::new(4 << 10),
        fed: 0,
    };
    session.screen.resize(80, 24);
    let sgr = format!("\x1b[1;4;{}m", ["38;2;65535;65535;65535"; 6].join(";"));
    let colon = format!("\x1b[{}m", ["4:3:65535:1"; 8].join(";"));
    let private = format!("\x1b[?{}h", ["2004;1000;1006;1004;1;25;7;1015"; 4].join(";"));
    let over = format!("\x1b[{}m", ["1"; 40].join(";"));
    let main = [
        sgr.as_bytes(),
        colon.as_bytes(),
        private.as_bytes(),
        over.as_bytes(),
        "row 中文 \x1b(0lqqk\x1b(B\r\n".as_bytes(),
    ]
    .concat();
    let alternate = [&main[..], b"\x1b[?1049l\x1b[?1049h"].concat();
    let chunk = vec![b'x'; 64 << 10];
    for (screen, hostile, switch) in [("main", &main, &b"\x1b[?1049l"[..]), ("alternate", &alternate, b"\x1b[?1049h")] {
        session.feed(switch);
        for _ in 0..500 {
            session.feed(hostile);
        }
        let before = LIVE.load(Ordering::SeqCst);
        for _ in 0..2_000 {
            session.feed(hostile);
        }
        session.feed(switch);
        session.feed(b"\x1b]0;");
        for _ in 0..64 {
            session.feed(&chunk);
        }
        let after = LIVE.load(Ordering::SeqCst);
        println!("{screen}: {} bytes more after the hostile sequences", after - before);
        assert!(after - before <= 4096, "{screen}: {} bytes more", after - before);
        session.feed(b"\x07\r\n");
    }
    assert!(session.screen.tracker().checkpoints().count() <= (WINDOW / (4 << 10)) as usize + 1);
}
