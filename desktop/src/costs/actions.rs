//! What can be done with one cost, from its row, its details and the overview.
//! The core says what a row or the details offer besides editing and deleting, and a menu lists nothing else.
use super::*;

pub(super) fn open(store: &Entity<Store>, start: CostFormStart, w: &mut Window, cx: &mut App) {
    sheet::open(store, start, w, cx)
}

pub(super) fn edit(store: &Entity<Store>, id: &str, w: &mut Window, cx: &mut App) {
    open(store, CostFormStart::Edit { id: id.into() }, w, cx)
}

pub(super) fn act(store: &Entity<Store>, id: &str, action: CostAction, w: &mut Window, cx: &mut App) {
    match action {
        CostAction::Renew => open(store, CostFormStart::Renew { id: id.into() }, w, cx),
        CostAction::LookUp => store.read(cx).core().costs().look_up(id.into()),
    }
}

pub(super) fn delete(store: &Entity<Store>, id: &str, w: &mut Window, cx: &mut App) {
    let feature = store.read(cx).features.costs.clone();
    let model = feature.read(cx).model.clone();
    let Some(CostDeletion { title, text }) = model.deletion(id.into()) else {
        return;
    };
    let (there, asked, id) = (model.clone(), id.to_owned(), id.to_owned());
    crate::sheet::ask(
        move |_| ui::confirm_dialog(title.clone(), text.clone(), t("ui-delete"), true),
        move |_| there.deletion(asked.clone()).is_some(),
        move |yes, _, cx| {
            if yes {
                CostsStore::run(&feature, cx, async move { model.delete(id).await })
            }
        },
        w,
        cx,
    )
}

pub(super) fn menu(store: &Entity<Store>, id: &str, actions: &[CostAction]) -> ui::Menu {
    let item = |label, glyph, name: &'static str, run: fn(&Entity<Store>, &str, &mut Window, &mut App)| {
        let (store, id) = (store.clone(), id.to_owned());
        let mut item = ui::MenuItem::new(t(label), glyph, move |w, cx| run(&store, &id, w, cx));
        item.id = Some(name.into());
        item
    };
    let offered = actions.iter().map(|action| match action {
        CostAction::Renew => item("ui-costs-renew", Glyph::Check, "cost-action-renew", |store, id, w, cx| {
            act(store, id, CostAction::Renew, w, cx)
        }),
        CostAction::LookUp => item("ui-costs-look-up", Glyph::ArrowClockwise, "cost-action-look-up", |store, id, w, cx| {
            act(store, id, CostAction::LookUp, w, cx)
        }),
    });
    let edit = item("ui-costs-edit", Glyph::PencilSimple, "cost-action-edit", edit);
    let mut remove = item("ui-costs-delete", Glyph::Trash, "cost-action-delete", delete);
    remove.destructive = true;
    remove.separator = true;
    ui::menu(offered.chain([edit, remove]).collect())
}

pub(super) fn add_menu(store: &Entity<Store>) -> ui::Menu {
    let item = |label, glyph, name: &'static str, start: CostFormStart| {
        let store = store.clone();
        let mut item = ui::MenuItem::new(t(label), glyph, move |w, cx| open(&store, start.clone(), w, cx));
        item.id = Some(name.into());
        item
    };
    let host = CostFormStart::Host { connection: None };
    ui::menu(vec![
        item("ui-costs-add-host", Glyph::HardDrives, "costs-add-host", host),
        item("ui-costs-add-domains", Glyph::Globe, "costs-add-domains", CostFormStart::Domains),
    ])
}

pub(super) fn icon_button(id: &'static str, label: &str, glyph: Glyph, theme: &Theme) -> ui::IconButton {
    ui::icon_button(t(label), glyph, ui::IconButtonSize::Inline)
        .id(id)
        .frame(theme.metrics.h24, theme.metrics.radius)
        .look(ui::IconLook::Tool)
}

pub(super) fn more(id: &'static str, store: &Entity<Store>, cost: &str, actions: &[CostAction], cx: &App) -> AnyElement {
    let theme = store.read(cx).theme();
    let trigger = icon_button(id, "ui-costs-more", Glyph::DotsThree, theme).trigger(theme);
    menu(store, cost, actions)
        .build((gpui_kit::ElementId::from(id), "menu"), trigger, theme)
        .into_any_element()
}
