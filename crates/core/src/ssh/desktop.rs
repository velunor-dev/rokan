//! Desktop previews of a Windows host. A `Desktop` keeps one channel to the agent for all its pictures. After an error
//! or an answer that was not awaited to its end the channel is out of step, so the caller drops it and opens another.
//!
//! `Invalid` is an agent that does not know the request, and `Unavailable` one that has no desktop to show. A lost or
//! silent channel, or a picture that cannot be used, is a `Timeout`, so that those two keep their meaning. USE_LIMIT
//! covers the 5 seconds that the agent waits for a helper and the 15 for the work, besides its own turns.
//!
//! A `DesktopLine` is the same for the use of the desktop by AI. It connects without asking anybody, and closing it
//! cancels what is going on over it and gives back what was reserved. Its faults are its own (`UseFault`): an agent that
//! is too old to know the request, one that cannot do what it was asked, a Windows without a desktop (Server Core) and
//! a picture that is too large are different advice. After `Lost` the line cannot be used again.
//!
//! Pictures and the account signed in there stay out of `Debug`, and with it out of the log.

use super::agent::Link;
use super::collect::{DEADLINE, on_runtime};
use super::manage::{ManageFault, transport};
use super::windows::{needs_agent, unsupported};
use super::{ChannelError, ConnectionManager, Line, ManagerError, Mode, Route};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rokan_collect::Request;
use rokan_collect::desktop::{DesktopRequest, DesktopSettings, DesktopUse, Monitor, NoPicture, PictureReply, UseReply};
use rokan_ssh::channel::ChannelOwner;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::timeout;
use uuid::Uuid;

const USE_LIMIT: Duration = Duration::from_secs(35);
const LIMIT: Duration = Duration::from_secs(10);
const JPEG_LIMIT: usize = 1 << 20;

pub struct Desktop {
    link: Link,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Preview {
    Picture(Shot),
    Same,
    None(NoPicture),
}

#[derive(Clone, PartialEq, Eq)]
pub struct Shot {
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub user: String,
    pub monitors: Vec<Monitor>,
    pub jpeg: Arc<[u8]>,
}

impl fmt::Debug for Shot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shot")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

impl Desktop {
    pub async fn picture(&mut self, monitor: u32, known: &str) -> Result<Preview, ManageFault> {
        let known = known.to_owned();
        let body = ask(&mut self.link, DesktopRequest::Picture { monitor, known }).await?;
        preview(&body).ok_or(ManageFault::Timeout)
    }
}

pub struct DesktopLine {
    link: Link,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UseFault {
    NeedsAgent,
    NoDesktop,
    Invalid,
    TooLarge,
    Timeout,
    Failed,
    Lost,
}

impl DesktopLine {
    pub async fn send(&mut self, request: &DesktopUse) -> Result<UseReply, UseFault> {
        let body = self.ask(DesktopRequest::Use(request.clone()).request(), USE_LIMIT).await?;
        serde_json::from_slice(&body).map_err(|_| UseFault::NeedsAgent)
    }

    /// Shows the agent that this line is still wanted, and says whether AI may still use the desktop.
    pub async fn keep(&mut self) -> Result<bool, UseFault> {
        let body = self.ask(DesktopRequest::Settings.request(), LIMIT).await?;
        let settings: DesktopSettings = serde_json::from_slice(&body).map_err(|_| UseFault::NeedsAgent)?;
        Ok(settings.ai && settings.ai_stopped_at.is_none())
    }

