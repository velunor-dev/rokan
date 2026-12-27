//! The settings of the costs: when to remind, whether to ask the registries, and the currency of the totals.
use super::*;
use crate::settings::{Section, SettingsView};

pub const SECTION: Section = Section {
    id: "settings-costs",
    title: "ui-settings-costs",
    view: section,
};

const REMINDER: &str = "ui-costs-reminder";
const LOOKUP: &str = "ui-costs-lookup";
const CURRENCY: &str = "ui-costs-currency";
const DAYS: [Option<u16>; 5] = [Some(30), Some(14), Some(7), Some(3), None];

fn section(view: &mut SettingsView, w: &mut Window, cx: &mut Context<SettingsView>) -> Div {
    let s = view.store.read(cx);
    let (saved, theme) = (s.settings(), s.theme());
    let reminder = *view.pending(REMINDER).unwrap_or(&saved.cost_reminder);
    let hint = rokan_app::i18n::label_count("ui-costs-reminder-hint".into(), reminder.unwrap_or_default().into());
    let days = DAYS.map(|days| {
        ui::Choice::new(match days {
            Some(days) => rokan_app::i18n::label_count("ui-costs-reminder-days".into(), days.into()),
            None => t("ui-costs-off"),
        })
    });
    let reminder = ui::dropdown(
        t(REMINDER),
        days.into(),
        DAYS.iter().position(|days| *days == reminder).unwrap_or_default(),
        theme,
        cx.listener(|s, i: &usize, _, cx| s.pick(REMINDER, DAYS[*i], cx, async |m, v| m.set_cost_reminder(v).await)),
    );
    let lookup = view.toggle(LOOKUP, saved.cost_lookup, cx, |s, on, cx| {
        s.pick(LOOKUP, on, cx, async |m, v| m.set_cost_lookup(v).await)
    });
    let choices: Rc<[CurrencyChoice]> = s.core().settings().currency_choices().into();
    let picked = |choice: &CurrencyChoice| match view.pending::<CostCurrency>(CURRENCY) {
        Some(CostCurrency::Code { code }) => choice.code.as_ref() == Some(code),
        Some(CostCurrency::None) => choice.code.is_none(),
        Some(CostCurrency::Region) | None => choice.chosen,
    };
    let currency = ui::dropdown(
        t(CURRENCY),
        choices.iter().map(|choice| ui::Choice::new(choice.title.clone())).collect(),
        choices.iter().position(picked).unwrap_or_default(),
        theme,
        cx.listener({
            let choices = choices.clone();
            move |s, i: &usize, _, cx| {
                let currency = match choices[*i].code.clone() {
                    Some(code) => CostCurrency::Code { code },
                    None => CostCurrency::None,
                };
                s.pick(CURRENCY, currency, cx, async |m, v| m.set_cost_currency(v).await)
            }
        }),
    );
    view.groups(cx)
        .child(view.group_with_hint(
            "ui-costs-reminders",
            t("ui-costs-reminders-hint"),
            [view.row(REMINDER, Some(hint), reminder, cx)],
            w,
            cx,
        ))
        .child(view.group("ui-cert-domains", [view.row(LOOKUP, Some(t("ui-costs-lookup-hint")), lookup, cx)], w, cx))
        .child(view.group("ui-costs-totals", [view.row(CURRENCY, Some(t("ui-costs-currency-hint")), currency, cx)], w, cx))
}
