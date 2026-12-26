//! Mirrors TerminalDrops.swift. Only the submitting view can insert an upload automatically.
//! Windows can return a DIB as BMP, so transcode non-PNG raster data with the system codec.
//! The staged image passes to the queue so a failed row can retry with the same source.
//! Dropping it removes the file and then its folder; after a retry that drop runs on the transfer thread, so a test
//! waits for the folder, which goes last.
use super::view::{Input, TerminalView};
use gpui_kit::{ClipboardEntry, ClipboardItem, Context, ExternalPaths, Image, ImageFormat, Window};
use rokan_app::{
    app::AppError,
    sessions::SessionStatus,
    settings::LocalShell,
    transfers::{StagedImage, typed_local_paths, typed_paths},
};
#[cfg(test)]
use std::path::PathBuf;
use std::{fs, io};
#[derive(Default)]
pub(super) struct Drops {
    pub sending: usize,
    pub pending: Vec<String>,
    pub error: Option<String>,
}
pub(super) fn local(paths: Vec<String>, shell: LocalShell, windows: bool) -> Result<String, AppError> {
    if windows { typed_local_paths(paths, shell) } else { typed_paths(paths) }
}
impl TerminalView {
    pub(super) fn paste_item(&mut self, item: ClipboardItem, cx: &mut Context<Self>) {
        if let Some(paths) = item.entries.iter().find_map(|e| match e {
            ClipboardEntry::ExternalPaths(paths) if !paths.0.is_empty() => Some(paths),
            _ => None,
        }) {
            self.paths(paths, cx)
        } else if let Some(text) = item.text() {
            self.share(Input::Paste(&text))
        } else if !self.local
            && let Some(image) = item.entries.into_iter().find_map(|e| match e {
                ClipboardEntry::Image(i) => Some(i),
                _ => None,
            })
        {
            self.upload(vec![], Some(image), cx)
        }
    }
    pub(super) fn drop_paths(&mut self, paths: &ExternalPaths, w: &mut Window, cx: &mut Context<Self>) {
        if self.available().is_some() {
            self.activate(w, cx);
            self.paths(paths, cx)
        }
    }
    fn paths(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        let Some(paths) = paths.0.iter().map(|p| p.to_str().map(str::to_owned)).collect::<Option<Vec<_>>>() else {
            self.drops.update(cx, |d, _| d.error = Some(rokan_app::i18n::t("error-file-invalid")));
            cx.notify();
            return;
        };
        if !self.local {
            return self.upload(paths, None, cx);
        }
        let Some(shell) = self.store.read(cx).core().sessions().local_shell(self.session()) else {
            return;
        };
        match local(paths, shell, cfg!(windows)) {
            Ok(text) => {
                if let Some(t) = self.available() {
                    t.insert(&text);
                }
            }
            Err(e) => {
                self.drops.update(cx, |d, _| d.error = Some(e.to_string()));
                cx.notify()
            }
        }
    }
    fn upload(&mut self, paths: Vec<String>, image: Option<Image>, cx: &mut Context<Self>) {
        let Some(term) = self.available() else { return };
        let typed = term.typed();
        let core = self.store.read(cx).core().clone();
        let id = self.session().to_owned();
        let now = core.sessions().state();
        let Some(session) = super::page::session(&now, &id).filter(|s| s.status == SessionStatus::Connected) else {
            return;
        };
        let (generation, epoch, guard) = (session.generation, session.epoch, crate::lock::Guard::new(self.store.read(cx)));
        self.drops.update(cx, |d, _| {
            d.sending += 1;
            d.error = None;
        });
        let drops = self.drops.downgrade();
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = async {
                let transfers = core.transfers();
                if let Some(image) = image {
                    let staged = cx.background_executor().spawn(async move { stage(image) }).await.map_err(|e| e.to_string())?;
                    #[cfg(test)]
                    core.mock_local(
                        staged.as_path().to_string_lossy().into_owned(),
                        fs::metadata(staged.as_path()).map_err(|e| e.to_string())?.len(),
                    );
                    transfers.send_image(id.clone(), epoch, staged).await
                } else {
                    transfers.send(id.clone(), epoch, paths).await
                }
                .map_err(|e| e.to_string())
            }
            .await;
            guard.apply(&drops, cx, |d, cx| {
                d.sending -= 1;
                let now = core.sessions().state();
                let Some(session) = super::page::session(&now, &id) else { return };
                match result {
                    Ok(text) => {
                        let same = session.status == SessionStatus::Connected && session.generation == generation && session.epoch == epoch;
                        if !(same
                            && weak
                                .upgrade()
                                .is_some_and(|v| v.read(cx).available().is_some_and(|t| t.typed() == typed && t.insert(&text))))
                        {
                            d.pending.push(text);
                        }
                    }
                    Err(e) => d.error = Some(e),
                }
                cx.notify()
            });
        })
        .detach()
    }
}
fn stage(image: Image) -> io::Result<StagedImage> {
    let staged = StagedImage::create()?;
    let path = staged.as_path();
    let result = if image.format == ImageFormat::Png && image.bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        fs::write(path, image.bytes)
    } else {
        #[cfg(windows)]
        {
            encode(path, &image.bytes)
        }
        #[cfg(not(windows))]
        {
            Err(io::ErrorKind::InvalidData.into())
        }
    };
    result?;
    Ok(staged)
}
#[cfg(windows)]
fn encode(path: &std::path::Path, bytes: &[u8]) -> io::Result<()> {
    use std::{ffi::c_void, os::windows::ffi::OsStrExt, ptr};
    use windows_sys::core::GUID;
    #[repr(C)]
    struct Startup {
        version: u32,
        callback: *const c_void,
        background: i32,
        codecs: i32,
    }
    #[link(name = "gdiplus")]
    unsafe extern "system" {
        fn GdiplusStartup(token: *mut usize, input: *const Startup, output: *mut c_void) -> i32;
        fn GdiplusShutdown(token: usize);
        fn GdipLoadImageFromFile(file: *const u16, image: *mut *mut c_void) -> i32;
        fn GdipSaveImageToFile(image: *mut c_void, file: *const u16, encoder: *const GUID, params: *const c_void) -> i32;
        fn GdipDisposeImage(image: *mut c_void) -> i32;
    }
    let source = path.with_extension("source");
    let wide = |p: &std::path::Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let input = Startup {
        version: 1,
        callback: ptr::null(),
        background: 0,
        codecs: 1,
    };
    let png = GUID::from_u128(0x557cf406_1a04_11d3_9a73_0000f81ef32e);
    let mut token = 0;
    let mut image = ptr::null_mut();
    let result = fs::write(&source, bytes).and_then(|_| unsafe {
        if GdiplusStartup(&mut token, &input, ptr::null_mut()) != 0 {
            return Err(io::ErrorKind::Unsupported.into());
        }
        let ok = GdipLoadImageFromFile(wide(&source).as_ptr(), &mut image) == 0 && GdipSaveImageToFile(image, wide(path).as_ptr(), &png, ptr::null()) == 0;
        if !image.is_null() {
            GdipDisposeImage(image);
        }
        GdiplusShutdown(token);
        if ok { Ok(()) } else { Err(io::ErrorKind::InvalidData.into()) }
    });
    let _ = fs::remove_file(source);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::{Store, wait_until},
        shell::tests::shutdown,
        terminal::page::tests::{fixture, ready},
    };
    use gpui_kit::{Entity, TestAppContext, VisualTestContext};
    use rokan_app::{
        app::App as Core,
        backend::mock::{MockTransferStep, SHOWCASE_HOSTS},
    };
    use std::sync::Arc;
    fn ssh(cx: &mut TestAppContext) -> (Entity<Store>, Entity<super::super::page::TerminalPage>, Arc<Core>, &mut VisualTestContext) {
        let (store, page, core, cx) = fixture(cx);
        let id = core.sessions().connect(SHOWCASE_HOSTS[0].into());
        ready(&page, &id, cx);
        let view = page.read_with(cx, |p, _| p.view.clone().unwrap());
        wait_until(cx, |cx| {
            view.read_with(cx, |s, _| s.available().is_some()) && core.sessions().state().sessions[0].status == SessionStatus::Connected
        });
        (store, page, core, cx)
    }
    fn finish(core: &Core, index: u32, view: &Entity<TerminalView>, cx: &mut VisualTestContext) {
        wait_until(cx, |cx| {
            view.read_with(cx, |s, cx| assert_eq!(s.drops.read(cx).error, None));
            core.mock_transfers() > index
        });
        assert!(core.mock_transfer_step(index, MockTransferStep::Done));
        wait_until(cx, |cx| view.read_with(cx, |s, cx| s.drops.read(cx).sending == 0));
        view.read_with(cx, |s, cx| assert_eq!(s.drops.read(cx).error, None))
    }
    #[gpui_kit::test]
    fn ssh_drop_sends_and_inserts_when_unchanged(cx: &mut TestAppContext) {
        let (store, page, core, cx) = ssh(cx);
        let view = page.read_with(cx, |p, _| p.view.clone().unwrap());
        for typed in [false, true] {
            let index = core.mock_transfers();
            let path = std::env::temp_dir().join(format!("drop {index}.txt"));
            assert!(core.mock_local(path.to_string_lossy().into_owned(), 5));
            let id = view.read_with(cx, |s, _| s.session().to_owned());
            view.update_in(cx, |s, w, cx| {
                s.drop_paths(&ExternalPaths([path].into_iter().collect()), w, cx);
                if typed {
                    s.fill("x")
                }
            });
            finish(&core, index, &view, cx);
            view.read_with(cx, |s, cx| assert_eq!(s.drops.read(cx).pending.len(), usize::from(typed)));
            let mut sent = Vec::new();
            wait_until(cx, |_| {
                sent.extend(core.mock_outbound(id.clone()));
                !sent.is_empty()
            });
            if typed {
                assert_eq!(sent, b"x")
            } else {
                assert!(String::from_utf8(sent).unwrap().contains("drop"))
            }
        }
        shutdown(&store, cx)
    }
    #[gpui_kit::test]
    fn uploads_survive_tab_changes(cx: &mut TestAppContext) {
        let (store, page, core, cx) = ssh(cx);
        let sessions = core.sessions();
        let id = page.read_with(cx, |p, cx| p.view.as_ref().unwrap().read(cx).session().to_owned());
        for (i, step) in [MockTransferStep::Done, MockTransferStep::Failed].into_iter().enumerate() {
            let view = page.read_with(cx, |p, _| p.view.clone().unwrap());
            let path = std::env::temp_dir().join(format!("switch-{i}.txt")).to_string_lossy().into_owned();
            core.mock_local(path.clone(), 5);
            view.update(cx, |v, cx| v.upload(vec![path], None, cx));
            drop(view);
            wait_until(cx, |_| core.mock_transfers() > i as u32);
            let other = sessions.open_local();
            ready(&page, &other, cx);
            assert!(core.mock_transfer_step(i as u32, step));
            sessions.focus(id.clone());
            ready(&page, &id, cx);
            let view = page.read_with(cx, |p, _| p.view.clone().unwrap());
            wait_until(cx, |cx| view.read_with(cx, |s, cx| s.drops.read(cx).sending == 0));
            view.read_with(cx, |s, cx| {
                assert_eq!(s.drops.read(cx).pending.len(), 1);
                assert_eq!(s.drops.read(cx).error.is_some(), i == 1);
            });
        }
        let drops = page.read_with(cx, |p, cx| p.view.as_ref().unwrap().read(cx).drops.clone());
        futures::executor::block_on(core.set_password(None, "temporary-password".into())).unwrap();
        crate::bridge::lock_hidden(&store, cx);
        drops.read_with(cx, |d, _| assert!(d.pending.is_empty() && d.error.is_none()));
        shutdown(&store, cx)
    }
    #[gpui_kit::test]
    fn local_drop_uses_launched_shell(cx: &mut TestAppContext) {
        let (store, page, core, cx) = fixture(cx);
        let settings = core.settings();
        futures::executor::block_on(settings.set_local_shell(LocalShell::Wsl)).unwrap();
        let id = core.sessions().open_local();
        ready(&page, &id, cx);
        futures::executor::block_on(settings.set_local_shell(LocalShell::PowerShell)).unwrap();
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.settings().local_shell == LocalShell::PowerShell));
        let shell = core.sessions().local_shell(&id).unwrap();
        assert_eq!(shell, LocalShell::Wsl);
        assert_eq!(local(vec![r"C:\a".into()], shell, true).unwrap(), "/mnt/c/a ");
        shutdown(&store, cx)
    }
    fn png() -> Image {
        let bytes = include_bytes!("../../../apple/Rokan/Assets.xcassets/AppIcon.appiconset/icon_128x128.png");
        Image::from_bytes(ImageFormat::Png, bytes.to_vec())
    }
    #[test]
    fn unqueued_image_is_removed() {
        let staged = stage(png()).unwrap();
        let file = staged.as_path().to_owned();
        assert!(file.exists());
        drop(staged);
        assert!(!file.parent().unwrap().exists());
    }
    #[gpui_kit::test]
    fn failed_image_survives_only_until_retry_or_removal(cx: &mut TestAppContext) {
        let (store, page, core, cx) = ssh(cx);
        let view = page.read_with(cx, |p, _| p.view.clone().unwrap());
        let m = core.transfers();
        for retry in [false, true] {
            let n = core.mock_transfers();
            view.update(cx, |v, cx| v.upload(vec![], Some(png()), cx));
            wait_until(cx, |_| core.mock_transfers() > n);
            assert!(core.mock_transfer_step(n, MockTransferStep::Failed));
            wait_until(cx, |cx| view.read_with(cx, |s, cx| s.drops.read(cx).sending == 0));
            let row = m.rows(rokan_app::transfers::TransferList::Page, 0, 1).rows.pop().unwrap();
            let file = PathBuf::from(m.local_path(row.id.clone()));
            assert!(file.exists());
            if retry {
                m.retry(row.id).unwrap();
                wait_until(cx, |_| core.mock_transfers() > n + 1);
                assert!(core.mock_transfer_step(n + 1, MockTransferStep::Done));
                wait_until(cx, |_| !file.parent().unwrap().exists());
            } else {
                m.remove(row.id);
                assert!(!file.parent().unwrap().exists());
            }
        }
        shutdown(&store, cx)
    }
    #[gpui_kit::test]
    fn paste_image_uploads_png(cx: &mut TestAppContext) {
        let (store, page, core, cx) = ssh(cx);
        let view = page.read_with(cx, |p, _| p.view.clone().unwrap());
        let image = png();
        view.update(cx, |s, cx| {
            s.paste_item(
                ClipboardItem {
                    entries: vec![ClipboardEntry::Image(image)],
                },
                cx,
            )
        });
        finish(&core, 0, &view, cx);
        let m = core.transfers();
        let row = m.rows(rokan_app::transfers::TransferList::Page, 0, 1).rows.pop().unwrap();
        let file = PathBuf::from(m.local_path(row.id));
        assert!(file.ends_with("pasted-image.png"));
        assert!(!file.parent().unwrap().exists());
        shutdown(&store, cx)
    }
}
