//! Talks to the notification service itself: through GPUI a notification can neither be withdrawn, which the lock needs,
//! nor replaced. The service may start after the app, so it is first asked when there is something to show.
//! One that has only left the screen can still be in the service's list, so it stays known until it is dismissed.
use crate::{launch::APP_ID, notices::Center};
use futures::{
    FutureExt as _, StreamExt as _,
    channel::mpsc::{self, UnboundedReceiver, UnboundedSender},
    select_biased,
};
use gpui_kit::App;
use rokan_app::app::SystemNotice;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex, Once},
    time::Duration,
};
use zbus::Variant;

const DISMISSED: u32 = 2;
const CLOSED: u32 = 3;
/// A service that hangs holds up what is behind it no longer than this.
const TIMEOUT: Duration = Duration::from_secs(5);

#[zbus::proxy(
    interface = "org.freedesktop.Notifications",
    default_service = "org.freedesktop.Notifications",
    default_path = "/org/freedesktop/Notifications"
)]
trait Service {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app: &str,
        replaces: u32,
        icon: &str,
        summary: &str,
        body: &str,
        actions: &[&str],
        hints: HashMap<&str, Variant<'_>>,
        timeout: i32,
    ) -> zbus::Result<u32>;
    fn close_notification(&self, id: u32) -> zbus::Result<()>;
    fn get_capabilities(&self) -> zbus::Result<Vec<String>>;
    #[zbus(signal)]
    fn action_invoked(&self, id: u32, action: String);
    #[zbus(signal)]
    fn notification_closed(&self, id: u32, reason: u32);
}

fn report(error: impl std::fmt::Display) {
    static FIRST: Once = Once::new();
    FIRST.call_once(|| eprintln!("notifications: {error}"));
}

enum Request {
    Show(SystemNotice),
    Remove(String),
}

/// What should be on screen. A request that waits in the queue is dropped once its notice is not in here any more.
type Shown = Arc<Mutex<HashSet<String>>>;

pub(crate) struct Toasts {
    requests: UnboundedSender<Request>,
    shown: Shown,
}

impl Toasts {
    pub fn new(clicks: UnboundedSender<String>, cx: &mut App) -> Self {
        let (requests, queue) = mpsc::unbounded();
        let shown = Shown::default();
        let wanted = shown.clone();
        let mut service = Some(cx.background_executor().spawn(async move {
            if let Err(error) = serve(queue, wanted, clicks).await {
                report(error)
            }
        }));
        let last = requests.clone();
        cx.on_app_quit(move |_| {
            last.close_channel();
            service
                .take()
                .map_or_else(|| futures::future::ready(()).boxed_local(), |service| service.boxed_local())
        })
        .detach();
        Self { requests, shown }
    }
    fn send(&self, request: Request) {
        let _ = self.requests.unbounded_send(request);
    }
}

/// Ends once the channel is closed and everything in it is done.
async fn serve(mut requests: UnboundedReceiver<Request>, wanted: Shown, clicks: UnboundedSender<String>) -> zbus::Result<()> {
    let bus = zbus::connection::Builder::session().method_timeout(TIMEOUT).build().await?;
    let service = ServiceProxy::new(&bus).await?;
    let mut clicked = service.receive_action_invoked().await?.fuse();
    let mut closed = service.receive_notification_closed().await?.fuse();
    let mut shown = HashMap::<String, u32>::new();
    let mut markup = None;
    loop {
        // A click comes with the closing of its notification and has to be looked up first.
        select_biased! {
            signal = clicked.select_next_some() => {
                let id = signal.args()?.id;
                if let Some((notice, _)) = shown.iter().find(|(_, shown)| **shown == id) {
                    let _ = clicks.unbounded_send(notice.clone());
                }
            }
            signal = closed.select_next_some() => {
                let gone = signal.args()?;
                if matches!(gone.reason, DISMISSED | CLOSED) {
                    shown.retain(|_, id| *id != gone.id)
                }
            }
            request = requests.next() => match request {
                None => return Ok(()),
                Some(Request::Remove(notice)) => {
                    if let Some(id) = shown.remove(&notice)
                        && let Err(error) = service.close_notification(id).await
                    {
                        report(error)
                    }
                }
                Some(Request::Show(notice)) => {
                    if markup.is_none() {
                        markup = service.get_capabilities().await.ok().map(|all| all.iter().any(|one| one == "body-markup"))
                    }
                    if !wanted.lock().unwrap().contains(&notice.id) {
                        continue;
                    }
                    let replaces = shown.get(&notice.id).copied().unwrap_or_default();
                    let body = body(&notice, markup.unwrap_or(true));
                    let hints = HashMap::from([("desktop-entry", Variant::from(APP_ID))]);
                    match service.notify("Rokan", replaces, APP_ID, &notice.title, &body, &["default", "default"], hints, -1).await {
                        Ok(id) => {
                            shown.insert(notice.id, id);
                        }
                        Err(error) => report(error),
                    }
                }
            }
        }
    }
}

fn body(notice: &SystemNotice, markup: bool) -> String {
    let lines = [&*notice.subtitle, &*notice.body];
    let text = lines.into_iter().filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n");
    if markup {
        text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
    } else {
        text
    }
}

/// The failures of the cloud backup that were told already, so a restart does not tell them again.
fn sent() -> PathBuf {
    let home = crate::os::home().to_string_lossy().into_owned();
    PathBuf::from(rokan_app::diag::log_default_dir(home, cfg!(debug_assertions))).with_file_name(format!("{APP_ID}.notified"))
}

