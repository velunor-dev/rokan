//! Mirrors AiStore.answer. A move may originate inside the connection editor, so its question goes on top of the editor's
//! sheet and never replaces it. One question at a time: a second one that arrives while it is up is cancelled.
//! `approving` asks again whenever the core answers that the write is still unapproved: the keys that reach the group
//! can change while the question is up.
use super::*;
use futures::channel::oneshot;
use gpui_kit::AsyncWindowContext;
use rokan_app::{app::AppError, deployments::PromptAnswer};

pub async fn approving<T, F>(cx: &mut AsyncWindowContext, write: impl Fn(Option<Arc<MoveApproval>>) -> F) -> Result<Option<T>, AppError>
where
    F: Future<Output = Result<T, AppError>>,
{
    let mut approval = None;
    loop {
        let group = match write(approval).await {
            Err(AppError::Unapproved { group, .. }) => group,
            result => return result.map(Some),
        };
        let Ok(answer) = cx.update(|w, cx| ask(AiQuestion::Move { group }, w, cx)) else {
            return Ok(None);
        };
        let AiResult::Approved { approval: agreed } = answer.await? else {
            return Ok(None);
        };
        approval = Some(agreed);
    }
}
pub(super) fn ask(action: AiQuestion, w: &mut Window, cx: &mut App) -> Task<Result<AiResult, AppError>> {
    let Some(root) = crate::sheet::root(w, cx) else {
        return Task::ready(Ok(AiResult::Done));
    };
    let feature = root.read(cx).store.read(cx).features.ai.clone();
    let model = feature.read(cx).model.clone();
    let ticket = model.state().presentation;
    let request = model.question(action);
    w.spawn(cx, async move |cx| {
        let mut result = request.wait().await;
        if let Ok(AiResult::Ask { prompt }) = result {
            let (reply, rx) = oneshot::channel();
            let _ = cx.update(|w, cx| {
                if prompt.current() && feature.read(cx).question.is_none() {
                    feature.update(cx, |s, _| s.question = Some(prompt.clone()));
                    let (shown, asked) = (prompt.clone(), prompt.clone());
                    crate::sheet::ask(
                        move |theme| dialog(&shown, theme),
                        move |_| asked.current(),
                        move |yes, _, cx| {
                            feature.update(cx, |s, _| s.question = None);
                            let _ = reply.send(yes);
                        },
                        w,
                        cx,
                    )
                }
            });
            let yes = rx.await.unwrap_or(false) && prompt.current();
            result = prompt.answer(if yes { PromptAnswer::Action } else { PromptAnswer::Cancel }).wait().await
        }
        if model.presented(ticket) { result } else { Ok(AiResult::Done) }
    })
}
fn dialog(prompt: &AiPrompt, theme: &Theme) -> ui::ConfirmDialog {
    let text = prompt.text();
    let danger = !matches!(prompt.identifier().as_str(), "ai-resume" | "ai-move");
    let dialog = ui::confirm_dialog(text.title, text.message, text.action, danger);
    let grants = prompt.grants();
    if grants.is_empty() {
        return dialog;
    }
    dialog.detail(
        div().child(
            ui::scroll("ai-impact", div(), ui::ScrollAxis::Vertical)
                .max_h(px(theme.metrics.h32 * 5.))
                .children(grants.into_iter().map(|g| div().child(format!("{} · {}", g.name, tier_label(g.tier))))),
        ),
    )
}
