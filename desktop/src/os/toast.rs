//! The Start menu shortcut and the process must share an AUMID. Keep one WinRT
//! object per tag so its Activated handler survives until replacement or removal.
//! Development builds may have no shortcut. Record just the first system failure.
use crate::notices::Center;
use futures::channel::mpsc::UnboundedSender;
use rokan_app::app::SystemNotice;
use std::{collections::HashMap, sync::Once};
use windows::{
    Data::Xml::Dom::XmlDocument,
    Foundation::TypedEventHandler,
    UI::Notifications::{ToastNotification, ToastNotificationManager as Manager, ToastNotifier},
    core::{HRESULT, HSTRING, Result, h},
};
use windows_registry::CURRENT_USER;
use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

pub use super::installation::AUMID;
const KEY: &str = if cfg!(debug_assertions) { r"Software\Rokan Dev" } else { r"Software\Rokan" };
const REASONS: &str = "cloud.notifiedReason";

fn report(error: impl std::fmt::Display) {
    static FIRST: Once = Once::new();
    FIRST.call_once(|| eprintln!("Windows notifications: {error}"));
}

pub(crate) fn identify() {
    let result = unsafe { SetCurrentProcessExplicitAppUserModelID(HSTRING::from(AUMID).as_ptr()) };
    if let Err(e) = HRESULT(result).ok() {
        report(e);
    }
}

pub(crate) struct Toasts {
    clicks: UnboundedSender<String>,
    notifier: Option<ToastNotifier>,
    active: HashMap<String, ToastNotification>,
}

impl Toasts {
    pub fn new(clicks: UnboundedSender<String>) -> Self {
        Self {
            clicks,
            notifier: Manager::CreateToastNotifierWithId(&HSTRING::from(AUMID)).inspect_err(|e| report(e)).ok(),
            active: HashMap::new(),
        }
    }

    fn hide(&self, toast: &ToastNotification) {
        if let Some(notifier) = &self.notifier
            && let Err(e) = notifier.Hide(toast)
        {
            report(e);
        }
    }

    fn send(&mut self, n: SystemNotice) -> Result<()> {
        let Some(notifier) = &self.notifier else { return Ok(()) };
        let xml = XmlDocument::new()?;
        xml.LoadXml(h!(
            "<toast><visual><binding template=\"ToastGeneric\"><text/><text/><text/></binding></visual></toast>"
        ))?;
        let lines = xml.GetElementsByTagName(h!("text"))?;
        for (i, line) in [n.title, n.subtitle, n.body].into_iter().filter(|s| !s.is_empty()).enumerate() {
            lines.Item(i as u32)?.SetInnerText(&HSTRING::from(line))?;
        }
        let toast = ToastNotification::CreateToastNotification(&xml)?;
        toast.SetTag(&HSTRING::from(&n.id))?;
        toast.SetGroup(h!("rokan"))?;
        let clicks = self.clicks.clone();
        let id = n.id.clone();
        toast.Activated(&TypedEventHandler::new(move |_, _| {
            let _ = clicks.unbounded_send(id.clone());
            Ok(())
        }))?;
        toast.Failed(&TypedEventHandler::new(|_, _| {
            report("toast delivery failed");
            Ok(())
        }))?;
        notifier.Show(&toast)?;
        self.active.insert(n.id, toast);
        Ok(())
    }
}

impl Center for Toasts {
    fn show(&mut self, n: SystemNotice) {
        if let Err(e) = self.send(n) {
            report(e);
        }
    }
    fn remove(&mut self, id: &str) {
        if let Some(toast) = self.active.remove(id) {
            self.hide(&toast);
        }
        if let Err(e) = Manager::History().and_then(|h| h.RemoveGroupedTagWithId(&HSTRING::from(id), h!("rokan"), &HSTRING::from(AUMID))) {
            report(e);
        }
    }
    fn clear(&mut self) -> Vec<String> {
        for toast in self.active.values() {
            self.hide(toast);
        }
        if let Err(e) = Manager::History().and_then(|h| h.ClearWithId(&HSTRING::from(AUMID))) {
            report(e);
        }
        self.active.drain().map(|(id, _)| id).collect()
    }
    fn sent(&self) -> Vec<String> {
        CURRENT_USER.open(KEY).and_then(|k| k.get_multi_string(REASONS)).unwrap_or_default()
    }
    fn save(&self, sent: &[String]) {
        if let Err(e) = CURRENT_USER.create(KEY).and_then(|k| {
            if sent.is_empty() {
                k.remove_value(REASONS)
            } else {
                k.set_multi_string(REASONS.to_owned(), sent)
            }
        }) {
            report(e);
        }
    }
}
