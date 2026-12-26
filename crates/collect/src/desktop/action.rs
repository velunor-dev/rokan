//! What an AI asks of a Windows desktop (`desktop.use`) and what comes back. `owner` tells one user of the desktop from
//! another and is only compared. `name` is the name of the access key, for the notice on that screen.
//!
//! Positions are physical pixels across all monitors and can be negative. A window's id is `<handle>-<process>` in
//! hexadecimal, because Windows uses handles again. An element's id belongs to one reading of one owner.
//! `until` is in Unix seconds. A clipboard image is written from a file on that computer, since a request is limited to
//! BODY_LIMIT. CLICKS is for all targets of a request together, because each click takes a moment.
//!
//! Everything here can hold what somebody has on the screen or types. None of it belongs in a log or a file, so Debug
//! shows the length of these types and nothing else.
//!
//! Text that is typed without `clear` goes behind what an edit control of Windows holds, and in any other program to
//! where the caret is, in place of what is selected there. `typed` counts the characters of all fields that were sent
//! and is missing when the system failed. Windows drops real input while some windows are in front, such as the
//! taskbar: that is `InputIgnored`. Without `complete` not all of the window was searched, so what was not found may
//! still be there.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::Monitor;

pub const TEXT_LIMIT: usize = 100_000;
const CLICKS: usize = 50;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopUse {
    pub owner: String,
    pub name: String,
    pub action: Action,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Windows,
    Screenshot {
        area: Area,
        max_side: u32,
        elements: bool,
    },
    Elements {
        window: String,
        web: bool,
    },
    Find {
        window: Option<String>,
        text: Option<String>,
        title: Option<String>,
    },
    Click {
        targets: Vec<Target>,
        button: Button,
        count: u8,
        hold: Vec<Modifier>,
        method: Method,
    },
    Type {
        fields: Vec<Field>,
        clear: bool,
        enter: bool,
        method: Method,
    },
    Key {
        window: Option<String>,
        keys: String,
        times: u8,
    },
    Scroll {
        target: Target,
        direction: Direction,
        amount: u8,
        method: Method,
    },
    Drag {
        from: Target,
        to: Target,
        hold: Vec<Modifier>,
    },
    Hover {
        target: Target,
    },
    Open {
        program: String,
        arguments: String,
    },
    Window {
        window: String,
        change: Change,
    },
    ReadClipboard,
    WriteClipboard {
        content: Clip,
    },
    Notify {
        title: String,
        text: String,
    },
    Status,
    Reserve {
        minutes: u8,
        purpose: String,
    },
    Release,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Area {
    Monitor { number: u32 },
    Region { place: Rect },
    Window { id: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Target {
    Element { id: String },
    Point { window: String, x: i32, y: i32 },
    Focus { window: String },
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub target: Target,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    Front,
    Move { x: i32, y: i32, size: Option<(u32, u32)> },
    Minimize,
    Maximize,
    Restore,
    Close,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Clip {
    Text { text: String },
    Image { path: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Modifier {
    Ctrl,
    Shift,
    Alt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    Auto,
    Message,
    Accessibility,
    Real,
}

impl Action {
    /// Whether it does something to the desktop, rather than look at it.
    pub fn operates(&self) -> bool {
        !matches!(self, Self::Windows | Self::Screenshot { .. } | Self::Elements { .. } | Self::Find { .. })
    }

    pub(super) fn within_limits(&self) -> bool {
        let short = |text: &str, limit| text.chars().count() <= limit;
        match self {
            Self::Screenshot { area, max_side, elements } => (320..=2576).contains(max_side) && (!elements || matches!(area, Area::Window { .. })),
            Self::Click { targets, count, .. } => (1..=3).contains(count) && (1..=CLICKS).contains(&(targets.len() * usize::from(*count))),
            Self::Type { fields, .. } => (1..=20).contains(&fields.len()) && fields.iter().map(|field| field.text.chars().count()).sum::<usize>() <= TEXT_LIMIT,
            Self::Key { times, .. } => (1..=20).contains(times),
            Self::Scroll { amount, .. } => (1..=50).contains(amount),
            Self::WriteClipboard { content: Clip::Text { text } } => short(text, TEXT_LIMIT),
            Self::Notify { title, text } => short(title, 63) && short(text, 255),
            Self::Reserve { minutes, purpose } => (1..=60).contains(minutes) && short(purpose, 100),
            _ => true,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum UseReply {
    Done {
        method: Option<Method>,
        app: Option<String>,
        role: Option<String>,
        result: Outcome,
    },
    Waiting {
        ahead: u32,
        holder: Option<Holder>,
    },
    Refused {
        reason: Reason,
        app: Option<String>,
        seconds: Option<u32>,
        typed: Option<u32>,
        names: Vec<String>,
    },
}

/// Why nothing was done, in the words an AI gets as the code of the error.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    DesktopOff,
    DesktopStopped,
    NoUser,
    OtherUser,
    ScreenLocked,
    AdminPrompt,
    DesktopUnreachable,
    AdminWindow,
    PersonActive,
    StaleElement,
    WindowGone,
    WindowMoved,
    WindowMinimized,
    NotInFront,
    InputIgnored,
    NotResponding,
    NotFound,
    ClipboardPrivate,
    HelperFailed,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Holder {
    pub name: String,
    pub purpose: Option<String>,
    pub until: u64,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Outcome {
    Nothing,
    Windows(Windows),
    Picture(Picture),
    Elements(Elements),
    Found { found: bool, complete: bool },
    Opened { windows: Vec<Window> },
    Text { text: String, truncated: bool },
    Empty,
    Status(Status),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowState {
    Normal,
    Minimized,
    Maximized,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Window {
    pub id: String,
    pub title: String,
    pub app: String,
    pub place: Rect,
    pub state: WindowState,
    pub front: bool,
    pub admin: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Windows {
    pub windows: Vec<Window>,
    pub monitors: Vec<Monitor>,
}

/// `data` is base64 of a PNG or a JPEG that shows `place`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picture {
    pub place: Rect,
    pub image_width: u32,
    pub image_height: u32,
    pub mime: String,
    pub data: String,
    pub elements: Option<Elements>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Elements {
    pub rows: Vec<Row>,
    pub complete: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Row {
    pub id: String,
    pub depth: u8,
    pub role: String,
    pub name: String,
    pub value: Option<String>,
    pub states: Vec<String>,
    pub place: Rect,
}

/// `person_idle` is how many seconds ago a person used the mouse or the keyboard. `waiting` counts the others in line.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub person_idle: u32,
    pub holder: Option<Holder>,
    pub yours: bool,
    pub waiting: u32,
}

macro_rules! only_the_length {
    ($($name:ident)*) => {$(
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                let length = serde_json::to_vec(self).map_or(0, |bytes| bytes.len());
                write!(f, concat!(stringify!($name), "({} bytes)"), length)
            }
        }
    )*};
}

only_the_length! { DesktopUse Action Field Clip UseReply Holder Outcome Window Windows Picture Elements Row Status }

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::desktop::DesktopRequest;

    const MARK: &str = "private-marker";

    fn actions() -> Vec<(Action, Value)> {
        let id = || "a3f1.12".to_owned();
        let window = || "1a2b-3c4".to_owned();
        let element = || Target::Element { id: id() };
        vec![
            (Action::Windows, json!({"do":"windows"})),
            (
                Action::Screenshot {
                    area: Area::Region {
                        place: Rect {
                            x: -5,
                            y: 0,
                            width: 7,
                            height: 9,
                        },
                    },
                    max_side: 1920,
                    elements: false,
                },
                json!({"do":"screenshot","area":{"kind":"region","place":{"x":-5,"y":0,"width":7,"height":9}},"max_side":1920,"elements":false}),
            ),
            (
                Action::Elements { window: window(), web: true },
                json!({"do":"elements","window":"1a2b-3c4","web":true}),
            ),
            (
                Action::Find {
                    window: Some(window()),
                    text: Some(MARK.into()),
                    title: None,
                },
                json!({"do":"find","window":"1a2b-3c4","text":MARK,"title":null}),
            ),
            (
                Action::Click {
                    targets: vec![element(), Target::Point { window: window(), x: -1, y: 2 }],
                    button: Button::Middle,
                    count: 2,
                    hold: vec![Modifier::Ctrl, Modifier::Shift, Modifier::Alt],
                    method: Method::Auto,
                },
                json!({"do":"click","targets":[{"kind":"element","id":"a3f1.12"},{"kind":"point","window":"1a2b-3c4","x":-1,"y":2}],
                    "button":"middle","count":2,"hold":["ctrl","shift","alt"],"method":"auto"}),
            ),
            (
                Action::Type {
                    fields: vec![Field {
                        target: Target::Focus { window: window() },
                        text: MARK.into(),
                    }],
                    clear: true,
                    enter: false,
                    method: Method::Message,
                },
                json!({"do":"type","fields":[{"target":{"kind":"focus","window":"1a2b-3c4"},"text":MARK}],"clear":true,"enter":false,"method":"message"}),
            ),
            (
                Action::Key {
                    window: None,
                    keys: "win+r".into(),
                    times: 1,
                },
                json!({"do":"key","window":null,"keys":"win+r","times":1}),
            ),
            (
                Action::Scroll {
                    target: element(),
                    direction: Direction::Down,
                    amount: 3,
                    method: Method::Accessibility,
                },
                json!({"do":"scroll","target":{"kind":"element","id":"a3f1.12"},"direction":"down","amount":3,"method":"accessibility"}),
            ),
            (
                Action::Drag {
                    from: element(),
                    to: element(),
                    hold: vec![],
                },
                json!({"do":"drag","from":{"kind":"element","id":"a3f1.12"},"to":{"kind":"element","id":"a3f1.12"},"hold":[]}),
            ),
            (
                Action::Hover { target: element() },
                json!({"do":"hover","target":{"kind":"element","id":"a3f1.12"}}),
            ),
            (
                Action::Open {
                    program: "Notepad".into(),
                    arguments: MARK.into(),
                },
                json!({"do":"open","program":"Notepad","arguments":MARK}),
            ),
            (
                Action::Window {
                    window: window(),
                    change: Change::Move {
                        x: -8,
                        y: 0,
                        size: Some((800, 600)),
                    },
                },
                json!({"do":"window","window":"1a2b-3c4","change":{"kind":"move","x":-8,"y":0,"size":[800,600]}}),
            ),
            (Action::ReadClipboard, json!({"do":"read_clipboard"})),
            (
                Action::WriteClipboard {
                    content: Clip::Text { text: MARK.into() },
                },
                json!({"do":"write_clipboard","content":{"kind":"text","text":MARK}}),
            ),
            (
                Action::Notify {
                    title: MARK.into(),
                    text: MARK.into(),
                },
                json!({"do":"notify","title":MARK,"text":MARK}),
            ),
            (Action::Status, json!({"do":"status"})),
            (
                Action::Reserve {
                    minutes: 60,
                    purpose: MARK.into(),
                },
                json!({"do":"reserve","minutes":60,"purpose":MARK}),
            ),
            (Action::Release, json!({"do":"release"})),
        ]
    }

    fn outcomes() -> Vec<(Outcome, Value)> {
        let place = Rect {
            x: -5,
            y: 0,
            width: 7,
            height: 9,
        };
        let spot = json!({"x":-5,"y":0,"width":7,"height":9});
        let window = Window {
            id: "1a2b-3c4".into(),
            title: MARK.into(),
            app: "excel.exe".into(),
            place,
            state: WindowState::Maximized,
            front: true,
            admin: false,
        };
        let shown = json!({"id":"1a2b-3c4","title":MARK,"app":"excel.exe","place":spot,"state":"maximized","front":true,"admin":false});
        let monitor = Monitor {
            number: 0,
            x: 0,
            y: 0,
            width: 2560,
            height: 1440,
            scale: 150,
            primary: true,
        };
        let elements = Elements {
            rows: vec![Row {
                id: "a3f1.12".into(),
                depth: 2,
                role: "edit".into(),
                name: MARK.into(),
                value: Some(MARK.into()),
                states: vec!["disabled".into()],
                place,
            }],
            complete: false,
        };
        let rows = json!([{"id":"a3f1.12","depth":2,"role":"edit","name":MARK,"value":MARK,"states":["disabled"],"place":spot}]);
        vec![
            (Outcome::Nothing, json!({"kind":"nothing"})),
            (
                Outcome::Windows(Windows {
                    windows: vec![window.clone()],
                    monitors: vec![monitor],
                }),
                json!({"kind":"windows","windows":[shown],
                    "monitors":[{"number":0,"x":0,"y":0,"width":2560,"height":1440,"scale":150,"primary":true}]}),
            ),
            (
                Outcome::Picture(Picture {
                    place,
                    image_width: 7,
                    image_height: 9,
                    mime: "image/png".into(),
                    data: MARK.into(),
                    elements: Some(elements.clone()),
                }),
                json!({"kind":"picture","place":spot,"image_width":7,"image_height":9,"mime":"image/png","data":MARK,
                    "elements":{"rows":rows,"complete":false}}),
            ),
            (Outcome::Elements(elements), json!({"kind":"elements","rows":rows,"complete":false})),
            (
                Outcome::Found { found: true, complete: true },
                json!({"kind":"found","found":true,"complete":true}),
            ),
            (Outcome::Opened { windows: vec![window] }, json!({"kind":"opened","windows":[shown]})),
            (
                Outcome::Text {
                    text: MARK.into(),
                    truncated: true,
                },
                json!({"kind":"text","text":MARK,"truncated":true}),
            ),
            (Outcome::Empty, json!({"kind":"empty"})),
            (
                Outcome::Status(Status {
                    person_idle: 12,
                    holder: Some(Holder {
                        name: MARK.into(),
                        purpose: Some(MARK.into()),
                        until: 42,
                    }),
                    yours: false,
                    waiting: 1,
                }),
                json!({"kind":"status","person_idle":12,"holder":{"name":MARK,"purpose":MARK,"until":42},"yours":false,"waiting":1}),
            ),
        ]
    }

    fn replies() -> Vec<(UseReply, Value)> {
        let mut replies: Vec<(UseReply, Value)> = outcomes()
            .into_iter()
            .map(|(result, json)| {
                let reply = UseReply::Done {
                    method: Some(Method::Real),
                    app: Some("excel.exe".into()),
                    role: None,
                    result,
                };
                (reply, json!({"state":"done","method":"real","app":"excel.exe","role":null,"result":json}))
            })
            .collect();
        replies.push((UseReply::Waiting { ahead: 2, holder: None }, json!({"state":"waiting","ahead":2,"holder":null})));
        replies.push((
            UseReply::Refused {
                reason: Reason::PersonActive,
                app: None,
                seconds: Some(60),
                typed: Some(40),
                names: vec![MARK.into()],
            },
            json!({"state":"refused","reason":"person_active","app":null,"seconds":60,"typed":40,"names":[MARK]}),
        ));
        replies
    }

    fn asked(action: Action) -> DesktopRequest {
        DesktopRequest::Use(DesktopUse {
            owner: "key:session".into(),
            name: "Claude".into(),
            action,
        })
    }

    #[test]
    fn desktop_use_round_trips() {
        for (action, json) in actions() {
            let looks = ["windows", "screenshot", "elements", "find"].iter().any(|name| json["do"] == *name);
            assert_eq!(action.operates(), !looks, "{json}");
            let request = asked(action);
            let body = request.request().body();
            assert_eq!(
                serde_json::from_slice::<Value>(&body).unwrap(),
                json!({"owner":"key:session","name":"Claude","action":json})
            );
            assert_eq!(DesktopRequest::decode("desktop.use", &body), Some(request));
        }
        for (reply, json) in replies() {
            assert_eq!(serde_json::to_value(&reply).unwrap(), json);
            assert_eq!(serde_json::from_value::<UseReply>(json).unwrap(), reply);
        }
    }

    #[test]
    fn desktop_use_hides_its_content() {
        for (action, json) in actions() {
            assert!(!format!("{:?}", asked(action)).contains(MARK), "{json}");
        }
        for (reply, _) in replies() {
            let shown = format!("{reply:?}");
            assert!(shown.starts_with("UseReply(") && !shown.contains(MARK), "{shown}");
        }
    }

    #[test]
    fn requests_beyond_the_limits_are_invalid() {
        let refused = |action: Value| {
            let body = json!({"owner":"a","name":"b","action":action}).to_string();
            DesktopRequest::decode("desktop.use", body.as_bytes()).is_none()
        };
        let element = json!({"kind":"element","id":"1.1"});
        let typed = |length: usize| json!({"do":"type","fields":[{"target":element,"text":"中".repeat(length)}],"clear":false,"enter":false,"method":"auto"});
        let clicks =
            |targets: usize, count: u8| json!({"do":"click","targets":vec![&element; targets],"button":"left","count":count,"hold":[],"method":"auto"});
        assert!(!refused(typed(TEXT_LIMIT)));
        assert!(!refused(clicks(50, 1)) && !refused(clicks(16, 3)));
        for action in [
            typed(TEXT_LIMIT + 1),
            json!({"do":"type","fields":[],"clear":false,"enter":false,"method":"auto"}),
            json!({"do":"click","targets":[],"button":"left","count":1,"hold":[],"method":"auto"}),
            json!({"do":"click","targets":[element],"button":"left","count":4,"hold":[],"method":"auto"}),
            clicks(51, 1),
            clicks(26, 2),
            clicks(17, 3),
            json!({"do":"screenshot","area":{"kind":"monitor","number":0},"max_side":1920,"elements":true}),
            json!({"do":"screenshot","area":{"kind":"monitor","number":0},"max_side":2577,"elements":false}),
            json!({"do":"key","window":null,"keys":"a","times":0}),
            json!({"do":"scroll","target":element,"direction":"up","amount":51,"method":"auto"}),
            json!({"do":"reserve","minutes":61,"purpose":""}),
            json!({"do":"notify","title":"x".repeat(64),"text":""}),
            json!({"do":"elements","window":"1-1","web":false,"extra":1}),
            json!({"do":"other"}),
        ] {
            let what = action["do"].clone();
            assert!(refused(action), "{what}");
        }
    }
}
