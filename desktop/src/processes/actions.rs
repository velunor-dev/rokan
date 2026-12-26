//! Mirrors RokanViews/Processes/ProcessActions.swift. On Windows both local actions call TerminateProcess, and a Windows
//! host is offered Kill alone, so neither shows the notes about the TERM and KILL signals.
//! Bind the identity before confirmation and never retry a signal with an uncertain outcome.
use super::*;
use panel::Panel;
pub struct Request {
    id: String,
    action: ProcessAction,
    pub text: ProcessConfirmation,
}
impl Request {
    pub fn new(model: &Processes, id: String, action: ProcessAction) -> Option<Self> {
        let text = model.confirmation(id.clone(), action)?;
        Some(Self { id, action, text })
    }
    pub async fn send(self, model: &Processes) -> Option<String> {
        if !model.contains(self.id.clone()) || !model.menu(self.id.clone()).contains(&self.action) {
            return None;
        }
        match model.signal(self.id, self.action).await {
            Ok(r) => process_notice(r),
            Err(e) => Some(e.to_string()),
        }
    }
}
fn confirm(panel: &Entity<Panel>, owner: String, connection: String, request: Request, w: &mut Window, cx: &mut App) {
    let (panel, text, action) = (panel.clone(), request.text.clone(), request.action);
    sheet::ask(
        move |_| ui::confirm_dialog(text.title.clone(), text.message.clone(), process_label(action), true),
        |_| true,
        move |yes, _, cx| {
            if yes {
                panel.update(cx, |p, cx| p.send(owner, connection, request, cx))
            }
        },
        w,
        cx,
    )
}
impl Panel {
    fn send(&mut self, owner: String, connection: String, request: Request, cx: &mut Context<Self>) {
        let model = self.root.read(cx).core().processes();
        if self.sending || !model.owns(owner.clone()) || model.state().connection.as_ref() != Some(&connection) {
            return;
        }
        self.sending = true;
        let since = self.message.since();
        cx.spawn(async move |weak, cx| {
            let result = request.send(&model).await;
            let _ = weak.update(cx, |p, cx| {
                p.sending = false;
                if model.owns(owner) && model.state().connection == Some(connection) {
                    p.message.settle(since, result.map_or(Ok(()), Err));
                }
                cx.notify()
            });
        })
        .detach()
    }
}
pub fn menu(panel: &Entity<Panel>, row: &ProcessRow, cx: &App) -> Vec<ui::MenuItem> {
    let p = panel.read(cx);
    if p.sending {
        return vec![];
    }
    let model = p.root.read(cx).core().processes();
    let here = cfg!(windows) && model.state().connection.as_deref() == Some(&p.root.read(cx).features.monitor.read(cx).local);
    let actions = model.menu(row.id.clone());
    let signals = !here && actions.contains(&ProcessAction::End);
    actions
        .into_iter()
        .map(|action| {
            let (panel, owner, id, model) = (panel.clone(), p.owner.clone(), row.id.clone(), model.clone());
            let mut item = ui::MenuItem::new(process_label(action), rokan_app::processes::process_action_icon(action), move |w, cx| {
                if !model.owns(owner.clone()) || panel.read(cx).sending {
                    return;
                }
                let Some(connection) = model.state().connection else { return };
                let Some(request) = Request::new(&model, id.clone(), action) else {
                    return;
                };
                confirm(&panel, owner.clone(), connection, request, w, cx)
            });
            item.destructive = rokan_app::processes::process_action_destructive(action);
            item.hint = signals.then(|| {
                let help = match action {
                    ProcessAction::End => "ui-tip-proc-end",
                    ProcessAction::Kill => "ui-tip-proc-kill",
                };
                t(help).into()
            });
            item
        })
        .collect()
}
