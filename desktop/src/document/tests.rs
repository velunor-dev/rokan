use super::{
    highlight::{Paint, spans},
    text::PARTS,
    window::{Body, DocumentWindow},
    *,
};
use crate::{
    bridge::{draw, lock_hidden, poll_within, scroll, wait_until},
    shell::tests::{click, shutdown},
    shot::press,
    ui,
};
use futures::executor::block_on;
use gpui_kit::{
    EntityInputHandler as _, TestAppContext, VisualTestContext,
    base::input::{Copy, Cut, InputEdit, MoveToEnd, MoveToStart, Paste, Point, Rope, RopeExt as _},
    test::TestWindowExt as _,
};
use rokan_app::{
    app::App as Core,
    backend::mock::{MockEntry, MockScenario, SHOWCASE_HOSTS},
    documents::{Document, DocumentProblem, DocumentStatus},
    i18n::{label_args, t},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

const DIR: &str = "/etc/nginx/conf.d";
const CONF: &str = "example.conf";
const LOGS: &str = "/var/log/nginx";
const LINE: usize = 64;

struct Desk<'a> {
    store: Entity<Store>,
    core: Arc<Core>,
    session: String,
    main: &'a mut VisualTestContext,
}

struct Pane {
    view: gpui_kit::WeakEntity<DocumentWindow>,
    cx: VisualTestContext,
}

impl<'a> Desk<'a> {
    fn new(cx: &'a mut TestAppContext) -> Self {
        let (store, _, main) = crate::shell::tests::open(cx, MockScenario::Showcase);
        let core = store.read_with(main, |s, _| s.core().clone());
        let session = core.sessions().connect(SHOWCASE_HOSTS[0].to_string());
        wait_until(main, |_| block_on(core.files().open(session.clone())).is_ok());
        Self { store, core, session, main }
    }

    fn file(&self, dir: &str, name: &str) -> (FilesPlace, String) {
        let files = self.core.files();
        block_on(files.go(self.session.clone(), dir.into())).unwrap();
        let rows = files.rows(self.session.clone(), 0, 100).rows;
        let row = rows.into_iter().find(|row| row.name == name).unwrap().id;
        (files.focused_state(None).place.unwrap(), row)
    }

    fn document(&self, dir: &str, name: &str) -> Arc<Document> {
        let (place, row) = self.file(dir, name);
        self.core.documents().open(place, row).unwrap()
    }

    fn put(&self, name: &str, text: String) {
        let document = self.document(DIR, name);
        poll_within(Duration::from_secs(30), || document.state().status == DocumentStatus::Ready);
        document.edited(1);
        assert!(block_on(document.save(1, text, true)));
        document.close()
    }

    fn stored(&self, name: &str) -> String {
        let document = self.document(DIR, name);
        poll_within(Duration::from_secs(30), || document.state().status == DocumentStatus::Ready);
        let revision = document.state().revision;
        let text = (0..).map_while(|piece| document.text(revision, piece)).map(|piece| piece.text).collect();
        document.close();
        text
    }

    fn place(&self, path: &str, mode: u32) {
        let entry = MockEntry::File { size: 640, modified: 1, mode };
        assert!(self.core.mock_put(SHOWCASE_HOSTS[0].to_string(), path.into(), entry))
    }

    fn show(&mut self, dir: &str, name: &str) -> Pane {
        let (place, row) = self.file(dir, name);
        let id = self.core.documents().open(place.clone(), row.clone()).unwrap().id();
        let (store, main) = (self.store.clone(), self.main.update(|w, _| w.window_handle()));
        self.main.update(|_, cx| open(place, row, store, main, cx)).unwrap();
        self.main.run_until_parked();
        let window = self.main.read(|cx| cx.global::<Windows>().0[&id].unwrap());
        let mut cx = VisualTestContext::from_window(window, self.main);
        cx.update(|w, _| w.activate_window());
        let view = cx.update(|w, cx| root(w, cx).unwrap().downgrade());
        let mut pane = Pane { view, cx };
        pane.until(|s| s.state.status != DocumentStatus::Loading && (!s.state.partial || !s.loaded.parts.is_empty()));
        pane
    }

    fn unlock(&mut self) {
        block_on(self.core.unlock("temporary-password".into()));
        wait_until(self.main, |cx| self.store.read_with(cx, |s, _| !s.boot().lock.locked))
    }

    fn lock(&mut self) {
        block_on(self.core.set_password(None, "temporary-password".into())).unwrap();
        lock_hidden(&self.store, self.main)
    }
}

impl Pane {
    fn read<T>(&mut self, read: impl FnOnce(&DocumentWindow, &App) -> T) -> T {
        self.view.read_with(&self.cx, read).unwrap()
    }

    fn update<T>(&mut self, update: impl FnOnce(&mut DocumentWindow, &mut Window, &mut gpui_kit::Context<DocumentWindow>) -> T) -> T {
        let view = self.view.upgrade().unwrap();
        self.cx.update(|w, cx| view.update(cx, |s, cx| update(s, w, cx)))
    }

    fn until(&mut self, mut done: impl FnMut(&DocumentWindow) -> bool) {
        let view = self.view.clone();
        wait_until(&mut self.cx, |cx| view.read_with(cx, |s, _| done(s)).unwrap());
        draw(&mut self.cx)
    }

    fn text(&mut self) -> String {
        self.read(|s, cx| s.editor.read(cx).text().to_string())
    }

    fn select(&mut self, range: std::ops::Range<usize>) {
        self.update(|s, _, cx| s.editor.update(cx, |e, cx| e.set_selected_range(range, cx)))
    }

    fn selected(&mut self) -> String {
        self.read(|s, cx| s.editor.read(cx).selected_text().to_string())
    }

