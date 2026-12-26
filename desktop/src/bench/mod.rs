//! Mirrors RokanViews/Bench and the host inspector benchmark entry.
mod compare;
mod flow;
pub(crate) mod group;
mod progress;
mod result;
pub mod shot;
pub mod store;
use crate::{
    bridge::Store,
    monitor, sheet,
    theme::{Theme, ThemeColorName::*},
    ui,
};
use gpui_kit::{App, Context, Div, Entity, Window, base, div, prelude::*, px};
use rokan_app::{
    app::AppPage,
    bench::*,
    i18n::{Arg, t, tf},
    icons::Icon as Glyph,
    sessions::SessionTarget,
};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Page {
    Confirm,
    Progress,
    Result(i64),
    Compare,
}
fn label(key: &str, arg: &str, value: impl ToString) -> String {
    tf(key, &[(arg, Arg::Str(value.to_string()))])
}
pub fn open(action: &crate::shortcuts::OpenBench, w: &mut Window, cx: &mut App) {
    let Some(shell) = sheet::root(w, cx) else { return };
    let root = shell.read(cx).store.clone();
    let s = root.read(cx);
    let id = &action.connection;
    if s.boot().lock.locked {
        return;
    }
    let sessions = s.core().sessions();
    if let Some(session) = s
        .sessions()
        .sessions
        .iter()
        .find(|v| matches!(&v.target,SessionTarget::Ssh{connection,..} if connection==id))
    {
        sessions.focus(session.id.clone())
    }
    shell.update(cx, |s, cx| {
        s.show(Some(AppPage::Terminal), w, cx);
        if let Some(dock) = s.dock() {
            dock.update(cx, |d, cx| d.activate("system", cx))
        }
    });
    flow::present(root, id.clone(), Page::Confirm, false, w, cx)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::{draw, wait_until},
        shell::tests::{open, shutdown},
    };
    use gpui_kit::TestAppContext;
    use rokan_app::backend::mock::MockScenario;
    pub(super) fn remote(
        cx: &mut TestAppContext,
    ) -> (
        Entity<Store>,
        Entity<crate::shell::Shell>,
        std::sync::Arc<rokan_app::app::App>,
        String,
        &mut gpui_kit::VisualTestContext,
    ) {
        use rokan_app::backend::mock::MockAgentMode;
        let (root, shell, cx) = open(cx, MockScenario::Management);
        let core = root.read_with(cx, |s, _| s.core().clone());
        let id = shot::HOST.to_owned();
        assert!(core.mock_agent(id.clone(), MockAgentMode::Running));
        core.sessions().connect(id.clone());
        let model = core.bench();
        wait_until(cx, |cx| {
            root.read_with(cx, |s, _| s.boot().page == AppPage::Terminal) && model.availability(id.clone()) == BenchAvailability::Ready
        });
        (root, shell, core, id, cx)
    }
    #[gpui_kit::test]
    fn bench_flow_confirm_progress_result_compare(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt;
        let (root, shell, core, id, cx) = remote(cx);
        let model = core.bench();
        let previous = model.history(id.clone())[0].id;
        cx.update(|w, cx| super::open(&crate::shortcuts::OpenBench { connection: id.clone() }, w, cx));
        draw(cx);
        let flow = shell.read_with(cx, |s, _| s.sheet.clone().unwrap().downcast::<flow::Flow>().ok().unwrap());
        assert_eq!(flow.read_with(cx, |f, _| f.page), Page::Confirm);
        cx.update(|w, cx| {
            use gpui_kit::Focusable;
            let input = flow.read(cx).input.read(cx);
            assert!(input.focus_handle(cx).is_focused(w));
            assert!(input.text().len() != 0);
            assert_eq!(input.selected_range(), 0..input.text().len());
        });
        cx.update(|w, cx| w.click("bench-start", cx));
        wait_until(cx, |cx| flow.read_with(cx, |f, _| f.page == Page::Progress));
        wait_until(cx, |cx| flow.read_with(cx, |f, _| matches!(f.page, Page::Result(_))));
        let latest = model.history(id)[0].id;
        assert_ne!(previous, latest);
        assert_eq!(flow.read_with(cx, |f, _| f.page), Page::Result(latest));
        cx.update(|w, cx| w.click("bench-result-compare", cx));
        draw(cx);
        assert_eq!(flow.read_with(cx, |f, _| f.page), Page::Compare);
        shutdown(&root, cx)
    }
    #[gpui_kit::test]
    fn bench_copy_reports(cx: &mut TestAppContext) {
        let (root, _, cx) = open(cx, MockScenario::Management);
        let model = root.read_with(cx, |s, _| s.core().bench());
        let mut old = model.history(shot::HOST.into()).remove(0);
        old.at = 129_600;
        assert_eq!(result::previous_title(Some(&old)), format!("{} 1970-01-02", t("ui-bench-previous")));
        let ids = compare::Candidates::new(&model, shot::HOST).ids();
        assert!(ids.len() >= 2);
        assert!(!model.reports_text(ids.clone()).is_empty());
        assert_eq!(model.reports_text(vec![ids[0]]), model.report_text(ids[0]));
        shutdown(&root, cx)
    }
    #[gpui_kit::test]
    fn bench_close_on_lock(cx: &mut TestAppContext) {
        let (root, shell, cx) = open(cx, MockScenario::Management);
        let core = root.read_with(cx, |s, _| s.core().clone());
        futures::executor::block_on(core.set_password(None, "temporary-password".into())).unwrap();
        cx.update(|w, cx| flow::present(root.clone(), shot::HOST.into(), Page::Compare, true, w, cx));
        draw(cx);
        assert!(shell.read_with(cx, |s, _| s.sheet.is_some()));
        futures::executor::block_on(core.lock());
        wait_until(cx, |cx| shell.read_with(cx, |s, _| s.sheet.is_none()));
        shutdown(&root, cx)
    }
}
