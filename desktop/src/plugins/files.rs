//! The files of a package, one at a time. The list is sorted for display: a file is read by its index in the package, never by
//! its place in the list. `Source` says where the bytes come from and whether the dialog that offers them still stands.
use super::*;
use gpui_kit::FocusHandle;
use rokan_app::plugins::confirm::PluginFiles;
use std::rc::Rc;
use ui::{ButtonKind, ControlSize};

pub(crate) struct Source {
    pub read: Arc<dyn Fn(u32) -> String + Send + Sync>,
    pub stands: Box<dyn Fn(&App) -> bool>,
    pub close: Rc<dyn Fn(&mut App)>,
}

pub(crate) struct Reader {
    source: Source,
    files: PluginFiles,
    index: usize,
    pub(crate) editor: Option<Entity<base::input::EditorState>>,
    loading: Option<gpui_kit::Task<()>>,
    focus: FocusHandle,
    scroll: gpui_kit::ScrollHandle,
}

impl Reader {
    pub(crate) fn view(files: PluginFiles, index: usize, source: Source, w: &mut Window, cx: &mut App) -> AnyView {
        cx.new(|cx| {
            let mut reader = Self {
                source,
                files,
                index,
                editor: None,
                loading: None,
                focus: cx.focus_handle(),
                scroll: Default::default(),
            };
            reader.scroll.scroll_to_item(index);
            reader.load(w, cx);
            reader
        })
        .into()
    }

    fn load(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (read, index) = (self.source.read.clone(), self.files.files[self.index].index);
        let text = cx.background_executor().spawn(async move { read(index) });
        self.editor = None;
        self.loading = Some(cx.spawn_in(w, async move |weak, cx| {
            let text = text.await;
            let _ = weak.update_in(cx, |r, w, cx| {
                let row = &r.files.files[r.index];
                if (r.source.stands)(cx) {
                    r.editor = Some(ui::code_editor::reader_state(row.path.clone(), text, w, cx));
                    cx.notify()
                }
            });
        }));
    }

    fn select(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.index != index {
            self.index = index;
            self.load(w, cx);
            cx.notify()
        }
        self.focus.focus(w, cx)
    }
}
#[derive(IntoElement)]
struct InitialFile(FocusHandle);
impl RenderOnce for InitialFile {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .absolute()
            .inset_0()
            .children(ui::first_input(self.0.clone(), true, move |w, cx| self.0.focus(w, cx), cx))
    }
}
impl Render for Reader {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = crate::sheet::root(w, cx).unwrap().read(cx).store.clone();
        let theme = root.read(cx).theme();
        let m = &theme.metrics;
        let mut list = div()
            .flex_none()
            .h_full()
            .w(px(200. * m.scale))
            .p(px(m.spacing[1]))
            .border_r(px(m.separator))
            .border_color(theme.color(Hairline));
        for (i, f) in self.files.files.iter().enumerate() {
            let current = i == self.index;
            let owner = cx.entity();
            list = list.child(
                ui::selectable(ui::control(("plugins-file", i), f.path.clone(), theme), current, ui::RowKind::Nav, theme)
                    .when(current, |e| e.track_focus(&self.focus).child(InitialFile(self.focus.clone())))
                    .focusable(current)
                    .w_full()
                    .h(px(m.h32))
                    .rounded(px(m.radius))
                    .px(px(m.spacing[2]))
                    .gap(px(m.spacing[1]))
                    .child(
                        ui::clipped("path", f.path.clone(), theme)
                            .flex_1()
                            .min_w_0()
                            .font_family(theme.terminal_family.clone())
                            .text_ellipsis_middle(),
                    )
                    .child(div().text_size(px(m.caption)).text_color(theme.color(TextSecondary)).child(f.size.clone()))
                    .on_click(move |_, w, cx| owner.update(cx, |s, cx| s.select(i, w, cx))),
            )
        }
        let list = ui::scroll("plugins-reader-files", list, ui::ScrollAxis::Vertical).handle(&self.scroll);
        let fields = div()
            .flex()
            .mx(-px(m.spacing[4]))
            .my(-px(m.spacing[3]))
            .h(px((sheet_height(w, theme).min(720. * m.scale)
                - m.h56
                - m.editor_footer_height
                - m.separator * 2.)
                .max(0.)))
            .child(list)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when_some(self.editor.as_ref(), |e, editor| e.child(ui::code_editor(editor, theme))),
            )
            .on_key_down(cx.listener(|s, e, w, cx| {
                if let Some(i) = ui::arrows(Some(s.index), s.files.files.len()).reveal(&s.scroll).key(e, w, cx) {
                    s.select(i, w, cx)
                }
            }));
        let close = self.source.close.clone();
        let back = close.clone();
        let editor = self.editor.clone();
        let actions = ui::actions_row(theme)
            .child(
                div()
                    .flex_1()
                    .text_size(px(m.caption))
                    .text_color(theme.color(TextSecondary))
                    .child(self.files.footer.clone()),
            )
            .child(
                ui::button(t("ui-terminal-copy"), ButtonKind::Text, ControlSize::Regular)
                    .id("plugins-copy")
                    .icon(Glyph::Copy)
                    .disabled(editor.is_none())
                    .on_click(move |_, _, cx| {
                        if let Some(editor) = &editor {
                            ui::clipboard::copy(ui::input_value(editor, cx).to_string(), cx)
                        }
                    })
                    .build(theme),
            )
            .child(
                ui::button(t("ui-lock-back"), ButtonKind::Primary, ControlSize::Regular)
                    .id("plugins-back")
                    .on_click(move |_, _, cx| back(cx))
                    .build(theme),
            );
        ui::form_dialog(self.files.title.clone(), None, fields, actions, theme, move |_, _, cx| close(cx)).width(sheet_width(w, theme, ui::FORM_READER))
    }
}