    fn clipboard(&self) -> Option<String> {
        self.cx.read_from_clipboard().and_then(|item| item.text())
    }

    fn typed(&mut self, text: &str) {
        self.cx.simulate_input(text);
        draw(&mut self.cx)
    }

    fn has(&mut self, id: &'static str) -> bool {
        draw(&mut self.cx);
        self.cx.update(|w, _| w.try_find(id).is_some())
    }

    fn warned(&mut self) -> bool {
        draw(&mut self.cx);
        self.cx.debug_bounds("warning-message").is_some()
    }

    fn shows(&mut self, id: &'static str) {
        crate::bridge::poll_until(|| self.has(id))
    }

    fn close(&mut self) {
        assert!(!self.cx.simulate_close());
        draw(&mut self.cx)
    }

    fn leave(&mut self) {
        self.update(|s, w, cx| s.close(w, cx));
        assert!(self.closed())
    }

    fn discard(&mut self) {
        self.close();
        let button = self.cx.update(|w, _| w.find("document-discard").bounds().center());
        self.cx.simulate_click(button, Default::default());
        assert!(self.closed())
    }

    fn closed(&mut self) -> bool {
        self.cx.run_until_parked();
        TestAppContext::update(&self.cx, |_| ()); // lets go of what the last update still held
        self.view.upgrade().is_none()
    }

    fn top(&mut self) -> (usize, String) {
        self.read(|s, cx| {
            let e = s.editor.read(cx);
            let rows = e.visible_row_range().unwrap();
            (rows.len(), e.text().slice_line(rows.start).to_string())
        })
    }
}

fn numbers(text: &str) -> Vec<u64> {
    let number = |line: &str| line.split('/').nth(2).unwrap()[..15].parse().unwrap();
    text.lines().map(number).collect()
}

