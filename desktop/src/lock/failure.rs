//! The line a page shows failures on, and the one way an awaited operation writes to it.
//! Operations on a page overlap, so an older one may finish after a newer one. A failure always shows, whatever was
//! started since: a line that followed only the newest operation would drop it unseen. A success clears the line only if
//! nothing failed since that operation began, as it says nothing about the others. `current` says whether the page still
//! shows what the operation was started on.
use gpui_kit::Context;
use rokan_app::app::AppError;

#[derive(Default)]
pub(crate) struct Failure {
    text: Option<String>,
    shown: u64,
}
impl Failure {
    pub(crate) fn text(&self) -> Option<&String> {
        self.text.as_ref()
    }
    pub(crate) fn show(&mut self, text: impl ToString) {
        self.text = Some(text.to_string());
        self.shown += 1
    }
    pub(crate) fn clear(&mut self) {
        self.text = None
    }
    pub(crate) fn set(&mut self, result: Result<(), impl ToString>) {
        self.settle(self.shown, result)
    }
    pub(crate) fn since(&self) -> u64 {
        self.shown
    }
    pub(crate) fn settle(&mut self, since: u64, result: Result<(), impl ToString>) {
        match result {
            Err(e) => self.show(e),
            Ok(()) if self.shown == since => self.clear(),
            Ok(()) => {}
        }
    }
}
pub(crate) fn report<T: 'static>(
    view: &mut T,
    line: fn(&mut T) -> &mut Failure,
    current: impl FnOnce(&T) -> bool + 'static,
    work: impl Future<Output = Result<(), AppError>> + 'static,
    cx: &mut Context<T>,
) {
    let since = line(view).since();
    cx.spawn(async move |weak, cx| {
        let result = work.await;
        let _ = weak.update(cx, |s, cx| {
            if current(s) {
                let line = line(s);
                let before = line.text.clone();
                line.settle(since, result);
                if line.text != before {
                    cx.notify()
                }
            }
        });
    })
    .detach()
}
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use futures::channel::oneshot;
    use gpui_kit::{App, AppContext as _, Entity, TestAppContext, VisualTestContext};
    type Work = futures::future::LocalBoxFuture<'static, Result<(), AppError>>;
    pub(crate) fn keeps_a_newer_failure<T: 'static>(page: &Entity<T>, line: fn(&T) -> &Failure, run: impl Fn(Work, &mut App), cx: &mut VisualTestContext) {
        let (done, slow) = oneshot::channel();
        cx.update(|_, cx| {
            run(Box::pin(async move { slow.await.unwrap() }), cx);
            run(Box::pin(async { Err(AppError::Failed { message: "refused".into() }) }), cx)
        });
        cx.run_until_parked();
        done.send(Ok(())).unwrap();
        cx.run_until_parked();
        page.read_with(cx, |p, _| assert_eq!(line(p).text().map(String::as_str), Some("refused")))
    }
    #[derive(Default)]
    struct Page {
        error: Failure,
        host: u8,
    }
    #[gpui_kit::test]
    fn the_line_keeps_every_failure_a_success_knows_nothing_of(cx: &mut TestAppContext) {
        let fails = |text: &str| Err(AppError::Failed { message: text.into() });
        for (order, moves, shown) in [
            (vec![(1, fails("second")), (0, Ok(()))], false, Some("second")),
            (vec![(1, Ok(())), (0, fails("first"))], false, Some("first")),
            (vec![(0, fails("first")), (1, Ok(()))], false, Some("first")),
            (vec![(1, Ok(())), (0, Ok(()))], false, None),
            (vec![(0, fails("first")), (1, Ok(()))], true, Some("before")),
        ] {
            let page = cx.new(|_| Page::default());
            let mut ends = [None, None];
            page.update(cx, |p, cx| {
                p.error.show("before");
                for end in &mut ends {
                    let (send, wait) = oneshot::channel();
                    *end = Some(send);
                    let host = p.host;
                    report(p, |p| &mut p.error, move |p| p.host == host, async move { wait.await.unwrap() }, cx)
                }
                p.host += u8::from(moves)
            });
            for (index, result) in order {
                ends[index].take().unwrap().send(result).unwrap();
                cx.run_until_parked()
            }
            page.read_with(cx, |p, _| assert_eq!(p.error.text().map(String::as_str), shown))
        }
    }
}
