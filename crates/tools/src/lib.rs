//! Messages with {name}, {time}, {app}, {n} or {names} are templates, which the desktop tools fill in.

mod auth;
mod desktop;
mod jobs;
mod limits;
mod mcp;
mod resolve;
mod run;
mod service;
mod socket;
mod stream;

pub use mcp::serve_mcp;
pub use service::Tools;
pub use socket::serve_socket;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rokan_tools_proto::{ErrorCode, ToolError};

fn error(code: ErrorCode) -> ToolError {
    use ErrorCode::*;
    let message = match code {
        Locked => "Unlock Rokan first.",
        Unavailable => "The Rokan service is unavailable.",
        InvalidKey => "The access key is invalid, expired or revoked.",
        Denied => "This key cannot use this tool or connection.",
        UnknownConnection => "No matching connection is available.",
        AmbiguousConnection => "Several connections match. Use a connection ID.",
        NeedsInteractiveLogin => "Sign in to this connection in Rokan first.",
        HostKeyUntrusted => "Verify the host key in Rokan first.",
        Timeout => "The operation timed out.",
        Cancelled => "The operation was cancelled.",
        RemoteStateUnknown => "Rokan cannot tell whether this took effect on the server. A command may still be running there. Check before trying again.",
        TooLarge => "The operation exceeded the size limit.",
        InvalidArguments => "The tool arguments are invalid.",
        Busy => "This key has reached its concurrent call limit.",
        RemoteError => "The remote operation failed.",
        Unsupported => "This tool is not supported on Windows.",
        NeedsAgent => "Install or update the Rokan agent on this host first.",
        Internal => "Rokan could not process the request.",
        DesktopDenied => "This key has no permission for this desktop tool. The user can change that on Rokan's AI page.",
        DesktopOff => "The user has not allowed AI to use this host's desktop. It is a setting of the host in Rokan.",
        DesktopStopped => "Someone at that computer stopped AI from using its desktop. Do not retry until the user allows it again.",
        DesktopBusy => "Another key is using this desktop: {name}, until {time}.",
        NoUser => "Nobody is signed in to that desktop. Commands and files still work.",
        OtherUser => "That desktop belongs to another account than the one Rokan signs in with.",
        ScreenLocked => "The screen is locked. Commands and files still work.",
        AdminPrompt => "Windows is asking for administrator approval. Only a person at that computer can answer.",
        DesktopUnreachable => "This screen cannot be used right now.",
        AdminWindow => "{app} runs as administrator, so it cannot be read or operated. Ask the user, or use exec.",
        PersonActive => "Someone is using that computer. Try again in {n} seconds, or use a method that leaves the mouse alone.",
        StaleElement => "This element id has expired. Read the window again.",
        WindowGone => "This window no longer exists. List the windows again.",
        WindowMoved => "The window moved or changed size since you last looked. Look again before using coordinates.",
        WindowMinimized => "The window is minimized. Restore it first with the window tool.",
        NotInFront => "The window could not be brought to the front, or another one covers that point. Nothing was sent.",
        InputIgnored => "The window in front, such as the taskbar, takes no input from programs. Bring another window to the front first.",
        NotResponding => "The program is not responding.",
        NotFound => "No single program matches. Candidates: {names}.",
        ClipboardPrivate => "The clipboard holds content that is marked as private.",
        HelperFailed => "The Rokan helper on that computer did not run. Its security software may have blocked it.",
    };
    ToolError {
        code,
        message: message.into(),
        candidates: Vec::new(),
    }
}

const MAX_REQUEST: usize = 16 * 1024 * 1024;

pub struct ServerHandle {
    addr: Option<SocketAddr>,
    path: Option<PathBuf>,
    shutdown: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl ServerHandle {
    pub fn addr(&self) -> Option<SocketAddr> {
        self.addr
    }
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }
    pub fn stop(&self) {
        if let Some(close) = self.shutdown.lock().unwrap().take() {
            close();
        }
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}