impl Center for Toasts {
    fn show(&mut self, notice: SystemNotice) {
        self.shown.lock().unwrap().insert(notice.id.clone());
        self.send(Request::Show(notice))
    }
    fn remove(&mut self, id: &str) {
        self.shown.lock().unwrap().remove(id);
        self.send(Request::Remove(id.into()))
    }
    fn clear(&mut self) -> Vec<String> {
        let ids: Vec<_> = self.shown.lock().unwrap().drain().collect();
        for id in &ids {
            self.send(Request::Remove(id.clone()))
        }
        ids
    }
    fn sent(&self) -> Vec<String> {
        std::fs::read_to_string(sent()).unwrap_or_default().lines().map(Into::into).collect()
    }
    fn save(&self, reasons: &[String]) {
        if let Err(error) = std::fs::write(sent(), reasons.join("\n")) {
            report(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::executor::block_on;

    #[test]
    fn body_joins_lines_and_escapes_markup() {
        let notice = |subtitle: &str| SystemNotice {
            subtitle: subtitle.into(),
            body: "<b>a & b</b>".into(),
            ..notice("id", "title")
        };
        assert_eq!(body(&notice("web"), true), "web\n&lt;b&gt;a &amp; b&lt;/b&gt;");
        assert_eq!(body(&notice(""), false), "<b>a & b</b>");
    }

    #[derive(Debug, PartialEq)]
    enum Call {
        Notify(u32, String, String),
        Close(u32),
    }
    struct Fake {
        calls: Mutex<UnboundedSender<Call>>,
        hangs: bool,
    }
    impl Fake {
        fn note(&self, call: Call) {
            self.calls.lock().unwrap().unbounded_send(call).unwrap()
        }
    }
    async fn fake(hangs: bool) -> (zbus::Connection, UnboundedReceiver<Call>) {
        let (calls, called) = mpsc::unbounded();
        let fake = Fake {
            calls: Mutex::new(calls),
            hangs,
        };
        let bus = zbus::connection::Builder::session().serve_at("/org/freedesktop/Notifications", fake);
        (bus.name("org.freedesktop.Notifications").build().await.unwrap(), called)
    }
    fn toasts() -> (Toasts, UnboundedReceiver<Request>) {
        let (requests, queue) = mpsc::unbounded();
        (
            Toasts {
                requests,
                shown: Shown::default(),
            },
            queue,
        )
    }
    fn notice(id: &str, title: &str) -> SystemNotice {
        SystemNotice {
            id: id.into(),
            serial: 1,
            title: title.into(),
            subtitle: String::new(),
            body: "text".into(),
        }
    }
    #[zbus::interface(name = "org.freedesktop.Notifications")]
    impl Fake {
        #[allow(clippy::too_many_arguments)]
        async fn notify(
            &self,
            _app: &str,
            replaces: u32,
            _icon: &str,
            summary: &str,
            body: &str,
            _actions: Vec<String>,
            _hints: HashMap<String, zbus::OwnedVariant>,
            _timeout: i32,
        ) -> u32 {
            self.note(Call::Notify(replaces, summary.into(), body.into()));
            if self.hangs {
                futures::future::pending::<()>().await
            }
            if replaces == 0 { 7 } else { replaces }
        }
        fn close_notification(&self, id: u32) {
            self.note(Call::Close(id))
        }
        fn get_capabilities(&self) -> Vec<String> {
            vec!["actions".into(), "body".into()]
        }
    }

    /// `dbus-run-session -- cargo test --manifest-path desktop/Cargo.toml -- --ignored --test-threads=1 session_bus`
    #[test]
    #[ignore = "needs a session bus of its own"]
    fn session_bus_notifications_replace_answer_and_close() {
        block_on(async {
            let (bus, mut called) = fake(false).await;
            let (mut toasts, queue) = toasts();
            let (clicks, mut clicked) = mpsc::unbounded();
            let wanted = toasts.shown.clone();
            let service = std::thread::spawn(move || block_on(serve(queue, wanted, clicks)));
            toasts.show(notice("host", "one"));
            assert_eq!(called.next().await, Some(Call::Notify(0, "one".into(), "text".into())));
            toasts.show(notice("host", "two"));
            assert_eq!(called.next().await, Some(Call::Notify(7, "two".into(), "text".into())));
            let signal = async |name: &str, body: &(u32, &str)| {
                bus.emit_signal(None::<&str>, "/org/freedesktop/Notifications", "org.freedesktop.Notifications", name, body)
                    .await
                    .unwrap()
            };
            signal("ActionInvoked", &(9, "default")).await;
            signal("ActionInvoked", &(7, "default")).await;
            assert_eq!(clicked.next().await.as_deref(), Some("host"));
            std::thread::sleep(Duration::from_millis(50));
            assert!(clicked.next().now_or_never().is_none());
            toasts.remove("other");
            toasts.remove("host");
            toasts.requests.close_channel();
            assert_eq!(called.next().await, Some(Call::Close(7)));
            service.join().unwrap().unwrap();
        })
    }

    #[test]
    #[ignore = "needs a session bus of its own"]
    fn session_bus_notifications_in_the_queue_are_dropped_by_a_lock() {
        block_on(async {
            let (_bus, mut called) = fake(true).await;
            let (mut toasts, queue) = toasts();
            let wanted = toasts.shown.clone();
            let service = std::thread::spawn(move || block_on(serve(queue, wanted, mpsc::unbounded().0)));
            toasts.show(notice("a", "first"));
            assert_eq!(called.next().await, Some(Call::Notify(0, "first".into(), "text".into())));
            toasts.show(notice("b", "private"));
            assert_eq!(toasts.clear().len(), 2);
            toasts.show(notice("locked", "locked"));
            assert_eq!(called.next().await, Some(Call::Notify(0, "locked".into(), "text".into())));
            toasts.requests.close_channel();
            service.join().unwrap().unwrap();
        })
    }
}
