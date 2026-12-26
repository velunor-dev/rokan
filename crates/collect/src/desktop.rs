//! Requests about the desktop of a Windows host. Pictures are JPEG in base64. `known` is the `id` of the picture the
//! client already has, or empty. The `id` covers the monitors too, so a change of theirs gives a new picture. `user`
//! is the account signed in there, without its domain. Monitors are in physical pixels with their scale in percent,
//! ordered by number, and number 0 is the primary one.
//!
//! `stopped_at` is in Unix seconds and set while someone at that computer has stopped the preview. `ai` and
//! `ai_stopped_at` say the same about the use of the desktop by AI, which is off until somebody allows it. An agent from
//! before that sends neither.
//!
//! Pictures, `known`, `user` and `monitors` do not belong in a log or a file, so `Debug` leaves them out.

use std::fmt;

mod action;

use serde::{Deserialize, Serialize};

pub use action::*;

use crate::agent::object;
use crate::{Request, Unknown};

#[derive(Clone, PartialEq, Eq)]
pub enum DesktopRequest {
    Picture { monitor: u32, known: String },
    Settings,
    Set { preview: bool },
    Allow { on: bool },
    Use(DesktopUse),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PictureOf {
    monitor: u32,
    known: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Set {
    preview: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Allow {
    on: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PictureReply {
    Picture {
        id: String,
        width: u32,
        height: u32,
        jpeg: String,
        user: String,
        monitors: Vec<Monitor>,
    },
    Same,
    None {
        reason: NoPicture,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Monitor {
    pub number: u32,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: u32,
    pub primary: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoPicture {
    Locked,
    NoUser,
    OtherUser,
    Off,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopSettings {
    pub preview: bool,
    pub stopped_at: Option<u64>,
    #[serde(default)]
    pub ai: bool,
    #[serde(default)]
    pub ai_stopped_at: Option<u64>,
}

impl fmt::Debug for DesktopRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Picture { monitor, .. } => f.debug_struct("Picture").field("monitor", monitor).finish_non_exhaustive(),
            Self::Settings => f.write_str("Settings"),
            Self::Set { preview } => f.debug_struct("Set").field("preview", preview).finish(),
            Self::Allow { on } => f.debug_struct("Allow").field("on", on).finish(),
            Self::Use(request) => f.debug_tuple("Use").field(request).finish(),
        }
    }
}

impl fmt::Debug for PictureReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Picture { width, height, .. } => f.debug_struct("Picture").field("width", width).field("height", height).finish_non_exhaustive(),
            Self::Same => f.write_str("Same"),
            Self::None { reason } => f.debug_struct("None").field("reason", reason).finish(),
        }
    }
}

impl DesktopRequest {
    pub(crate) fn parse(name: &str, body: Vec<u8>) -> Result<Request, Unknown> {
        let name = match name {
            "desktop.picture" => "desktop.picture",
            "desktop.settings" => "desktop.settings",
            "desktop.set" => "desktop.set",
            "desktop.allow" => "desktop.allow",
            "desktop.use" => "desktop.use",
            _ => return Err(Unknown),
        };
        Ok(Request::Desktop(name, body))
    }

    pub fn request(&self) -> Request {
        let (name, body) = match self {
            Self::Picture { monitor, known } => (
                "desktop.picture",
                serde_json::to_vec(&PictureOf {
                    monitor: *monitor,
                    known: known.clone(),
                }),
            ),
            Self::Settings => ("desktop.settings", Ok(Vec::new())),
            Self::Set { preview } => ("desktop.set", serde_json::to_vec(&Set { preview: *preview })),
            Self::Allow { on } => ("desktop.allow", serde_json::to_vec(&Allow { on: *on })),
            Self::Use(request) => ("desktop.use", serde_json::to_vec(request)),
        };
        Request::Desktop(name, body.expect("numbers, strings and booleans always encode"))
    }

    pub fn decode(name: &str, body: &[u8]) -> Option<Self> {
        match name {
            "desktop.picture" => object(body).map(|PictureOf { monitor, known }| Self::Picture { monitor, known }),
            "desktop.settings" => body.is_empty().then_some(Self::Settings),
            "desktop.set" => object(body).map(|Set { preview }| Self::Set { preview }),
            "desktop.allow" => object(body).map(|Allow { on }| Self::Allow { on }),
            "desktop.use" => object(body).filter(|request: &DesktopUse| request.action.within_limits()).map(Self::Use),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(name: &str, body: &str) -> Option<Result<Request, Unknown>> {
        let mut input = body.as_bytes();
        Request::parse(format!("{name} {}\n", body.len()).as_bytes(), |buffer| {
            std::io::Read::read_exact(&mut input, buffer).ok()
        })
    }

    #[test]
    fn desktop_requests_encode() {
        for (operation, name, body) in [
            (
                DesktopRequest::Picture {
                    monitor: 0,
                    known: "0123456789abcdef".into(),
                },
                "desktop.picture",
                r#"{"monitor":0,"known":"0123456789abcdef"}"#,
            ),
            (DesktopRequest::Settings, "desktop.settings", ""),
            (DesktopRequest::Set { preview: true }, "desktop.set", r#"{"preview":true}"#),
            (DesktopRequest::Allow { on: true }, "desktop.allow", r#"{"on":true}"#),
        ] {
            let request = operation.request();
            assert_eq!(request.line(), format!("{name} {}\n", body.len()));
            assert_eq!(request.body(), body.as_bytes());
            assert_eq!(parse(name, body), Some(Ok(request)));
            assert!(!format!("{operation:?}").contains("0123456789abcdef"));
            assert_eq!(DesktopRequest::decode(name, body.as_bytes()), Some(operation));
        }
        for (name, body) in [
            ("desktop.picture", ""),
            ("desktop.picture", r#"{"monitor":-1,"known":""}"#),
            ("desktop.picture", r#"{"monitor":0}"#),
            ("desktop.settings", "{}"),
            ("desktop.set", "[true]"),
            ("desktop.set", r#"{"preview":true,"extra":0}"#),
            ("desktop.allow", r#"{"ai":true}"#),
            ("desktop.use", "{}"),
            ("desktop.other", ""),
        ] {
            assert_eq!(DesktopRequest::decode(name, body.as_bytes()), None, "{name} {body}");
        }
    }

    #[test]
    fn unknown_desktop_operations_are_unknown() {
        assert_eq!(parse("desktop.other", "{}"), Some(Err(Unknown)));
        assert_eq!(
            parse("desktop.picture", "not json"),
            Some(Ok(Request::Desktop("desktop.picture", b"not json".to_vec())))
        );
    }

    #[test]
    fn desktop_replies_have_the_agreed_shape() {
        let picture = PictureReply::Picture {
            id: "0123456789abcdef".into(),
            width: 640,
            height: 360,
            jpeg: "/9j/".into(),
            user: "Zoë".into(),
            monitors: vec![Monitor {
                number: 0,
                x: -1920,
                y: 0,
                width: 1920,
                height: 1080,
                scale: 150,
                primary: true,
            }],
        };
        let none = |reason| PictureReply::None { reason };
        for (reply, json) in [
            (
                picture,
                concat!(
                    r#"{"state":"picture","id":"0123456789abcdef","width":640,"height":360,"jpeg":"/9j/","user":"Zoë","#,
                    r#""monitors":[{"number":0,"x":-1920,"y":0,"width":1920,"height":1080,"scale":150,"primary":true}]}"#
                ),
            ),
            (PictureReply::Same, r#"{"state":"same"}"#),
            (none(NoPicture::Locked), r#"{"state":"none","reason":"locked"}"#),
            (none(NoPicture::NoUser), r#"{"state":"none","reason":"no_user"}"#),
            (none(NoPicture::OtherUser), r#"{"state":"none","reason":"other_user"}"#),
            (none(NoPicture::Off), r#"{"state":"none","reason":"off"}"#),
            (none(NoPicture::Stopped), r#"{"state":"none","reason":"stopped"}"#),
        ] {
            assert_eq!(serde_json::to_string(&reply).unwrap(), json);
            assert_eq!(serde_json::from_str::<PictureReply>(json).unwrap(), reply);
            let text = format!("{reply:?}");
            assert!(!["/9j/", "Zoë", "0123456789abcdef"].iter().any(|private| text.contains(private)), "{text}");
        }
        for (stopped_at, ai, ai_stopped_at, json) in [
            (None, false, None, r#"{"preview":true,"stopped_at":null,"ai":false,"ai_stopped_at":null}"#),
            (Some(42), true, Some(43), r#"{"preview":true,"stopped_at":42,"ai":true,"ai_stopped_at":43}"#),
        ] {
            let settings = DesktopSettings {
                preview: true,
                stopped_at,
                ai,
                ai_stopped_at,
            };
            assert_eq!(serde_json::to_string(&settings).unwrap(), json);
            assert_eq!(serde_json::from_str::<DesktopSettings>(json).unwrap(), settings);
        }
    }

    #[test]
    fn old_settings_read_as_not_allowed() {
        let settings: DesktopSettings = serde_json::from_str(r#"{"preview":true,"stopped_at":null}"#).unwrap();
        assert_eq!((settings.ai, settings.ai_stopped_at), (false, None));
    }
}
