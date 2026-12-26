//! The age of a bell and an uptime grow without an event. A `Clock` beside such a text draws the view around it again
//! every so many seconds. The timer is the element's own state: it ends when the text is no longer drawn, and it waits
//! while the window cannot be seen.
use super::*;
use gpui_kit::{Empty, Task};

#[derive(IntoElement)]
pub struct Clock(pub u64);

impl RenderOnce for Clock {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let timer = w.use_keyed_state("clock", cx, |w, cx| {
            cx.observe_window_visibility(w, |_: &mut Option<Task<()>>, _, _, cx| cx.notify()).detach();
            None
        });
        let visible = w.visibility().is_visible();
        timer.update(cx, |timer, cx| {
            if !visible {
                *timer = None
            } else if timer.is_none() {
                *timer = Some(cx.spawn(async move |weak, cx| {
                    cx.background_executor().timer(std::time::Duration::from_secs(self.0)).await;
                    let _ = weak.update(cx, |timer, cx| {
                        *timer = None;
                        cx.notify()
                    });
                }))
            }
        });
        Empty
    }
}
