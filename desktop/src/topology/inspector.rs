//! The inspector of the selected line. Its banner, buttons and facts are those of the forward inspector of the firewall
//! page. The buttons of a forward lie over its source while the pointer or the keyboard is at the row.
use super::*;
use crate::manage::forwards::{Page, banner, button, route_button, sections};
use rokan_app::i18n::t;

fn row(forward: &TopologyForward, theme: &Theme) -> impl IntoElement + use<> {
    let m = &theme.metrics;
    let page = Page {
        connection: &forward.connection,
        busy: false,
        theme,
    };
    let action = |id: &'static str, HostForwardButton { text, action }: &HostForwardButton, glyph| {
        ui::icon_button(text.clone(), glyph, ui::IconButtonSize::Inline)
            .id(id)
            .look(ui::IconLook::Bare)
            .on_click(page.press(action.clone()))
            .build(theme)
    };
    let actions = div()
        .flex()
        .items_center()
        .h_full()
        .pl(px(m.spacing[1]))
        .gap(px(m.spacing[0]))
        .bg(theme.color(Panel))
        .child(action("topology-show", &forward.show, Glyph::ArrowRight))
        .children(forward.delete.as_ref().map(|delete| action("topology-delete", delete, Glyph::Trash)));
    let state = forward.state.as_ref();
    let label = spoken([&*forward.port, &forward.target, &forward.source, state.map_or("", |state| &state.text)]);
    div()
        .id(page.id(&forward.key))
        .role(gpui_kit::Role::Group)
        .aria_label(label)
        .relative()
        .child(ui::RowHover)
        .flex()
        .flex_col()
        .justify_center()
        .min_h(px(m.h28))
        .px(px(m.spacing[3]))
        .when(state.is_some(), |e| e.py(px(m.spacing[0])))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(m.spacing[1]))
                .child(div().flex_none().font_family(theme.terminal_family.clone()).child(forward.port.clone()))
                .child(div().flex_none().text_color(theme.color(TextTertiary)).child("→"))
                .child(
                    ui::clipped("target", forward.target.clone(), theme)
                        .flex_1()
                        .min_w_0()
                        .font_family(theme.terminal_family.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(m.caption))
                        .text_color(theme.color(TextTertiary))
                        .child(forward.source.clone()),
                ),
        )
        .children(state.map(|state| {
            ui::clipped("state", state.text.clone(), theme)
                .text_size(px(m.caption))
                .text_color(theme.color(ui::chart::tone(state.tone, TextSecondary)))
        }))
        .child(
            div()
                .absolute()
                .top_0()
                .right(px(m.spacing[1]))
                .h_full()
                .child(ui::row_actions(actions, false, theme)),
        )
}

pub(crate) fn link(root: &Entity<Store>, detail: &TopologyDetail, cx: &App) -> Div {
    let theme = root.read(cx).theme();
    let m = &theme.metrics;
    let page = Page {
        connection: &detail.connection,
        busy: false,
        theme,
    };
    let (store, TopologyPair { entry, target }) = (root.clone(), detail.add.clone());
    let add = button("topology-more", t("ui-sec-add-forward"), Glyph::Plus)
        .on_click(move |_, w, cx| crate::tunnels::open_between(&store, entry.clone(), target.clone(), w, cx))
        .build(theme);
    let header = div()
        .flex()
        .items_center()
        .gap(px(m.spacing[1]))
        .h(px(m.h44))
        .pl(px(m.spacing[3]))
        .pr(px(m.h32))
        .children(detail.dot.map(|mark| crate::tunnels::dot(mark, theme)))
        .child(
            ui::clipped("topology-title", detail.title.clone(), theme)
                .debug_selector(|| "topology-title".into())
                .min_w_0()
                .text_size(px(m.title))
                .font_weight(ui::SEMIBOLD)
                .text_color(theme.color(TextEmphasis)),
        );
    let actions = div()
        .flex()
        .gap(px(m.spacing[1]))
        .px(px(m.spacing[3]))
        .pb(px(m.spacing[2]))
        .child(add)
        .children(detail.route.clone().map(|entry| route_button(entry, theme)));
    let groups = ["topology-forwards", "topology-back"].into_iter().zip(&detail.groups).map(|(id, group)| {
        let rows = div().children(group.rows.iter().map(|forward| row(forward, theme)));
        ui::detail_section(root, id, group.title.clone(), Some(group.rows.len().to_string()), rows).strong()
    });
    div().size_full().child(
        ui::scroll("topology-detail", div().size_full(), ui::ScrollAxis::Vertical)
            .edge_fade(Panel, theme)
            .bg(theme.color(Panel))
            .text_size(px(m.body))
            .text_color(theme.color(Text))
            .child(div().bg(theme.color(Background)).child(header).child(actions))
            .children(detail.banner.as_ref().map(|view| banner(view, &page)))
            .children(groups)
            .children(
                sections(&detail.sections, &["forward-tunnel"], root, theme)
                    .into_iter()
                    .map(ui::DetailSection::strong),
            ),
    )
}
