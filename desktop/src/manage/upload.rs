//! Mirrors CertUpload.swift and CertificateDraft. Capture multiline paste before the
//! masked single-line input flattens PEM boundaries. Only an outstanding coverage
//! challenge retains a retry key after a response. Both sheet layers share a ticket.
use super::*;
use base::input::{EditorState, InputEvent, InputState, Paste};
use gpui_kit::EntityInputHandler;
use rokan_app::app::Zeroizing;
use std::mem;

#[derive(Default)]
pub(super) struct Draft {
    ticket: u64,
    pub(super) replacing: Option<CertItem>,
    chain: Zeroizing<String>,
    versions: [u64; 2],
    key: Zeroizing<String>,
    retry_key: Zeroizing<String>,
    message: Option<String>,
    output: Option<String>,
    key_error: bool,
    uncovered: Vec<String>,
    submitting: bool,
}
impl Draft {
    fn clear(&mut self) {
        self.key = Default::default();
        self.retry_key = Default::default();
        self.uncovered.clear();
    }
    fn action(&self) -> ManageAction {
        ManageAction::Certificate {
            id: self.replacing.as_ref().and_then(certs::id).map(str::to_owned),
        }
    }
    fn ready(&self) -> bool {
        let limit = 1..=upload_limit() as usize;
        limit.contains(&self.chain.len()) && limit.contains(&self.key.len())
    }
    fn edit(&mut self, private: bool, value: Zeroizing<String>) {
        self.versions[private as usize] += 1;
        self.message = None;
        self.output = None;
        self.key_error = private;
        if private { self.key = value } else { self.chain = value }
    }
}
pub(super) fn open(store: &Entity<ManageStore>, replacing: Option<CertItem>, _: &mut Window, cx: &mut App) {
    store.update(cx, |m, cx| begin(m, replacing, cx))
}
fn begin(m: &mut ManageStore, replacing: Option<CertItem>, cx: &mut Context<ManageStore>) {
    if m.certs.upload.is_some() {
        return;
    }
    let ticket = m.model.begin_upload(replacing.as_ref().and_then(certs::id).map(str::to_owned));
    if ticket != 0 {
        m.certs.upload = Some(Draft {
            ticket,
            replacing,
            ..Default::default()
        });
        cx.notify()
    }
}
pub(super) fn close(m: &mut ManageStore, ticket: u64, cx: &mut Context<ManageStore>) {
    if m.certs.upload.as_ref().is_some_and(|d| d.ticket == ticket) {
        m.certs.upload = None;
        m.model.cancel_upload(ticket);
        cx.notify()
    }
}
fn submit(m: &mut ManageStore, confirm: bool, cx: &mut Context<ManageStore>) {
    if m.certs.upload.as_ref().is_none_or(|d| d.submitting || m.refused(d.action())) {
        return;
    }
    let Some(d) = &mut m.certs.upload else { return };
    if private_pem(&d.chain) {
        d.key_error = false;
        d.message = Some(t("manage-cert-chain"));
        cx.notify();
        return;
    }
    let key = if confirm {
        if d.uncovered.is_empty() || d.retry_key.is_empty() {
            return;
        }
        d.uncovered.clear();
        mem::take(&mut *d.retry_key)
    } else {
        if !d.uncovered.is_empty() || !d.ready() {
            return;
        }
        d.retry_key = mem::take(&mut d.key);
        d.retry_key.to_string()
    };
    for v in &mut d.versions {
        *v += 1;
    }
    d.submitting = true;
    d.message = None;
    d.output = None;
    let work = m.model.submit_upload(d.ticket, d.chain.to_string(), key, confirm);
    m.started(work.clone(), cx);
    m.after(async move { work.wait().await }, cx, |m, _, cx| finish(m, cx))
}
fn finish(m: &mut ManageStore, cx: &mut Context<ManageStore>) {
    let Some(d) = m.certs.upload.as_mut().filter(|d| d.submitting) else { return };
    let ticket = d.ticket;
    let Some(result) = m.model.upload_state().filter(|u| u.ticket == ticket) else {
        return close(m, ticket, cx);
    };
    if let Some(id) = result.saved {
        close(m, ticket, cx);
        if let Some(form) = &m.sites.form {
            let certs = site_form::Form::certs(m);
            form.update(cx, |f, cx| f.uploaded(ticket, &id, certs, cx))
        }
        m.certs.result = result.message;
    } else {
        d.submitting = false;
        d.message = result.message.map(|msg| chain_rejection(result.problem, msg, &d.chain));
        d.key_error = result.problem == UploadProblem::Key;
        d.output = result.output;
        d.uncovered = result.uncovered;
        if d.uncovered.is_empty() {
            d.clear()
        }
    }
}
pub(super) fn wanted(m: &ManageStore, keys: &mut Vec<SheetKey>) {
    if let Some(d) = &m.certs.upload {
        keys.push(SheetKey::Upload(d.ticket));
        if !d.uncovered.is_empty() {
            keys.push(SheetKey::UploadConfirm(d.ticket))
        }
    }
}
pub(super) fn build(key: &SheetKey, store: &Entity<ManageStore>, w: &mut Window, cx: &mut App) -> Option<AnyView> {
    let (SheetKey::Upload(ticket) | SheetKey::UploadConfirm(ticket)) = *key else {
        return None;
    };
    let root = sheet::root(w, cx)?.read(cx).store.clone();
    let draft = store.read(cx).certs.upload.as_ref().filter(|d| d.ticket == ticket)?;
    if matches!(key, SheetKey::UploadConfirm(_)) {
        let sep = t("list-separator");
        let domains = Arg::Str(draft.uncovered.join(&sep));
        let sites = draft.replacing.as_ref().map(|c| c.used_by.join(&sep)).unwrap_or_default();
        let note = if sites.is_empty() {
            tf("manage-cert-uncovered", &[("domains", domains)])
        } else {
            tf("ui-cert-uncovered-note", &[("domains", domains), ("sites", Arg::Str(sites))])
        };
        return Some(cx.new(|_| Coverage { root, ticket, note }).into());
    }
    let title = draft.replacing.as_ref().map_or_else(
        || t("manage-cert-upload"),
        |c| format!("{} · {}", t("manage-cert-replace"), cert_primary_name(c)),
    );
    let replacement_note = draft.replacing.as_ref().filter(|c| !c.used_by.is_empty()).map(|c| {
        tf(
            "ui-cert-replace-note",
            &[
                ("count", Arg::Str(c.used_by.len().to_string())),
                ("sites", Arg::Str(c.used_by.join(&t("list-separator")))),
            ],
        )
        .into()
    });
    let chain = ui::site_text_state(t("ui-cert-chain"), "", w, cx);
    chain.update(cx, |i, cx| {
        i.set_placeholder(t("ui-cert-chain-hint"), w, cx);
    });
    let key = ui::input_state(t("ui-cert-private"), t("ui-cert-private-hint"), true, w, cx);
    Some(
        cx.new(|cx: &mut Context<Form>| {
            cx.subscribe(&chain, |form, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    form.edit(false, ui::input_secret(&input, cx), cx)
                }
            })
            .detach();
            cx.subscribe(&key, |form, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    form.edit(true, ui::input_secret(&input, cx), cx)
                }
            })
            .detach();
            cx.observe_in(store, w, |form, store, w, cx| {
                let busy = store.read(cx).certs.upload.as_ref().is_some_and(|d| d.submitting);
                if busy != form.busy {
                    form.busy = busy;
                    form.chain.update(cx, |i, cx| i.set_disabled(busy, cx));
                    if busy {
                        ui::fill_input(&form.key, "", w, cx)
                    }
                    form.key.update(cx, |i, cx| i.set_disabled(busy, cx));
                }
                cx.notify()
            })
            .detach();
            crate::lock::on_lock(&root, w, cx, |form, w, cx| form.clear(w, cx));
            cx.on_release_in(w, |form, w, cx| {
                form.clear(w, cx);
                let (store, ticket) = (form.store.clone(), form.ticket);
                w.defer(cx, move |_, cx| store.update(cx, |m, cx| close(m, ticket, cx)))
            })
            .detach();
            Form {
                root,
                store: store.clone(),
                ticket,
                chain,
                key,
                title,
                replacement_note,
                busy: false,
            }
        })
        .into(),
    )
}
struct Coverage {
    root: Entity<Store>,
    ticket: u64,
    note: String,
}
impl Render for Coverage {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (owner, ticket) = (self.root.read(cx).features.manage.clone(), self.ticket);
        let (life, exit, send) = sheets::life(w, cx, move |yes, _, cx| {
            owner.update(cx, |m, cx| {
                if let Some(d) = m.certs.upload.as_mut().filter(|d| d.ticket == ticket) {
                    if yes {
                        submit(m, true, cx)
                    } else {
                        d.clear();
                        cx.notify()
                    }
                }
            })
        });
        ui::confirm_dialog(t("ui-cert-uncovered"), self.note.clone(), t("ui-cert-replace-anyway"), true)
            .life(life)
            .on_exit(exit)
            .build(self.root.read(cx).theme(), move |yes, _, cx| send(*yes, cx))
    }
}
struct Form {
    root: Entity<Store>,
    store: Entity<ManageStore>,
    ticket: u64,
    chain: Entity<EditorState>,
    key: Entity<InputState>,
    title: String,
    replacement_note: Option<gpui_kit::SharedString>,
    busy: bool,
}
impl Form {
    fn clear(&self, w: &mut Window, cx: &mut App) {
        ui::fill_input(&self.key, "", w, cx)
    }
    fn edit(&self, private: bool, value: Zeroizing<String>, cx: &mut App) {
        self.store.update(cx, |m, cx| {
            if let Some(d) = m
                .certs
                .upload
                .as_mut()
                .filter(|d| d.ticket == self.ticket && !d.submitting && d.uncovered.is_empty())
            {
                d.edit(private, value);
                cx.notify()
            }
        })
    }
    fn load(&self, private: bool, result: Result<Zeroizing<String>, String>, w: &mut Window, cx: &mut App) {
        self.store.update(cx, |m, cx| {
            let Some(d) = m
                .certs
                .upload
                .as_mut()
                .filter(|d| d.ticket == self.ticket && !d.submitting && d.uncovered.is_empty())
            else {
                return;
            };
            let (value, error) = match result {
                Ok(text) if !private && private_pem(&text) => (Default::default(), Some(t("manage-cert-chain"))),
                Ok(text) => (text, None),
                Err(e) => (Default::default(), Some(e)),
            };
            if private {
                ui::fill_input(&self.key, value.to_string(), w, cx)
            } else {
                ui::fill_input(&self.chain, value.to_string(), w, cx)
            }
            d.edit(private, value);
            d.message = error;
            cx.notify()
        })
    }
    fn pick(&self, private: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(version) = self.store.update(cx, |m, _| {
            let d = m.certs.upload.as_mut().filter(|d| d.ticket == self.ticket && !d.submitting)?;
            let version = &mut d.versions[private as usize];
            *version += 1;
            Some(*version)
        }) else {
            return;
        };
        let guard = crate::lock::Guard::new(self.root.read(cx));
        let picker = crate::lock::choose_file(cx);
        cx.spawn_in(w, async move |weak, cx| {
            let result = match picker.await {
                Ok(Some(path)) if guard.valid() => {
                    cx.background_executor()
                        .spawn(async move { read_upload(path.to_string_lossy().into()).map(Zeroizing::new).map_err(|e| e.to_string()) })
                        .await
                }
                Ok(_) => return,
                Err(e) => Err(e),
            };
            guard.apply_in(&weak, cx, |form, w, cx| {
                if form
                    .store
                    .read(cx)
                    .certs
                    .upload
                    .as_ref()
                    .is_some_and(|d| d.versions[private as usize] == version)
                {
                    form.load(private, result, w, cx)
                }
            });
        })
        .detach()
    }
}
impl Render for Form {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (owner, ticket) = (self.store.clone(), self.ticket);
        let (life, exit, send) = sheets::life(w, cx, move |_, _, cx| owner.update(cx, |m, cx| close(m, ticket, cx)));
        let pick = |private| cx.listener(move |form, _: &gpui_kit::ClickEvent, w, cx| form.pick(private, w, cx));
        let paste = |private| {
            cx.listener(move |form, _: &Paste, w, cx| {
                if !form.busy
                    && let Some(text) = cx.read_from_clipboard().and_then(|v| v.text()).map(Zeroizing::new)
                    && !text.is_empty()
                {
                    if private && text.contains(['\r', '\n']) || !private && private_pem(&text) {
                        form.load(private, Ok(text), w, cx);
                    } else if private {
                        form.key.update(cx, |i, cx| i.replace_text_in_range(None, &text, w, cx))
                    } else {
                        form.chain.update(cx, |i, cx| i.replace_text_in_range(None, &text, w, cx))
                    }
                    cx.stop_propagation()
                }
            })
        };
        let m = self.store.read(cx);
        let Some(d) = m.certs.upload.as_ref().filter(|d| d.ticket == ticket) else {
            return div().into_any_element();
        };
        let theme = self.root.read(cx).theme();
        let dim = &theme.metrics;
        let busy = life.closing() || d.submitting;
        let mut fields = div()
            .flex()
            .flex_col()
            .gap(px(dim.spacing[3]))
            .text_size(px(dim.body))
            .text_color(theme.color(Text));
        if d.replacing.as_ref().is_some_and(|c| c.usage_incomplete) {
            fields = fields.child(ui::alert_text("cert-incomplete", t("manage-cert-incomplete"), theme))
        }
        if let Some(note) = &self.replacement_note {
            fields = fields.child(
                div()
                    .flex()
                    .gap(px(dim.spacing[1]))
                    .child(icon(Glyph::Warning, px(dim.icon), theme.color(Icon)).flex_none())
                    .child(div().debug_selector(|| "cert-replace-note".into()).flex_1().min_w_0().child(note.clone())),
            )
        }
        for private in [false, true] {
            let label = if private { "ui-cert-private" } else { "ui-cert-chain" };
            let mut group = div()
                .flex()
                .flex_col()
                .gap(px(dim.spacing[1]))
                .child(div().text_size(px(dim.caption)).child(t(label)));
            group = if private {
                group.child(
                    div()
                        .capture_action(paste(true))
                        .child(ui::text_input(&self.key, theme).compact_area(dim.h32 * 2., cx)),
                )
            } else {
                group.child(
                    ui::site_text(&self.chain, dim.h32 * 3.25, false, ui::ControlSize::Compact, theme, cx)
                        .debug_selector(|| "cert-chain".into())
                        .capture_action(paste(false)),
                )
            };
            group = group.child(
                ui::button(t("ui-key-file"), ui::ButtonKind::Text, ui::ControlSize::Compact)
                    .icon(Glyph::Folder)
                    .id(("cert-file", private as usize))
                    .disabled(busy)
                    .on_click(pick(private))
                    .build(theme)
                    .self_start(),
            );
            let over = if private { d.key.len() } else { d.chain.len() } > upload_limit() as usize;
            if over || d.key_error == private && d.message.is_some() {
                group = group.child(ui::alert_text(
                    ("cert-error", private as usize),
                    if over { t("manage-cert-too-large") } else { d.message.clone().unwrap() },
                    theme,
                ))
            }
            fields = fields.child(
                group.child(div().text_size(px(dim.caption)).text_color(theme.color(TextTertiary)).child(t(if private {
                    "ui-cert-private-note"
                } else {
                    "ui-cert-chain-note"
                }))),
            )
        }
        if let Some(output) = &d.output {
            fields = fields.child(ui::diagnostic("upload-output", output.clone(), theme))
        }
        let cancel = send.clone();
        let owner = self.store.clone();
        let actions = ui::actions_row(theme)
            .child(
                ui::button(t("ui-cancel"), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                    .disabled(busy)
                    .on_click(move |_, _, cx| cancel(false, cx))
                    .build(theme),
            )
            .child(
                ui::button(
                    t(if d.replacing.is_none() {
                        "ui-transfers-upload"
                    } else {
                        "ui-shortcut-replace"
                    }),
                    ui::ButtonKind::Primary,
                    ui::ControlSize::Regular,
                )
                .id("cert-submit")
                .disabled(busy || m.refused(d.action()) || !d.ready())
                .on_click(move |_, _, cx| owner.update(cx, |m, cx| submit(m, false, cx)))
                .build(theme),
            );
        ui::form_dialog(self.title.clone(), None, fields, actions, theme, move |yes, _, cx| {
            if !*yes && !busy {
                send(false, cx)
            }
        })
        .width(ui::FORM_COMPACT * theme.metrics.scale)
        .life(life)
        .on_exit(exit)
        .into_any_element()
    }
}
pub(super) fn shot(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    shot::section(page, shell, w, cx, move |m, attached, cx| {
        if m.certs.upload.is_some() {
            return attached;
        }
        let Some(i) = m.certs.uploaded_index() else { return false };
        m.select_cert(i, cx);
        begin(
            m,
            if page == ShotPage::ManageSitesCertReplace {
                m.certs.item().cloned()
            } else {
                None
            },
            cx,
        );
        false
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::{draw, lock_hidden},
        manage::{certs::tests::ready, tests::Scene},
        shell::tests::shutdown,
    };
    use futures::executor::block_on;
    use gpui_kit::Focusable as _;
    use gpui_kit::{TestAppContext, VisualTestContext, test::TestWindowExt};

    fn form(cx: &mut TestAppContext, replace: bool) -> (Scene, &mut VisualTestContext) {
        let (s, cx) = ready(cx, ManageSection::Certs);
        let cert = s.store.read_with(cx, |m, _| {
            replace.then(|| m.certs.view.as_ref().unwrap().certs[m.certs.uploaded_index().unwrap()].clone())
        });
        cx.update(|w, cx| open(&s.store, cert, w, cx));
        draw(cx);
        (s, cx)
    }
    fn mounted(s: &Scene, cx: &mut VisualTestContext) -> Entity<Form> {
        s.shell.read_with(cx, |s, _| s.sheet.clone().unwrap().downcast::<Form>().ok().unwrap())
    }
    #[gpui_kit::test]
    fn upload_focuses_chain_on_open(cx: &mut TestAppContext) {
        for replace in [false, true] {
            let (s, cx) = form(cx, replace);
            crate::shot::finish_frames(cx);
            let form = mounted(&s, cx);
            cx.update(|w, cx| assert!(form.read(cx).chain.focus_handle(cx).is_focused(w)));
            let chain = form.read_with(cx, |f, _| f.chain.clone());
            super::super::tests::assert_tab_leaves(&chain, cx);
            shutdown(&s.root, cx)
        }
    }
    #[gpui_kit::test]
    fn chain_rejects_private_pem_before_display_and_submit(cx: &mut TestAppContext) {
        let (s, cx) = form(cx, false);
        let form = mounted(&s, cx);
        let chain = form.read_with(cx, |f, _| f.chain.clone());
        for label in ["", "ENCRYPTED ", "RSA ", "EC ", "OPENSSH "] {
            let pem = format!("-----BEGIN CERTIFICATE-----\n-----BEGIN {label}PRIVATE KEY-----\nmock");
            for text in ["old", &pem] {
                form.update_in(cx, |f, w, cx| f.load(false, Ok(Zeroizing::new(text.into())), w, cx));
                draw(cx);
            }
            assert!(chain.read_with(cx, |i, _| String::from(i.text()).is_empty()));
            s.store.read_with(cx, |m, _| assert!(m.certs.upload.as_ref().unwrap().chain.is_empty()));
            cx.update(|w, cx| {
                chain.update(cx, |i, cx| i.focus(w, cx));
                ui::clipboard::copy(pem.clone(), cx);
            });
            draw(cx);
            cx.dispatch_action(Paste);
            draw(cx);
            assert!(chain.read_with(cx, |i, _| String::from(i.text()).is_empty()));
            s.store.update(cx, |m, cx| {
                let d = m.certs.upload.as_mut().unwrap();
                assert_eq!(d.message, Some(t("manage-cert-chain")));
                d.chain = pem.into();
                d.key = Zeroizing::new("mock".into());
                submit(m, false, cx);
                assert!(!m.certs.upload.as_ref().unwrap().submitting);
            });
        }
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn typing_and_deleting_a_character_keeps_a_loaded_key(cx: &mut TestAppContext) {
        let (s, cx) = form(cx, false);
        let form = mounted(&s, cx);
        let pem = "-----BEGIN PRIVATE KEY-----\nMIIBVgIBADANBg\n-----END PRIVATE KEY-----\n";
        form.update_in(cx, |f, w, cx| f.load(true, Ok(Zeroizing::new(pem.into())), w, cx));
        let key = form.read_with(cx, |f, _| f.key.clone());
        cx.update(|w, cx| key.update(cx, |i, cx| i.focus(w, cx)));
        draw(cx);
        cx.update(|w, cx| w.input("x", cx));
        draw(cx);
        s.store.read_with(cx, |m, _| assert_ne!(m.certs.upload.as_ref().unwrap().key.as_str(), pem));
        cx.simulate_keystrokes("backspace");
        draw(cx);
        s.store.read_with(cx, |m, _| assert_eq!(m.certs.upload.as_ref().unwrap().key.as_str(), pem));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn late_file_result_preserves_newer_input(cx: &mut TestAppContext) {
        let (s, cx) = form(cx, false);
        let form = mounted(&s, cx);
        let file = std::env::temp_dir().join(format!("rokan-delayed-{}", std::process::id()));
        std::fs::write(&file, "old").unwrap();
        let (valid, invalid) = (file.as_path(), file.parent().unwrap());
        for (private, path) in [(false, valid), (true, invalid), (true, valid), (false, invalid)] {
            form.update_in(cx, |f, w, cx| f.pick(private, w, cx));
            form.update_in(cx, |f, w, cx| f.load(private, Ok(Zeroizing::new("new".into())), w, cx));
            cx.simulate_path_prompt_response(|_| Some(vec![path.to_owned()]));
            crate::shot::finish_frames(cx);
            s.store.read_with(cx, |m, _| {
                let d = m.certs.upload.as_ref().unwrap();
                assert!(d.message.is_none());
                assert_eq!(if private { d.key.as_str() } else { d.chain.as_str() }, "new");
            });
        }
        std::fs::remove_file(file).unwrap();
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn upload_enter_keeps_unsubmitted_draft(cx: &mut TestAppContext) {
        let (s, cx) = form(cx, false);
        crate::shot::finish_frames(cx);
        cx.simulate_keystrokes("enter");
        crate::shot::finish_frames(cx);
        assert!(s.store.read_with(cx, |m, _| m.certs.upload.is_some()));
        shutdown(&s.root, cx)
    }
    fn enter_key(s: &Scene, cx: &mut VisualTestContext) -> Entity<InputState> {
        let field = mounted(s, cx).read_with(cx, |f, _| f.key.clone());
        field.update_in(cx, |i, w, cx| i.replace_all(format!("mock-{:?}", std::time::Instant::now()), w, cx));
        s.wait(cx, |m| !m.certs.upload.as_ref().unwrap().key.is_empty());
        field
    }
    fn send(s: &Scene, cx: &mut VisualTestContext, chain: &str, failure: Option<ManageFailure>) {
        draw(cx);
        let field = enter_key(s, cx);
        s.store.update(cx, |m, cx| {
            if let Some(e) = failure {
                m.model.sample_failure(e)
            }
            let d = m.certs.upload.as_mut().unwrap();
            d.chain = Zeroizing::new(chain.to_owned());
            submit(m, false, cx);
            assert!(m.certs.upload.as_ref().unwrap().key.is_empty());
        });
        s.wait(cx, |m| m.model.settled() && m.certs.upload.as_ref().is_none_or(|d| !d.submitting));
        assert!(cx.read(|cx| ui::input_value(&field, cx).is_empty()));
        draw(cx)
    }
    #[gpui_kit::test]
    fn selects_returned_upload_among_concurrent_uploads(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx, ManageSection::Sites);
        let n = s.store.read_with(cx, |m, _| m.certs.view.as_ref().unwrap().certs.len());
        let model = s.core.manage();
        let key = format!("mock-{:?}", std::time::Instant::now());
        block_on(model.submit_upload(model.begin_upload(None), "first".into(), key, false).wait());
        let first = model.certs_pane(0).list.unwrap().certs.pop().unwrap();
        let form = site_form::tests::draft(&s, "upload.test", cx);
        form.update_in(cx, |f, w, cx| f.pick_upload(w, cx));
        send(&s, cx, "second", None);
        s.store.read_with(cx, |m, _| {
            let rows = &m.certs.view.as_ref().unwrap().certs;
            assert_eq!(rows.len(), n + 2);
            assert_ne!(certs::id(m.certs.item().unwrap()), certs::id(&first));
            assert_eq!(m.certs.item(), rows.last());
            assert!(m.certs.item().unwrap().can_bind);
        });
        let id = s.store.read_with(cx, |m, _| certs::id(m.certs.item().unwrap()).unwrap().to_owned());
        form.read_with(cx, |f, _| {
            f.check_binding(id.clone());
            assert!(f.issues().is_empty());
        });
        s.store.update(cx, |m, cx| m.started(m.model.delete_certificate(id), cx));
        s.wait(cx, |m| m.certs.view.as_ref().unwrap().certs.len() == n + 1);
        form.read_with(cx, |f, _| assert_eq!(f.issues(), [SiteField::Cert]));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn replacement_note_wraps_inside_dialog(cx: &mut TestAppContext) {
        let (s, cx) = form(cx, true);
        assert_eq!(cx.debug_bounds("cert-chain").unwrap().size.height, px(120.));
        let (inset, line) = s.root.read_with(cx, |root, _| {
            let m = &root.theme().metrics;
            (px(m.spacing[4] + m.icon + m.spacing[1]), px(m.body * 2.))
        });
        let dialog = cx.debug_bounds("form-dialog").unwrap();
        let note = cx.debug_bounds("cert-replace-note").unwrap();
        assert!(note.left() >= dialog.left() + inset && note.right() < dialog.right(), "{note:?} in {dialog:?}");
        assert!(note.size.height > line, "{note:?}");
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn certificate_submission_clears_key_and_requires_confirmation(cx: &mut TestAppContext) {
        let (s, cx) = form(cx, true);
        let old = s.store.read_with(cx, |m, _| m.certs.upload.as_ref().unwrap().replacing.clone().unwrap());
        send(
            &s,
            cx,
            "chain",
            Some(ManageFailure::Diagnostic {
                message: t("manage-site-rejected"),
                detail: "nginx: invalid configuration".into(),
                kind: DiagnosticKind::Rejected,
            }),
        );
        s.store.read_with(cx, |m, _| {
            let d = m.certs.upload.as_ref().unwrap();
            assert_eq!(d.message, Some(t("ui-cert-replace-failed")));
            assert_eq!(d.output.as_deref(), Some("nginx: invalid configuration"));
            assert!(d.retry_key.is_empty())
        });
        for yes in [false, true] {
            send(
                &s,
                cx,
                "chain",
                Some(ManageFailure::Certificate {
                    message: "uncovered".into(),
                    fault: UploadProblem::Other,
                    uncovered: vec!["api.example.com".into()],
                }),
            );
            assert_eq!(s.shell.read_with(cx, |s, _| s.underlays.len()), 1);
            s.store.read_with(cx, |m, _| {
                let d = m.certs.upload.as_ref().unwrap();
                assert!(d.key.is_empty() && !d.retry_key.is_empty());
            });
            cx.update(|w, cx| w.click(if yes { "dialog-confirm" } else { "dialog-cancel" }, cx));
            crate::shot::finish_frames(cx);
            s.wait(cx, |m| m.model.settled() && m.certs.upload.as_ref().is_none_or(|d| d.uncovered.is_empty()));
            if !yes {
                s.store.update(cx, |m, cx| {
                    let d = m.certs.upload.as_ref().unwrap();
                    assert!(d.key.is_empty() && d.retry_key.is_empty());
                    submit(m, true, cx);
                    assert!(!m.certs.upload.as_ref().unwrap().submitting)
                })
            }
        }
        s.store.read_with(cx, |m, _| {
            assert!(m.certs.upload.is_none());
            let cert = m.certs.item().unwrap();
            assert_eq!(cert.binding, old.binding);
            assert_ne!(cert.fingerprint, old.fingerprint);
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn rejected_upload_shows_chain_position(cx: &mut TestAppContext) {
        let (s, cx) = form(cx, false);
        let chain = include_str!("../../../crates/agent/tests/fixtures/certs/chain.pem");
        let (leaf, ca) = chain.split_at(chain.rfind("-----BEGIN CERTIFICATE-----").unwrap());
        send(
            &s,
            cx,
            &format!("{ca}{leaf}"),
            Some(ManageFailure::Certificate {
                message: "order".into(),
                fault: UploadProblem::Order,
                uncovered: vec![],
            }),
        );
        s.store.read_with(cx, |m, _| {
            assert_eq!(
                m.certs.upload.as_ref().unwrap().message,
                Some(tf("ui-cert-chain-order", &[("previous", Arg::Str("1".into())), ("next", Arg::Str("2".into()))]))
            )
        });
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn uninstall_notice_counts_sites_and_certificates(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx, ManageSection::Sites);
        let host = s.store.read_with(cx, |m, _| m.snapshot.connection.clone());
        let note = block_on(s.core.monitor().uninstall_confirmation(host)).unwrap();
        assert!(note.message.contains(&tf(
            "agent-uninstall-sites",
            &[("sites", Arg::Str("3".into())), ("certs", Arg::Str("1".into()))]
        )));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn cert_key_cleared_on_hidden_lock(cx: &mut TestAppContext) {
        let (s, cx) = form(cx, false);
        block_on(s.core.set_password(None, "temporary-password".into())).unwrap();
        let field = enter_key(&s, cx);
        lock_hidden(&s.root, cx);
        s.wait(cx, |m| m.certs.upload.is_none());
        assert!(cx.read(|cx| ui::input_value(&field, cx).is_empty()));
        shutdown(&s.root, cx)
    }
    #[gpui_kit::test]
    fn upload_open_nests_over_an_open_sheet(cx: &mut TestAppContext) {
        let (s, cx) = ready(cx, ManageSection::Sites);
        let parent = cx.update(|w, cx| {
            let parent = cx.new(|_| gpui_kit::Empty);
            sheet::push(parent.clone().into(), w, cx);
            open(&s.store, None, w, cx);
            parent.entity_id()
        });
        draw(cx);
        assert!(
            s.shell
                .read_with(cx, |s, _| s.underlays.len() == 1 && s.sheet.as_ref().unwrap().entity_id() != parent)
        );
        let field = enter_key(&s, cx);
        s.shell.update(cx, |s, cx| {
            assert_eq!(s.underlays.first().map(|v| v.entity_id()), Some(parent));
            s.underlays.clear();
            s.sheet = None;
            cx.notify()
        });
        draw(cx);
        assert!(s.shell.read_with(cx, |s, _| s.sheet.is_none() && s.underlays.is_empty()));
        assert!(s.store.read_with(cx, |m, _| m.certs.upload.is_none()));
        assert!(cx.read(|cx| ui::input_value(&field, cx).is_empty()));
        shutdown(&s.root, cx)
    }
}