#[gpui_kit::test]
fn a_file_has_one_window(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    let before = desk.main.windows().len();
    let mut pane = desk.show(DIR, CONF);
    assert_eq!(pane.cx.window_title().as_deref(), Some(CONF));
    desk.show(DIR, CONF);
    assert_eq!(desk.main.windows().len(), before + 1);
    let mut other = desk.show(DIR, "legacy.conf");
    assert_eq!(desk.main.windows().len(), before + 2);
    assert_eq!(pane.text(), other.text());
    pane.leave();
    assert_eq!(desk.main.windows().len(), before + 1);
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn a_long_file_is_put_together_and_saved_from_its_own_window(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    let long = (0..200_000).map(|n| format!("key_{n}: 值\n")).collect::<String>();
    desk.put(CONF, long.clone());
    let mut pane = desk.show(DIR, CONF);
    pane.until(|s| s.state.editable);
    assert!(pane.read(|s, _| s.state.pieces) > 1);
    assert!(pane.text() == long);
    let mut other = desk.show(DIR, "legacy.conf");
    let legacy = other.text();
    pane.cx.update(|w, _| w.activate_window());
    pane.cx.simulate_keystrokes("secondary-z");
    assert!(pane.text() == long, "loading left an undo step");
    pane.typed("a");
    assert!(pane.has("document-unsaved"));
    other.cx.update(|w, _| w.activate_window());
    other.typed("b");
    desk.main.update(|w, _| w.activate_window());
    desk.main.simulate_keystrokes("secondary-s");
    draw(desk.main);
    assert!(pane.read(|s, _| s.state.dirty) && other.read(|s, _| s.state.dirty));
    other.cx.update(|w, _| w.activate_window());
    other.cx.simulate_keystrokes("secondary-s");
    other.until(|s| !s.state.dirty);
    assert!(pane.read(|s, _| s.state.dirty));
    assert!(!other.has("document-unsaved"));
    other.leave();
    assert_eq!(desk.stored("legacy.conf"), format!("b{legacy}"));
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn a_save_asked_for_during_another_takes_the_text_after_it(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    let mut pane = desk.show(DIR, CONF);
    let before = pane.text();
    pane.typed("1");
    assert!(desk.core.mock_hold("files_replace".into()));
    let calls = desk.core.mock_calls("files_replace".into());
    pane.cx.simulate_keystrokes("secondary-s");
    pane.until(|s| s.state.saving);
    pane.typed("2");
    pane.cx.simulate_keystrokes("secondary-s secondary-s");
    pane.typed("3");
    assert!(desk.core.mock_release("files_replace".into()));
    pane.until(|s| !s.state.dirty && !s.state.saving);
    assert_eq!(desk.core.mock_calls("files_replace".into()), calls + 2);
    pane.leave();
    assert_eq!(desk.stored(CONF), format!("123{before}"));
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn changes_given_up_from_the_keyboard_leave_no_trace(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    let mut pane = desk.show(DIR, CONF);
    let before = pane.text();
    pane.typed("x");
    pane.close();
    for _ in 0..4 {
        press("tab", &mut pane.cx);
        if pane.cx.update(|w, _| w.find("document-discard").focused() == Some(true)) {
            break;
        }
    }
    assert!(ui::keyboard_focus());
    pane.cx.update(|w, cx| w.press("enter", cx));
    assert!(pane.closed());
    assert!(!ui::keyboard_focus());
    assert_eq!(desk.stored(CONF), before);
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn a_press_on_a_button_leaves_the_keyboard_in_the_text(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    let mut pane = desk.show(DIR, CONF);
    let before = pane.text();
    let press = |pane: &mut Pane, id: &str, beside: f32| {
        draw(&mut pane.cx);
        let at = pane.cx.update(|w, _| w.find(id.to_owned()).bounds().center());
        pane.cx.simulate_click(gpui_kit::point(at.x - px(beside), at.y), Default::default());
        draw(&mut pane.cx)
    };
    pane.typed("1");
    press(&mut pane, "document-save", 0.);
    pane.typed("2");
    press(&mut pane, "document-wrap", 0.);
    pane.typed("3");
    press(&mut pane, "document-wrap", 120.);
    pane.typed("4");
    assert_eq!(pane.text(), format!("1234{before}"));
    crate::shot::press("tab", &mut pane.cx);
    assert!(pane.text().len() > before.len() + 4, "Tab indents");
    pane.cx.simulate_keystrokes("secondary-f");
    pane.typed("loc");
    press(&mut pane, &t("ui-search-next"), 0.);
    pane.typed("ation");
    assert_eq!(pane.read(|s, cx| s.panel.as_ref().unwrap().input.read(cx).text().to_string()), "location");
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn an_undo_stops_at_a_save(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    desk.put(CONF, "line\n".repeat(400));
    let mut pane = desk.show(DIR, CONF);
    let before = pane.text();
    pane.typed("1");
    pane.update(|s, _, cx| s.editor.update(cx, |e, cx| e.set_scroll_y_f64(-600., cx)));
    draw(&mut pane.cx);
    let shown = |pane: &mut Pane| pane.read(|s, cx| (s.editor.read(cx).selections(), s.editor.read(cx).scroll_y_f64()));
    let place = shown(&mut pane);
    assert!(place.1 < 0.);
    pane.cx.simulate_keystrokes("secondary-s");
    pane.until(|s| !s.state.dirty && !s.state.saving);
    assert_eq!(shown(&mut pane), place, "a save moves what is on screen");
    pane.typed("2");
    pane.select(0..2);
    pane.cx.simulate_keystrokes("secondary-s");
    pane.until(|s| !s.state.dirty && !s.state.saving);
    pane.typed("3");
    for left in ["12", "1", ""] {
        pane.cx.simulate_keystrokes("secondary-z");
        assert_eq!(pane.text(), format!("{left}{before}"))
    }
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn a_change_on_the_host_has_three_answers(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    let original = desk.stored(CONF);
    for answer in ["ui-transfers-conflict-skip", "ui-transfers-conflict-overwrite", "document-reload"] {
        desk.put(CONF, original.clone());
        let mut pane = desk.show(DIR, CONF);
        pane.typed("x");
        desk.place(&format!("{DIR}/{CONF}"), 0o644);
        pane.cx.simulate_keystrokes("secondary-s");
        pane.shows(answer);
        assert!(pane.read(|s, _| matches!(s.state.problem, Some(DocumentProblem::Changed { .. }))));
        click(&mut pane.cx, answer);
        match answer {
            "ui-transfers-conflict-skip" => {
                pane.until(|s| s.state.problem.is_none());
                assert!(pane.read(|s, _| s.state.dirty));
                pane.discard()
            }
            "ui-transfers-conflict-overwrite" => {
                pane.until(|s| !s.state.dirty);
                pane.leave();
                assert_eq!(desk.stored(CONF), format!("x{original}"))
            }
            _ => {
                press("escape", &mut pane.cx);
                assert!(pane.text().starts_with('x'));
                click(&mut pane.cx, answer);
                crate::shot::finish_frames(&mut pane.cx);
                click(&mut pane.cx, "dialog-confirm");
                pane.until(|s| !s.state.dirty && s.state.editable);
                assert_eq!(numbers(&pane.text()).len(), 640 / LINE);
                pane.leave()
            }
        }
    }
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn the_answers_wait_for_the_save_that_asks(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    let mut pane = desk.show(DIR, CONF);
    pane.typed("x");
    desk.place(&format!("{DIR}/{CONF}"), 0o644);
    assert!(desk.core.mock_hold("files_replace".into()));
    pane.cx.simulate_keystrokes("secondary-s");
    pane.until(|s| s.state.saving);
    let document = pane.read(|s, _| s.document.clone());
    assert!(desk.core.mock_release("files_replace".into()));
    poll_within(Duration::from_secs(30), || document.state().problem.is_some());
    let store = desk.store.clone();
    // Drawn before the window hears that the save has ended.
    pane.cx.update(|_, cx| store.update(cx, |_, cx| cx.notify()));
    let early = pane.cx.update(|w, cx| {
        w.draw(cx).clear(cx);
        w.try_find("ui-transfers-conflict-overwrite").is_some()
    });
    assert!(!early, "an answer now would be dropped with the save that failed");
    pane.shows("ui-transfers-conflict-overwrite");
    click(&mut pane.cx, "ui-transfers-conflict-overwrite");
    pane.until(|s| !s.state.dirty);
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn a_file_that_cannot_be_written_has_no_save(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    desk.place(&format!("{DIR}/fixed.log"), 0o444);
    block_on(desk.core.files().refresh(desk.session.clone())).unwrap();
    let mut pane = desk.show(DIR, "fixed.log");
    pane.until(|s| s.state.read_only.is_some());
    assert!(!pane.has("document-save") && pane.has("document-find"));
    let before = pane.text();
    pane.typed("x");
    assert_eq!(pane.text(), before);
    let mut binary = desk.show("/usr/local/bin", "app");
    assert_eq!(binary.read(|s, _| s.body), Body::Binary);
    assert!(binary.has("document-external") && binary.has("document-download") && !binary.has("document-save"));
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn closing_asks_about_changes(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    let original = desk.stored(CONF);
    let mut pane = desk.show(DIR, CONF);
    pane.typed("1");
    pane.close();
    assert!(pane.cx.debug_bounds("sheet-scrim").is_some());
    pane.cx.simulate_keystrokes("secondary-f");
    assert!(pane.read(|s, _| s.panel.is_none()), "the question keeps the keys");
    press("escape", &mut pane.cx);
    assert!(!pane.closed() && !pane.has("document-discard"));
    pane.typed("2");
    assert_eq!(pane.text(), format!("12{original}"), "the editor takes the keys again");
    desk.core.mock_fail_next("files_replace".into());
    pane.close();
    press("enter", &mut pane.cx);
    pane.shows("ui-retry");
    assert!(!pane.closed(), "a failed save keeps the window");
    pane.cx.simulate_keystrokes("secondary-w");
    crate::shot::finish_frames(&mut pane.cx);
    pane.cx.simulate_keystrokes("enter");
    wait_until(desk.main, |_| pane.closed());
    assert_eq!(desk.stored(CONF), format!("12{original}"));
    let mut pane = desk.show(DIR, CONF);
    pane.typed("3");
    let view = pane.view.entity_id();
    pane.discard();
    assert!(!desk.main.read(|cx| ui::shows_dialog(view, cx)));
    assert_eq!(desk.stored(CONF), format!("12{original}"));
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn a_lock_hides_everything_and_keeps_the_changes(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    let mut pane = desk.show(DIR, CONF);
    pane.cx.simulate_accessibility_activation();
    let original = pane.text();
    pane.typed("mark");
    pane.cx.simulate_keystrokes("secondary-f");
    let tree = |pane: &mut Pane| {
        draw(&mut pane.cx);
        pane.cx.update(|w, _| w.debug_a11y_tree_json()).unwrap()
    };
    assert!(tree(&mut pane).contains(CONF));
    let selection = |pane: &mut Pane| pane.read(|s, cx| s.editor.read(cx).selected_range());
    pane.select(1..3);
    pane.close();
    desk.lock();
    pane.until(|s| s.body == Body::Locked);
    let shown = tree(&mut pane);
    for text in [CONF, DIR, "server_name", "mark", &t("document-find"), &t("document-discard"), "UTF-8"] {
        assert!(!shown.contains(text), "{text}")
    }
    assert!(shown.contains(&t("ui-lock-title")));
    assert_eq!(pane.cx.window_title().as_deref(), Some("Rokan"));
    pane.typed("lost");
    pane.cx.update(|_, cx| ui::clipboard::copy("clip".into(), cx));
    pane.cx.dispatch_action(Copy);
    pane.cx.dispatch_action(Cut);
    pane.cx.dispatch_action(Paste);
    assert_eq!(pane.clipboard().as_deref(), Some("clip"));
    pane.cx.simulate_keystrokes("secondary-s secondary-f secondary-z");
    pane.close();
    assert!(!pane.closed() && !pane.has("document-discard"));
    desk.unlock();
    pane.until(|s| s.body == Body::Text);
    assert_eq!(pane.cx.window_title().as_deref(), Some(CONF));
    assert_eq!(pane.text(), format!("mark{original}"));
    assert!(pane.read(|s, _| s.state.dirty && s.panel.is_none()));
    assert_eq!(selection(&mut pane), 1..3);
    pane.select(4..4);
    pane.typed("er");
    assert_eq!(pane.text(), format!("marker{original}"));
    pane.cx.simulate_keystrokes("secondary-z secondary-z");
    assert_eq!(pane.text(), original);
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn one_long_line_opens_quickly(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    desk.put(CONF, "x".repeat(1 << 20));
    let start = Instant::now();
    let mut pane = desk.show(DIR, CONF);
    pane.until(|s| s.state.editable);
    let took = start.elapsed();
    assert_eq!(pane.text().len(), 1 << 20);
    assert!(took < Duration::from_secs(1), "{took:?}");
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn a_large_file_is_read_in_parts_that_meet(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    let mut pane = desk.show(LOGS, "access.log");
    assert!(!pane.has("document-save") && pane.has("document-position"));
    let middle = pane.cx.update(|w, _| w.viewport_size() / 2.);
    let middle = point(middle.width, middle.height);
    let mut seen = 0;
    for down in [true, false] {
        let mut reads = 0;
        while reads < 40 {
            let (last, before) = pane.read(|s, _| (s.loaded.parts.back().unwrap().end, s.loaded.parts[0].start));
            let line = pane.read(|s, cx| s.editor.read(cx).line_height().unwrap());
            let (rows, at) = pane.top();
            let at = numbers(&at)[0];
            // Half a screen short of the edge, so that the next part comes.
            let step = pane.read(|s, cx| {
                let e = s.editor.read(cx);
                let shown = e.visible_row_range().unwrap();
                if down { e.text().lines_len() - shown.end } else { shown.start }.saturating_sub(rows / 2)
            });
            scroll(&mut pane.cx, middle, 0., f32::from(line) * step as f32 * if down { -1. } else { 1. });
            let moved = if down { at + step as u64 } else { at - step as u64 };
            assert_eq!(numbers(&pane.top().1)[0], moved, "part {reads}");
            if !down && before == 0 {
                break;
            }
            pane.until(|s| s.loaded.parts.back().unwrap().end != last || s.loaded.parts[0].start != before);
            assert_eq!(numbers(&pane.top().1)[0], moved, "the view moved at part {reads}");
            let (text, held, start, above) = pane.read(|s, cx| {
                let start = s.loaded.parts[0].start;
                (s.editor.read(cx).text().to_string(), s.loaded.parts.len(), start, s.loaded.above)
            });
            let lines = numbers(&text);
            assert!(held <= PARTS && lines.windows(2).all(|pair| pair[0] + 1 == pair[1]));
            assert_eq!((lines[0], above), (start / LINE as u64, Some(start / LINE as u64)));
            seen = seen.max(*lines.last().unwrap());
            reads += 1
        }
    }
    assert!(seen > 30 * 1024 * 1024 / LINE as u64);
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn a_large_file_jumps_and_finds(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    let mut pane = desk.show(LOGS, "access.log");
    let size = pane.read(|s, _| s.state.size);
    pane.cx.simulate_keystrokes("secondary-g");
    pane.typed("50%");
    press("enter", &mut pane.cx);
    pane.until(|s| s.loaded.seek.is_none() && s.panel.is_none());
    let half = size / 2 / LINE as u64;
    assert!(numbers(&pane.top().1)[0].abs_diff(half) <= 1);
    assert_eq!(pane.read(|s, _| s.loaded.above), None, "nothing counts the lines here");
    pane.cx.simulate_keystrokes("secondary-f");
    let query = format!("{:015}", half + 40_000);
    pane.typed(&query);
    press("enter", &mut pane.cx);
    pane.until(|s| s.loaded.seek.is_none());
    assert_eq!(pane.selected(), query);
    let view = pane.view.upgrade().unwrap();
    assert!(
        pane.cx.update(|w, cx| view.read(cx).editor.read(cx).has_selection_focus(w, cx)),
        "the match is not drawn"
    );
    drop(view);
    let (rows, top) = pane.top();
    assert!((1..rows as u64).contains(&(half + 40_000 - numbers(&top)[0])));
    press("enter", &mut pane.cx);
    pane.read(|s, cx| {
        let panel = s.panel.as_ref().unwrap();
        assert!(s.loaded.seek.is_some(), "the field keeps the keys for the next one");
        assert!(panel.with.is_none() && ui::input_value(&panel.input, cx) == query.as_str())
    });
    pane.until(|s| s.loaded.seek.is_none());
    let above = format!("{:015}", half + 39_998);
    for text in [&above, &query] {
        pane.cx.simulate_keystrokes("secondary-a");
        pane.typed(text)
    }
    press("enter", &mut pane.cx);
    pane.until(|s| s.loaded.seek.is_none());
    assert_eq!(
        pane.read(|s, _| s.panel.as_ref().unwrap().problem.clone()),
        None,
        "the same query again starts from the screen"
    );
    assert_eq!(pane.selected(), query);
    pane.cx.simulate_keystrokes("secondary-a");
    pane.typed(&above);
    press("enter", &mut pane.cx);
    pane.until(|s| s.loaded.seek.is_none());
    assert_eq!(pane.selected(), above, "another query starts from the screen");
    pane.cx.simulate_keystrokes("secondary-f");
    assert!(pane.read(|s, _| s.loaded.found.is_some()), "the next one follows this match");
    pane.select(0..5);
    pane.cx.simulate_keystrokes("secondary-f");
    assert!(pane.read(|s, _| s.loaded.found.is_none()), "a query taken from the text is another one too");
    pane.cx.simulate_keystrokes("escape");
    pane.cx.dispatch_action(MoveToStart);
    pane.until(|s| s.loaded.seek.is_none() && s.loaded.position == 0);
    pane.cx.update(|w, cx| {
        w.dispatch_action(Box::new(MoveToEnd), cx);
        w.dispatch_action(Box::new(MoveToStart), cx)
    });
    pane.until(|s| s.loaded.seek.is_none());
    assert_eq!(pane.read(|s, _| s.loaded.parts[0].start), 0, "the last jump wins");
    pane.cx.dispatch_action(MoveToEnd);
    pane.until(|s| s.loaded.seek.is_none());
    assert_eq!(pane.read(|s, _| s.loaded.parts.back().unwrap().end), size);
    desk.lock();
    pane.until(|s| s.body == Body::Locked);
    desk.unlock();
    pane.until(|s| s.body == Body::Text);
    assert!(pane.read(|s, _| s.problem.is_none()));
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn a_large_file_that_shrinks_fails_until_loaded_again(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    let mut pane = desk.show(LOGS, "access.log");
    desk.place(&format!("{LOGS}/access.log"), 0o644);
    pane.cx.dispatch_action(MoveToEnd);
    pane.until(|s| s.body == Body::Failed);
    assert!(pane.read(|s, _| s.loaded.parts.is_empty()) && pane.text().is_empty());
    assert!(pane.has("document-retry") && !pane.warned());
    click(&mut pane.cx, "document-retry");
    pane.until(|s| s.state.editable);
    assert_eq!(numbers(&pane.text()).len(), 640 / LINE);
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn finding_and_replacing(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    desk.put(CONF, "One two\none\nONE three\n".into());
    let mut pane = desk.show(DIR, CONF);
    pane.cx.simulate_keystrokes("secondary-h");
    pane.typed("one");
    let label = |pane: &mut Pane| pane.read(|s, cx| s.editor.read(cx).search_session().matcher.label());
    assert_eq!(label(&mut pane), "1/3");
    press("f3", &mut pane.cx);
    assert_eq!(label(&mut pane), "2/3");
    press("shift-f3", &mut pane.cx);
    assert_eq!(label(&mut pane), "1/3");
    let with = pane.read(|s, _| s.panel.as_ref().unwrap().with.clone().unwrap());
    pane.update(|_, w, cx| with.update(cx, |input, cx| input.focus(w, cx)));
    pane.typed("1");
    press("enter", &mut pane.cx);
    assert_eq!(pane.text(), "1 two\none\nONE three\n");
    let all = t("document-replace-all");
    let button = pane.cx.update(|w, _| {
        use gpui_kit::test::TestQueryExt as _;
        w.find_by_label(&all).bounds().center()
    });
    let input = pane.read(|s, _| s.panel.as_ref().unwrap().input.clone());
    pane.update(|_, w, cx| {
        input.update(cx, |input, cx| {
            input.focus(w, cx);
            input.select_all(w, cx);
            input.replace_and_mark_text_in_range(None, "two", None, w, cx)
        })
    });
    draw(&mut pane.cx);
    pane.cx.simulate_click(button, Default::default());
    draw(&mut pane.cx);
    assert_eq!(pane.text(), "1 1\none\nONE three\n", "what is being composed is what is replaced");
    pane.update(|_, w, cx| input.update(cx, |input, cx| input.select_all(w, cx)));
    pane.typed("one");
    pane.cx.simulate_click(button, Default::default());
    draw(&mut pane.cx);
    assert_eq!(pane.text(), "1 1\n1\n1 three\n");
    assert!(pane.read(|s, _| s.state.dirty));
    pane.cx.simulate_keystrokes("escape secondary-f");
    pane.typed("1");
    assert_eq!(label(&mut pane), "1/4");
    pane.cx.simulate_keystrokes("escape");
    assert_eq!(label(&mut pane), "0/0", "a closed panel holds no matches");
    pane.cx.simulate_keystrokes("secondary-g");
    pane.typed("3");
    press("enter", &mut pane.cx);
    assert_eq!(pane.read(|s, cx| s.editor.read(cx).cursor_position().line), 2);
    let args = [("line".into(), "3".into()), ("column".into(), "1".into())];
    let place = label_args("document-cursor".into(), args.into());
    pane.cx.update(|w, _| {
        use gpui_kit::test::TestQueryExt as _;
        w.find_by_label(&place);
    });
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn colours_move_with_an_edit_and_match_a_new_parse(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    let pane = &mut desk.show(DIR, CONF);
    pane.until(|s| !s.paint.borrow().spans.is_empty());
    let syntax = pane.read(|s, _| s.document.syntax(false).unwrap());
    let old = Rope::from(pane.text().as_str());
    let lines = old.lines_len();
    let mut paint = Paint::default();
    paint.reset(Some(syntax.clone()));
    paint.spans = spans(&syntax, syntax.start(0), &old, 0..lines);
    let at = old.to_string().find("    root").unwrap();
    let new = Rope::from(old.to_string().replacen("    root", "\n\n    root", 1).as_str());
    let row = |offset| old.offset_to_point(offset).row;
    let place = |row| Point { row, column: 0 };
    paint.edit(&InputEdit {
        start_byte: at,
        old_end_byte: at,
        new_end_byte: at + 2,
        start_position: place(row(at)),
        old_end_position: place(row(at)),
        new_end_position: place(row(at) + 2),
    });
    assert_eq!(paint.spans, spans(&syntax, syntax.start(0), &new, 0..lines + 2));
    pane.typed("# ");
    let text = Rope::from(pane.text().as_str());
    let fresh = pane.read(|s, _| s.document.syntax(false).unwrap());
    let first = spans(&fresh, fresh.start(0), &text, 0..1);
    pane.until(|s| s.paint.borrow().spans.starts_with(&first));
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn a_dirty_text_spoils_no_colours(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    desk.place(&format!("{DIR}/run.sh"), 0o644);
    block_on(desk.core.files().refresh(desk.session.clone())).unwrap();
    desk.put("run.sh", "echo \"a\" # b\n".repeat(900));
    let pane = &mut desk.show(DIR, "run.sh");
    pane.until(|s| s.state.editable && !s.paint.borrow().spans.is_empty());
    pane.update(|s, w, cx| {
        s.paint.borrow_mut().reset(s.document.syntax(false));
        s.colour(0..300, cx);
        s.editor.update(cx, |e, cx| e.replace("\"", w, cx));
        let at = s.editor.read(cx).text().line_start_offset(600);
        s.jump(at..at, cx)
    });
    let text = Rope::from(pane.text().as_str());
    let fresh = pane.read(|s, _| s.document.syntax(false).unwrap());
    let all = spans(&fresh, fresh.start(0), &text, 0..text.lines_len());
    let shown = text.line_start_offset(600)..text.line_start_offset(601);
    let within = |spans: &[(std::ops::Range<usize>, u8)]| -> Vec<_> { spans.iter().filter(|(at, _)| shown.contains(&at.start)).cloned().collect() };
    let expected = within(&all);
    assert!(!expected.is_empty());
    pane.until(|s| !within(&s.paint.borrow().spans).is_empty());
    assert_eq!(pane.read(|s, _| within(&s.paint.borrow().spans)), expected);
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn a_reload_waits_for_the_save(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    let mut pane = desk.show(DIR, CONF);
    pane.typed("x");
    let revision = pane.update(|s, w, cx| {
        s.reload(Some("GBK".into()), w, cx);
        s.save(false, w, cx);
        s.answer(Some(false), w, cx);
        s.reload(Some("GBK".into()), w, cx);
        s.document.state().revision
    });
    pane.until(|s| !s.saving);
    assert!(pane.read(|s, _| !s.state.dirty && s.state.revision == revision && s.state.encoding == "UTF-8"));
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn a_cut_that_cannot_copy_keeps_the_text(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    let mut pane = desk.show(DIR, CONF);
    let before = pane.text();
    pane.select(0..6);
    let cut = pane.selected();
    ui::clipboard::BUSY.set(1);
    pane.cx.dispatch_action(Cut);
    ui::clipboard::BUSY.set(0);
    assert_eq!(pane.text(), before);
    assert!(pane.warned() && !pane.has("ui-retry"));
    pane.cx.dispatch_action(Cut);
    assert_eq!(pane.text(), before[6..]);
    assert_eq!(pane.clipboard(), Some(cut));
    assert!(!pane.warned());
    pane.cx.simulate_keystrokes("secondary-z");
    assert_eq!(pane.text(), before);
    let both = vec![(0..6, false), (13..19, false)];
    pane.update(|s, _, cx| s.editor.update(cx, |e, cx| e.set_selections(both.clone(), cx)));
    pane.cx.dispatch_action(Cut);
    assert_eq!(pane.text(), format!("{}{}", &before[6..13], &before[19..]));
    let item = pane.cx.read_from_clipboard().unwrap();
    assert_eq!(item.text(), Some(format!("{}\n{}", &before[..6], &before[13..19])));
    assert_eq!(item.metadata().map(String::as_str), Some(ui::clipboard::OURS), "copied a second time");
    assert_eq!(pane.read(|s, cx| s.editor.read(cx).selections()), [(0..0, false), (7..7, false)]);
    pane.cx.simulate_keystrokes("secondary-z");
    assert_eq!(pane.text(), before, "one step brings both back");
    assert_eq!(pane.read(|s, cx| s.editor.read(cx).selections()), both);
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn a_window_that_was_to_close_can_stay(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    for lock in [false, true] {
        let mut pane = desk.show(DIR, CONF);
        pane.typed("1");
        assert!(desk.core.mock_hold("files_replace".into()));
        let calls = desk.core.mock_calls("files_replace".into());
        pane.close();
        press("enter", &mut pane.cx);
        pane.until(|s| s.state.saving);
        crate::shot::finish_frames(&mut pane.cx);
        pane.typed("2");
        if lock {
            desk.lock();
            pane.until(|s| s.body == Body::Locked)
        } else {
            pane.close();
            press("escape", &mut pane.cx)
        }
        assert!(desk.core.mock_release("files_replace".into()));
        let document = pane.read(|s, _| s.document.clone());
        poll_within(Duration::from_secs(30), || !document.state().saving);
        pane.cx.run_until_parked();
        assert!(!pane.closed(), "lock={lock}");
        if lock {
            desk.unlock();
            pane.until(|s| s.body == Body::Text)
        }
        pane.until(|s| !s.saving);
        assert_eq!(desk.core.mock_calls("files_replace".into()), calls + 1);
        assert!(pane.read(|s, _| s.state.dirty));
        crate::shot::finish_frames(&mut pane.cx);
        pane.discard()
    }
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn an_unfinished_composition_counts_as_a_change(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    let original = desk.stored(CONF);
    let mut pane = desk.show(DIR, CONF);
    let compose = |pane: &mut Pane| {
        pane.update(|s, w, cx| s.editor.update(cx, |e, cx| e.replace_and_mark_text_in_range(None, "ni", None, w, cx)));
        assert!(pane.read(|s, cx| s.editor.read(cx).is_composing()))
    };
    compose(&mut pane);
    pane.close();
    assert!(!pane.closed() && pane.has("document-discard"));
    press("escape", &mut pane.cx);
    pane.cx.simulate_keystrokes("secondary-s");
    pane.until(|s| !s.state.dirty && !s.saving);
    compose(&mut pane);
    pane.cx.simulate_keystrokes("secondary-s");
    pane.until(|s| !s.state.dirty && !s.saving);
    assert!(!pane.read(|s, cx| s.editor.read(cx).is_composing()));
    pane.leave();
    assert_eq!(desk.stored(CONF), format!("nini{original}"));
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn a_large_file_in_another_encoding_shows_the_exact_place(cx: &mut TestAppContext) {
    const LINES: usize = 20_000;
    let mut desk = Desk::new(cx);
    let line = |n| match n < LINES / 2 {
        true => format!("{n:05} needle {}\n", "静态文件缓存的记录".repeat(5)),
        false => format!("{n:05} needle\n"),
    };
    let block = (0..LINES).map(line).collect::<String>();
    desk.put("legacy.conf", block.repeat(110));
    let mut pane = desk.show(DIR, "legacy.conf");
    pane.update(|s, w, cx| s.reload(Some("GBK".into()), w, cx));
    pane.until(|s| s.state.partial && s.state.encoding == "GBK" && !s.loaded.parts.is_empty());
    let top = |pane: &mut Pane| pane.top().1[..5].parse::<usize>().unwrap();
    for line in [LINES + 7_001, 2 * LINES + 13_001] {
        pane.cx.simulate_keystrokes("secondary-g");
        pane.typed(&line.to_string());
        press("enter", &mut pane.cx);
        pane.until(|s| s.loaded.seek.is_none() && s.panel.is_none());
        assert_eq!(top(&mut pane), (line - 1) % LINES);
        pane.cx.simulate_keystrokes("secondary-f");
        pane.typed("needle");
        for next in 0..3 {
            press("enter", &mut pane.cx);
            pane.until(|s| s.loaded.seek.is_none());
            assert_eq!(pane.selected(), "needle");
            let row = pane.read(|s, cx| {
                let e = s.editor.read(cx);
                e.text().slice_line(e.cursor_position().line as usize).to_string()
            });
            assert_eq!(row[..5].parse::<usize>().unwrap(), (line - 1 + next) % LINES)
        }
        pane.cx.simulate_keystrokes("escape")
    }
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn a_large_file_of_long_lines_scrolls_on(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    let tail = "x".repeat(512 * 1024 - 9);
    desk.put(CONF, (0..210).map(|n| format!("{n:07} {tail}\n")).collect());
    let mut pane = desk.show(DIR, CONF);
    pane.update(|s, w, cx| s.editor.update(cx, |e, cx| e.set_soft_wrap(false, w, cx)));
    draw(&mut pane.cx);
    let end = |pane: &mut Pane| pane.read(|s, _| s.loaded.parts.back().unwrap().end);
    while end(&mut pane) < 40 * 1024 * 1024 {
        let last = end(&mut pane);
        scroll(&mut pane.cx, point(px(400.), px(300.)), 0., -1e6);
        let (rows, _) = pane.top();
        assert!(rows > 10, "{rows}");
        pane.until(|s| s.loaded.parts.back().unwrap().end != last)
    }
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn a_full_cache_moves_on_and_comes_to_rest(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    let tail = "x".repeat(700 * 1024 - 9);
    desk.put(CONF, (0..160).map(|n| format!("{n:07} {tail}\n")).collect());
    let mut pane = desk.show(DIR, CONF);
    pane.update(|s, w, cx| s.editor.update(cx, |e, cx| e.set_soft_wrap(false, w, cx)));
    pane.cx.simulate_resize(size(px(900.), px(420.)));
    pane.cx.dispatch_action(MoveToEnd);
    pane.until(|s| s.loaded.seek.is_none());
    let start = |pane: &mut Pane| pane.read(|s, _| s.loaded.parts[0].start);
    let mut most = 0;
    while start(&mut pane) > 64 * 1024 * 1024 {
        let first = start(&mut pane);
        scroll(&mut pane.cx, point(px(400.), px(300.)), 0., 1e6);
        pane.until(|s| s.loaded.parts[0].start != first);
        most = most.max(pane.read(|s, _| s.loaded.parts.len()))
    }
    assert_eq!(most, 32);
    let line = pane.read(|s, cx| f32::from(s.editor.read(cx).line_height().unwrap()));
    scroll(&mut pane.cx, point(px(400.), px(300.)), 0., -6. * line);
    let top = pane.top().1;
    let (mut held, mut still) = (0..0, 0);
    crate::bridge::poll_until(|| {
        draw(&mut pane.cx);
        let now = pane.read(|s, _| s.loaded.parts[0].start..s.loaded.parts.back().unwrap().end);
        still = if now == held { still + 1 } else { 0 };
        held = now;
        still == 50
    });
    assert_eq!(pane.top().1, top);
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn a_wrapped_large_file_keeps_its_place(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    let mut pane = desk.show(LOGS, "access.log");
    pane.cx.simulate_resize(size(px(480.), px(400.)));
    draw(&mut pane.cx);
    pane.cx.simulate_keystrokes("secondary-g");
    pane.typed("50%");
    press("enter", &mut pane.cx);
    pane.until(|s| s.loaded.seek.is_none() && s.panel.is_none());
    assert!(pane.read(|s, cx| s.editor.read(cx).display_map().display_row_count() > s.editor.read(cx).text().lines_len()));
    let top = pane.top().1;
    pane.update(|s, _, cx| {
        let at = s.editor.read(cx).text().line_start_offset(3);
        s.jump(at..at, cx)
    });
    let top_there = pane.top().1;
    pane.until(|s| s.loaded.parts.len() > 1);
    assert_eq!(pane.top().1, top_there);
    assert_ne!(top, top_there);
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn the_next_window_has_the_size_of_the_last(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    let mut pane = desk.show(DIR, CONF);
    let wanted = size(px(700.), px(500.));
    pane.cx.simulate_resize(wanted);
    draw(&mut pane.cx);
    pane.leave();
    let mut pane = desk.show(DIR, CONF);
    assert_eq!(pane.cx.update(|w, _| w.viewport_size()), wanted);
    let store = desk.store.clone();
    shutdown(&store, desk.main)
}

#[gpui_kit::test]
fn quitting_asks_again_about_later_changes(cx: &mut TestAppContext) {
    for relaunch in [false, true] {
        let mut desk = Desk::new(cx);
        let shell = desk.main.update(|w, cx| crate::sheet::root(w, cx).unwrap());
        let (mut pane, mut other) = (desk.show(DIR, CONF), desk.show(DIR, "legacy.conf"));
        pane.typed("1");
        let main = desk.main.update(|w, _| w.window_handle());
        let open = |desk: &Desk| desk.main.windows().contains(&main);
        let asked = |desk: &Desk| {
            shell.read_with(desk.main, |s, _| {
                s.quit.as_ref().filter(|(_, life)| !life.closing()).map(|(text, _)| text.clone())
            })
        };
        desk.main.update(|w, cx| crate::shell::close_with_tray(true, w, cx));
        assert!(open(&desk) && asked(&desk).is_none(), "hidden in the tray");
        pane.typed("2");
        assert!(pane.text().starts_with("12"));
        let leave = |desk: &mut Desk| {
            desk.main.update(|w, cx| match relaunch {
                true => crate::quit::relaunch(w, cx),
                false => crate::shell::close_with_tray(false, w, cx),
            })
        };
        leave(&mut desk);
        let first = asked(&desk).unwrap();
        assert!(first.message.contains(CONF));
        click(desk.main, "dialog-cancel");
        crate::shot::finish_frames(desk.main);
        assert!(open(&desk) && asked(&desk).is_none());
        leave(&mut desk);
        other.typed("3");
        desk.main.update(|w, cx| w.click("dialog-confirm", cx));
        desk.main.run_until_parked();
        assert!(open(&desk), "relaunch={relaunch}: left without asking about the last change");
        let second = asked(&desk).unwrap();
        assert_eq!(second.title, first.title);
        assert!(second.message.contains(CONF) && second.message.contains("legacy.conf"));
        crate::shot::finish_frames(desk.main);
        desk.main.update(|w, cx| w.click("dialog-confirm", cx));
        desk.main.run_until_parked();
        assert!(!open(&desk));
        for pane in [&mut pane, &mut other] {
            pane.update(|_, w, _| w.remove_window());
            assert!(pane.closed())
        }
        desk.core.shutdown()
    }
}

#[gpui_kit::test]
fn the_windows_outlive_the_main_one(cx: &mut TestAppContext) {
    let mut desk = Desk::new(cx);
    let mut pane = desk.show(DIR, CONF);
    desk.main.update(|w, _| w.remove_window());
    draw(&mut pane.cx);
    assert!(!pane.closed());
    pane.typed("x");
    assert!(pane.text().starts_with('x'));
    pane.discard();
    assert!(pane.cx.windows().is_empty());
    desk.core.shutdown()
}
