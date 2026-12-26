//! The desktop section of the inspector: who is logged in, the monitors, and whether the host allows previews and lets AI
//! use the desktop. The core reads and changes these settings while the inspector says that it shows them, and neither
//! has a switch before the host answered. `None` if there is nothing to say of the desktop.
use super::*;
use rokan_app::{
    ai::desktop_stopped,
    desktops::{DesktopPicture, desktop_lines},
};

pub(super) fn picture(host: &str, s: &Store) -> Option<DesktopPicture> {
    s.core().desktops().card(host.to_owned())?.picture
}

pub(super) fn follow(host: &str, store: &Entity<Store>, w: &mut Window, cx: &mut App) {
    let (desktops, id) = (store.read(cx).core().desktops(), format!("desktop-settings-{host}"));
    let (owner, host) = (id.clone(), host.to_owned());
    let show = move |on: bool| desktops.show_settings(owner.clone(), on.then(|| host.clone()));
    crate::latency::hold(gpui_kit::SharedString::from(id), show, w, cx)
}

pub(super) fn section(host: &str, s: &Store) -> Option<Div> {
    let theme = s.theme();
    let m = &theme.metrics;
    let desktops = s.core().desktops();
    let (picture, settings) = (picture(host, s), desktops.settings(host.to_owned()));
    let lines = picture.map(desktop_lines).unwrap_or_default().into_iter();
    let lines: Vec<_> = lines
        .map(|line| ui::key_value_line(format!("desktop-{}", line.id), line.title, line.value, line.mono, theme))
        .collect();
    let saving = settings.as_ref().is_some_and(|settings| settings.saving);
    let state = if saving { ui::ButtonState::Disabled } else { ui::ButtonState::Normal };
    let row = |id: &'static str, title: &str, control: AnyElement, note: Option<String>| {
        ui::vstack(m.spacing[0])
            .debug_selector(|| id.into())
            .child(
                ui::hstack(m.spacing[1])
                    .min_h(px(m.h28))
                    .child(div().flex_1().min_w_0().child(t(title)))
                    .child(control),
            )
            .children(note.map(|note| div().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(note)))
    };
    let preview = settings.as_ref().and_then(|settings| settings.preview).map(|on| {
        let (desktops, host) = (desktops.clone(), host.to_owned());
        let preview = ui::toggle(t("desktop-preview-setting"), on, state, theme).on_change(move |on, _, _, _| desktops.allow_preview(host.clone(), on));
        row("desktop-preview", "desktop-preview-setting", preview.into_any_element(), None)
    });
    let access = settings.as_ref().and_then(|settings| settings.access).map(|access| {
        let (desktops, host) = (desktops.clone(), host.to_owned());
        let (control, note) = match access.stopped_at {
            Some(at) => {
                let allow = ui::button(t("desktop-ai-allow"), ui::ButtonKind::Secondary, ui::ControlSize::Compact)
                    .id("desktop-ai-allow")
                    .disabled(saving)
                    .on_click(move |_, _, _| desktops.allow_ai(host.clone(), true));
                (allow.build(theme).into_any_element(), desktop_stopped(at))
            }
            None => {
                let allowed = ui::toggle(t("desktop-ai-setting"), access.allowed, state, theme);
                (
                    allowed.on_change(move |on, _, _, _| desktops.allow_ai(host.clone(), on)).into_any_element(),
                    t("desktop-ai-note"),
                )
            }
        };
        row("desktop-ai", "desktop-ai-setting", control, Some(note))
    });
    let error = settings.and_then(|settings| settings.error);
    let error = error.map(|error| ui::error_text_small("desktop-settings-error", error, theme).debug_selector(|| "desktop-settings-error".into()));
    let shown = !lines.is_empty() || preview.is_some() || access.is_some() || error.is_some();
    let settings = ui::vstack(m.spacing[1]).children(preview).children(access).children(error);
    shown.then(|| div().p(px(m.spacing[3])).children(lines).child(settings))
}