    async fn ask(&mut self, request: Request, limit: Duration) -> Result<Vec<u8>, UseFault> {
        let answer = self.link.ask(request, limit).await.map_err(|_| UseFault::Lost)?;
        answer.map_err(|word| match word.as_str() {
            "unsupported" | "request" => UseFault::NeedsAgent,
            "unavailable" => UseFault::NoDesktop,
            "invalid" => UseFault::Invalid,
            "large" => UseFault::TooLarge,
            "timeout" => UseFault::Timeout,
            _ => UseFault::Failed,
        })
    }
}

impl ConnectionManager {
    /// Nothing is sent to a host that does not run Windows.
    pub async fn desktop_line(self: &Arc<Self>, connection: Uuid, route: &Route) -> Result<DesktopLine, ManagerError> {
        let hold = move |entry: Arc<super::manager::Entry>| async move { entry.transport.hold(ChannelOwner::Command(connection)) };
        let attached = self.attach(connection, Some(&route.0), Mode::Unattended, hold).await?;
        if !attached.entry.transport.windows() {
            return Err(unsupported());
        }
        let manager = self.clone();
        on_runtime(&self.runtime, async move {
            let link = match timeout(DEADLINE, Link::if_present(&attached.entry)).await {
                Ok(Ok(Some(link))) => link,
                Ok(Ok(None) | Err(ManageFault::NeedsUpdate | ManageFault::Denied)) => return Err(needs_agent()),
                Ok(Err(_)) => return Err(ManagerError::Channel(ChannelError::Rejected("agent unavailable".into()))),
                Err(_) => return Err(ManagerError::Channel(ChannelError::Timeout)),
            };
            manager.held(Line(attached.entry.id)).await?;
            Ok(DesktopLine { link })
        })
        .await
    }

    pub async fn desktop(self: &Arc<Self>, line: Line) -> Result<Desktop, ManageFault> {
        let manager = self.clone();
        on_runtime(&self.runtime, async move {
            let opened = timeout(DEADLINE, async {
                let entry = manager.held(line).await?;
                let link = Link::open(&entry).await?;
                manager.held(line).await?;
                Ok(Desktop { link })
            });
            match opened.await {
                Ok(Err(ManageFault::Unavailable)) | Err(_) => Err(ManageFault::Timeout),
                Ok(opened) => opened,
            }
        })
        .await
    }

    pub async fn desktop_settings(self: &Arc<Self>, line: Line) -> Result<DesktopSettings, ManageFault> {
        self.settings(line, DesktopRequest::Settings).await
    }

    pub async fn set_desktop_preview(self: &Arc<Self>, line: Line, on: bool) -> Result<DesktopSettings, ManageFault> {
        self.settings(line, DesktopRequest::Set { preview: on }).await
    }

    pub async fn allow_desktop_use(self: &Arc<Self>, line: Line, on: bool) -> Result<DesktopSettings, ManageFault> {
        self.settings(line, DesktopRequest::Allow { on }).await
    }

    async fn settings(self: &Arc<Self>, line: Line, request: DesktopRequest) -> Result<DesktopSettings, ManageFault> {
        let mut desktop = self.desktop(line).await?;
        on_runtime(&self.runtime, async move {
            let body = ask(&mut desktop.link, request).await?;
            serde_json::from_slice(&body).map_err(|_| ManageFault::Timeout)
        })
        .await
    }
}

async fn ask(link: &mut Link, request: DesktopRequest) -> Result<Vec<u8>, ManageFault> {
    let answer = link.ask(request.request(), LIMIT).await;
    answer.map_err(|_| ManageFault::Timeout)?.map_err(transport)
}

fn preview(body: &[u8]) -> Option<Preview> {
    let (id, width, height, jpeg, user, monitors) = match serde_json::from_slice(body).ok()? {
        PictureReply::Same => return Some(Preview::Same),
        PictureReply::None { reason } => return Some(Preview::None(reason)),
        PictureReply::Picture {
            id,
            width,
            height,
            jpeg,
            user,
            monitors,
        } => (id, width, height, jpeg, user, monitors),
    };
    let jpeg = STANDARD.decode(jpeg).ok()?;
    let sized = |side| (1..=8192).contains(&side);
    let usable = jpeg.starts_with(&[0xff, 0xd8]) && jpeg.len() <= JPEG_LIMIT && sized(width) && sized(height) && (1..=16).contains(&monitors.len());
    usable.then(|| {
        Preview::Picture(Shot {
            id,
            width,
            height,
            user,
            monitors,
            jpeg: jpeg.into(),
        })
    })
}
