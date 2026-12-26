//! What an AI does with the desktop of a Windows host. Each call has a connection to the agent of its own, and closing
//! that cancels it. Permission and records are here. The host's own switch, the line for the mouse and what a person at
//! that computer stops are up to the agent.
//!
//! Titles, text, keys, pictures and purposes go to the AI and nowhere else. `prepare` replaces the arguments with what
//! may be recorded, before anything can fail, and also when the call is refused. The program and the method come from
//! the reply.
//!
//! The mouse belongs to an owner, which is a session of a key, since one key often serves several clients. Without
//! sessions it is the key. A reservation lasts as long as the connection it was made over, which `Reservations` keeps
//! open. Dropping an entry closes it. The agent closes a connection after five minutes without a request, so a request
//! goes over each every two (`KEEP`).
//!
//! Some clients give up on a call after 60 seconds, so nothing here waits longer than 45 for its turn or for the screen.
//!
//! AI clients often name the window beside an element. The id of an element already belongs to its window, so the window is
//! ignored. A point beside an element is refused, since either could be meant.
//!
//! An operation whose reply is missing may have happened. Others were refused before anything was done, or say how much
//! was typed.
//!
//! What is waited for is gone only once a search of the whole window did not find it.

use std::collections::HashMap;
use std::fmt::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use rokan_core::collect::desktop::{
    Action, Area, Change, Clip, DesktopUse, Elements, Field, Holder, Modifier, Outcome, Picture, Reason, Rect, Status, TEXT_LIMIT, Target, UseReply,
};
use rokan_core::ssh::{ConnectionManager, DesktopLine, Route, UseFault};
use rokan_core::vault::open::Vault;
use rokan_tools_proto::{ErrorCode, ToolError, ToolInfo, ToolName};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::watch;
use tokio::task::AbortHandle;
use tokio::time::{Instant, interval_at, sleep, sleep_until, timeout};
use uuid::Uuid;

use crate::run::manager_error;
use crate::{auth, error};

const AGAIN: Duration = Duration::from_millis(500);
const PATIENCE: Duration = Duration::from_secs(45);
const LOOK: Duration = Duration::from_secs(1);
const KEEP: Duration = Duration::from_secs(120);
const CLICKS: u64 = 50;

pub enum Work {
    Do(Action),
    Wait { time: Duration, until: Option<Action>, gone: bool },
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Owner {
    pub key: Uuid,
    pub session: Option<String>,
}

impl fmt::Display for Owner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.key)?;
        self.session.as_ref().map_or(Ok(()), |session| write!(f, ":{session}"))
    }
}

/// Reads the arguments of a desktop tool and leaves what may be recorded in their place. The error is for the AI.
pub fn prepare(info: &ToolInfo, args: &mut Value) -> Result<Work, String> {
    let given = args.take();
    *args = record(info, &given);
    work(info.name, &given)
}

fn characters(value: &Value) -> usize {
    value.as_str().map_or(0, |text| text.chars().count())
}

fn record(info: &ToolInfo, given: &Value) -> Value {
    let mut record = json!({});
    if let Some(known) = info.params_schema["properties"]["action"]["enum"].as_array()
        && known.contains(&given["action"])
    {
        record["action"] = given["action"].clone();
    }
    let mut targets = 0;
    match info.name {
        ToolName::Screenshot => {
            record["area"] = match (&given["window"], &given["x"]) {
                (Value::String(_), _) => "window",
                (_, Value::Number(_)) => "region",
                _ => "screen",
            }
            .into();
        }
        ToolName::Click => targets = given["elements"].as_array().map_or(0, Vec::len),
        ToolName::Type => {
            let fields = given["fields"].as_array().map_or(&[][..], Vec::as_slice);
            targets = fields.len();
            let typed = characters(&given["text"]) + fields.iter().map(|field| characters(&field["text"])).sum::<usize>();
            record["chars"] = typed.into();
        }
        ToolName::Notify => record["chars"] = (characters(&given["title"]) + characters(&given["text"])).into(),
        ToolName::Clipboard if given["text"].is_string() => record["chars"] = characters(&given["text"]).into(),
        _ => {}
    }
    if targets > 1 {
        record["targets"] = targets.into();
    }
    record
}

struct Args<'a>(&'a Value);

impl Args<'_> {
    fn has(&self, name: &str) -> bool {
        !self.0[name].is_null()
    }

    fn text(&self, name: &str) -> Option<String> {
        self.0[name].as_str().map(str::to_owned)
    }

    fn flag(&self, name: &str) -> bool {
        self.0[name] == true
    }

    fn read<T: DeserializeOwned>(&self, name: &str) -> Result<T, String> {
        serde_json::from_value(self.0[name].clone()).map_err(|_| format!("{name} is missing or out of range."))
    }

    fn end(&self, element: &str, x: &str, y: &str) -> Result<Target, String> {
        match (self.text(element), self.text("window")) {
            (Some(id), _) if !self.has(x) && !self.has(y) => Ok(Target::Element { id }),
            (None, Some(window)) if self.has(x) && self.has(y) => Ok(Target::Point {
                window,
                x: self.read(x)?,
                y: self.read(y)?,
            }),
            _ => Err(format!("Give either {element}, or window with {x} and {y}.")),
        }
    }

    fn click(&self) -> Result<Action, String> {
        let targets = match self.0["elements"].as_array() {
            None => vec![self.end("element", "x", "y")?],
            Some(_) if ["element", "x", "y"].iter().any(|name| self.has(name)) => {
                return Err("Give either elements, or a single element or point.".into());
            }
            Some(ids) => ids
                .iter()
                .filter_map(|id| id.as_str())
                .map(|id| Target::Element { id: id.to_owned() })
                .collect(),
        };
        let count: u8 = self.read("count")?;
        if targets.len() as u64 * u64::from(count) > CLICKS {
            return Err(format!("At most {CLICKS} clicks in one call, all targets together."));
        }
        Ok(Action::Click {
            targets,
            button: self.read("button")?,
            count,
            hold: self.hold()?,
            method: self.read("method")?,
        })
    }

    fn hold(&self) -> Result<Vec<Modifier>, String> {
        if self.has("hold") { self.read("hold") } else { Ok(Vec::new()) }
    }

    fn typing(&self) -> Result<Action, String> {
        let single = ["element", "text"].iter().any(|name| self.has(name));
        let fields = match self.0["fields"].as_array() {
            Some(_) if single => return Err("Give either fields, or text with element or window.".into()),
            Some(fields) => fields
                .iter()
                .filter_map(|field| {
                    Some(Field {
                        target: Target::Element {
                            id: field["element"].as_str()?.to_owned(),
                        },
                        text: field["text"].as_str()?.to_owned(),
                    })
                })
                .collect(),
            None => {
                let target = match (self.text("element"), self.text("window")) {
                    (Some(id), _) => Target::Element { id },
                    (None, Some(window)) => Target::Focus { window },
                    _ => return Err("Give text with either element or window, or fields.".into()),
                };
                let text = self.text("text").ok_or("Give text with either element or window, or fields.")?;
                vec![Field { target, text }]
            }
        };
        if fields.iter().map(|field| field.text.chars().count()).sum::<usize>() > TEXT_LIMIT {
            return Err("At most 100,000 characters in one call.".into());
        }
        Ok(Action::Type {
            fields,
            clear: self.flag("clear"),
            enter: self.flag("enter"),
            method: self.read("method")?,
        })
    }

    fn area(&self) -> Result<Area, String> {
        let region = ["x", "y", "width", "height"].map(|name| self.has(name));
        if self.flag("elements") && !self.has("window") {
            return Err("elements needs window.".into());
        }
        match (self.text("window"), self.has("monitor"), region.contains(&true)) {
            (Some(id), false, false) => Ok(Area::Window { id }),
            (None, true, false) => Ok(Area::Monitor { number: self.read("monitor")? }),
            (None, false, false) => Ok(Area::Monitor { number: 0 }),
            (None, false, true) if !region.contains(&false) => Ok(Area::Region {
                place: Rect {
                    x: self.read("x")?,
                    y: self.read("y")?,
                    width: self.read("width")?,
                    height: self.read("height")?,
                },
            }),
            (None, false, true) => Err("A region needs x, y, width and height.".into()),
            _ => Err("Give only one of window, monitor and a region.".into()),
        }
    }

    fn change(&self) -> Result<Action, String> {
        let action = self.text("action").unwrap_or_default();
        if action == "open" {
            return Ok(Action::Open {
                program: self.text("program").ok_or("open needs program.")?,
                arguments: self.text("arguments").unwrap_or_default(),
            });
        }
        let window = self.text("window").ok_or_else(|| format!("{action} needs window."))?;
        let change = match action.as_str() {
            "front" => Change::Front,
            "minimize" => Change::Minimize,
            "maximize" => Change::Maximize,
            "restore" => Change::Restore,
            "close" => Change::Close,
            _ if !self.has("x") || !self.has("y") => return Err("move needs x and y.".into()),
            _ if self.has("width") != self.has("height") => return Err("Give width and height together.".into()),
            _ => Change::Move {
                x: self.read("x")?,
                y: self.read("y")?,
                size: if self.has("width") {
                    Some((self.read("width")?, self.read("height")?))
                } else {
                    None
                },
            },
        };
        Ok(Action::Window { window, change })
    }
}

fn work(tool: ToolName, given: &Value) -> Result<Work, String> {
    let args = Args(given);
    let needed = |name: &str| args.text(name).ok_or_else(|| format!("{name} is missing."));
    Ok(Work::Do(match tool {
        ToolName::Windows => Action::Windows,
        ToolName::Screenshot => Action::Screenshot {
            area: args.area()?,
            max_side: args.read("max_side")?,
            elements: args.flag("elements"),
        },
        ToolName::Elements => Action::Elements {
            window: needed("window")?,
            web: args.flag("web"),
        },
        ToolName::Wait => {
            let [window, text, title] = ["window", "text", "title"].map(|name| args.text(name));
            let gone = args.flag("gone");
            if text.is_some() && window.is_none() {
                return Err("text needs window.".into());
            }
            let until = (window.is_some() || title.is_some()).then_some(Action::Find { window, text, title });
            if gone && until.is_none() {
                return Err("gone needs window or title.".into());
            }
            return Ok(Work::Wait {
                time: Duration::from_secs(args.read("seconds")?),
                until,
                gone,
            });
        }
        ToolName::Click => args.click()?,
        ToolName::Type => args.typing()?,
        ToolName::Key => {
            let (keys, window) = (needed("keys")?, args.text("window"));
            if window.is_none() && !keys.split('+').any(|key| key.trim().eq_ignore_ascii_case("win")) {
                return Err("Give window, unless keys contain win.".into());
            }
            Action::Key {
                window,
                keys,
                times: args.read("times")?,
            }
        }
        ToolName::Scroll => Action::Scroll {
            target: args.end("element", "x", "y")?,
            direction: args.read("direction")?,
            amount: args.read("amount")?,
            method: args.read("method")?,
        },
        ToolName::Drag => Action::Drag {
            from: args.end("element", "x", "y")?,
            to: args.end("to_element", "to_x", "to_y")?,
            hold: args.hold()?,
        },
        ToolName::Hover => Action::Hover {
            target: args.end("element", "x", "y")?,
        },
        ToolName::Window => args.change()?,
        ToolName::Clipboard => match (given["action"].as_str(), args.text("text"), args.text("image_path")) {
            (Some("read"), None, None) => Action::ReadClipboard,
            (Some("read"), ..) => return Err("text and image_path are for write.".into()),
            (_, Some(text), None) => Action::WriteClipboard { content: Clip::Text { text } },
            (_, None, Some(path)) => Action::WriteClipboard { content: Clip::Image { path } },
            _ => return Err("write needs either text or image_path.".into()),
        },
        ToolName::Notify => Action::Notify {
            title: needed("title")?,
            text: needed("text")?,
        },
        ToolName::Desktop => match given["action"].as_str() {
            Some("status") => Action::Status,
            Some("reserve") => Action::Reserve {
                minutes: args.read("minutes")?,
                purpose: args.text("purpose").unwrap_or_default(),
            },
            _ => Action::Release,
        },
        _ => return Err("This is not a desktop tool.".into()),
    }))
}

pub fn invalid(message: String) -> ToolError {
    ToolError {
        message,
        ..error(ErrorCode::InvalidArguments)
    }
}

pub struct Done {
    pub value: Value,
    /// The connection of a new reservation and when that ends.
    pub reserved: Option<(DesktopLine, Instant)>,
}

/// A call to the desktop of one host.
pub struct Call<'a> {
    pub manager: &'a Arc<ConnectionManager>,
    pub host: Uuid,
    pub route: Route,
    pub owner: String,
    pub name: String,
    pub record: &'a mut Value,
    /// Whether something may have happened there that no reply has told of.
    pub started: &'a mut bool,
}

trait Ask {
    fn ask(&mut self, action: &Action) -> impl Future<Output = Result<UseReply, ToolError>> + Send;
}

struct Agent<'a> {
    line: DesktopLine,
    owner: &'a str,
    name: &'a str,
    started: &'a mut bool,
}

impl Ask for Agent<'_> {
    async fn ask(&mut self, action: &Action) -> Result<UseReply, ToolError> {
        let changes = action.operates() && !matches!(action, Action::Status | Action::ReadClipboard);
        let request = DesktopUse {
            owner: self.owner.to_owned(),
            name: self.name.to_owned(),
            action: action.clone(),
        };
        *self.started = changes;
        let reply = self.line.send(&request).await;
        *self.started = changes && reply.is_err();
        reply.map_err(|fault| fault_error(fault, changes))
    }
}

impl Call<'_> {
    pub async fn execute(mut self, work: Work) -> Result<Done, ToolError> {
        let done = |value| Done { value, reserved: None };
        match work {
            Work::Wait { time, until: None, .. } => {
                sleep(time).await;
                Ok(done(json!({"waited": time.as_secs()})))
            }
            Work::Wait { time, until: Some(find), gone } => {
                let found = wait(&mut self.open().await?, time, &find, gone).await?;
                Ok(done(json!({"found": found})))
            }
            Work::Do(action) => {
                let mut agent = self.open().await?;
                let reply = in_turn(&mut agent, &action).await?;
                let line = agent.line;
                let mut value = self.told(reply)?;
                if let (Action::ReadClipboard, Some(parts)) = (&action, value.as_object_mut()) {
                    parts.retain(|name, _| name != "area" && name != "scale");
                }
                let reserved = match action {
                    Action::Reserve { minutes, .. } => Some((line, Instant::now() + Duration::from_secs(u64::from(minutes) * 60))),
                    _ => None,
                };
                Ok(Done { value, reserved })
            }
        }
    }

    async fn open(&mut self) -> Result<Agent<'_>, ToolError> {
        let opened = self.manager.desktop_line(self.host, &self.route).await;
        let line = opened.map_err(|fault| match manager_error(fault) {
            ErrorCode::Unsupported => no_desktop(),
            code => error(code),
        })?;
        Ok(Agent {
            line,
            owner: &self.owner,
            name: &self.name,
            started: self.started,
        })
    }

    fn told(&mut self, reply: UseReply) -> Result<Value, ToolError> {
        let (method, app, role, result) = match reply {
            UseReply::Done { method, app, role, result } => (method, app, role, result),
            UseReply::Refused {
                reason,
                app,
                seconds,
                typed,
                names,
            } => {
                if let Some(typed) = typed {
                    self.record["chars"] = typed.into();
                }
                self.note("app", app.as_deref());
                return Err(refusal(reason, app, seconds, typed, &names));
            }
            UseReply::Waiting { holder, .. } => return Err(busy(holder)),
        };
        let method = method.map(|method| json!(method));
        self.note("app", app.as_deref());
        self.note("method", method.as_ref().and_then(Value::as_str));
        self.note("role", role.as_deref());
        if let Outcome::Elements(elements) | Outcome::Picture(Picture { elements: Some(elements), .. }) = &result {
            self.record["elements"] = elements.rows.len().into();
        }
        let mut value = shown(result);
        for (name, part) in [("method", method), ("app", app.map(Value::from)), ("role", role.map(Value::from))] {
            if let Some(part) = part {
                value[name] = part;
            }
        }
        if value == json!({}) {
            value["done"] = true.into();
        }
        Ok(value)
    }

    fn note(&mut self, name: &str, value: Option<&str>) {
        if let Some(value) = value {
            self.record[name] = value.into();
        }
    }
}

async fn in_turn(agent: &mut impl Ask, action: &Action) -> Result<UseReply, ToolError> {
    let end = Instant::now() + PATIENCE;
    loop {
        match agent.ask(action).await? {
            UseReply::Waiting { .. } if Instant::now() + AGAIN < end => sleep(AGAIN).await,
            reply => return Ok(reply),
        }
    }
}

async fn wait(agent: &mut impl Ask, time: Duration, find: &Action, gone: bool) -> Result<bool, ToolError> {
    let looking = async {
        loop {
            let next = Instant::now() + LOOK;
            match agent.ask(find).await? {
                UseReply::Done {
                    result: Outcome::Found { found, complete },
                    ..
                } if if gone { !found && complete } else { found } => return Ok(true),
                UseReply::Refused {
                    reason: Reason::WindowGone, ..
                } if gone => return Ok(true),
                UseReply::Refused {
                    reason,
                    app,
                    seconds,
                    typed,
                    names,
                } => return Err(refusal(reason, app, seconds, typed, &names)),
                _ => sleep_until(next).await,
            }
        }
    };
    timeout(time, looking).await.unwrap_or(Ok(false))
}

fn no_desktop() -> ToolError {
    ToolError {
        message: "This host has no Windows desktop.".into(),
        ..error(ErrorCode::Unsupported)
    }
}

fn fault_error(fault: UseFault, changes: bool) -> ToolError {
    let failed = |message: &str| ToolError {
        message: message.into(),
        ..error(ErrorCode::RemoteError)
    };
    match fault {
        UseFault::NeedsAgent => error(ErrorCode::NeedsAgent),
        UseFault::NoDesktop => no_desktop(),
        UseFault::Invalid => invalid("The desktop cannot do this with these arguments. Look again, or use another method.".into()),
        UseFault::TooLarge => error(ErrorCode::TooLarge),
        UseFault::Timeout | UseFault::Lost if changes => error(ErrorCode::RemoteStateUnknown),
        UseFault::Timeout | UseFault::Lost => error(ErrorCode::Timeout),
        UseFault::Failed if changes => failed("The desktop could not finish this, and part of it may have happened. Look before trying again."),
        UseFault::Failed => failed("The desktop could not answer this. Try again."),
    }
}

fn busy(holder: Option<Holder>) -> ToolError {
    let fault = error(ErrorCode::DesktopBusy);
    let message = match holder {
        Some(Holder { name, until, .. }) => fault.message.replace("{time}", &clock(until)).replace("{name}", &name),
        None => "Another key is using this desktop. Try again.".into(),
    };
    ToolError { message, ..fault }
}

fn clock(unix: u64) -> String {
    format!("{:02}:{:02} UTC", unix / 3600 % 24, unix / 60 % 60)
}

fn code(reason: Reason) -> ErrorCode {
    match reason {
        Reason::DesktopOff => ErrorCode::DesktopOff,
        Reason::DesktopStopped => ErrorCode::DesktopStopped,
        Reason::NoUser => ErrorCode::NoUser,
        Reason::OtherUser => ErrorCode::OtherUser,
        Reason::ScreenLocked => ErrorCode::ScreenLocked,
        Reason::AdminPrompt => ErrorCode::AdminPrompt,
        Reason::DesktopUnreachable => ErrorCode::DesktopUnreachable,
        Reason::AdminWindow => ErrorCode::AdminWindow,
        Reason::PersonActive => ErrorCode::PersonActive,
        Reason::StaleElement => ErrorCode::StaleElement,
        Reason::WindowGone => ErrorCode::WindowGone,
        Reason::WindowMoved => ErrorCode::WindowMoved,
        Reason::WindowMinimized => ErrorCode::WindowMinimized,
        Reason::NotInFront => ErrorCode::NotInFront,
        Reason::InputIgnored => ErrorCode::InputIgnored,
        Reason::NotResponding => ErrorCode::NotResponding,
        Reason::NotFound => ErrorCode::NotFound,
        Reason::ClipboardPrivate => ErrorCode::ClipboardPrivate,
        Reason::HelperFailed => ErrorCode::HelperFailed,
    }
}

fn refusal(reason: Reason, app: Option<String>, seconds: Option<u32>, typed: Option<u32>, names: &[String]) -> ToolError {
    let fault = error(code(reason));
    let mut message = if reason == Reason::NotFound && names.is_empty() {
        "No program matches.".into()
    } else {
        fault
            .message
            .replace("{app}", app.as_deref().unwrap_or("That window"))
            .replace("{n}", &seconds.unwrap_or(60).to_string())
            .replace("{names}", &names.join(", "))
    };
    if let Some(typed) = typed.filter(|typed| *typed > 0) {
        write!(message, " {typed} characters were already typed.").unwrap();
    }
    ToolError { message, ..fault }
}

fn shown(result: Outcome) -> Value {
    match result {
        Outcome::Nothing => json!({}),
        Outcome::Windows(windows) => json!(windows),
        Outcome::Opened { windows } => json!({"windows": windows}),
        Outcome::Picture(picture) => pictured(picture),
        Outcome::Elements(elements) => listed(&elements),
        Outcome::Found { found, .. } => json!({"found": found}),
        Outcome::Text { text, truncated } => json!({"text": text, "truncated": truncated}),
        Outcome::Empty => json!({"empty": true}),
        Outcome::Status(Status {
            person_idle,
            holder,
            yours,
            waiting,
        }) => {
            let holder = holder.map(|holder| json!({"name": holder.name, "purpose": holder.purpose, "until": clock(holder.until)}));
            json!({"person_idle_seconds": person_idle, "holder": holder, "yours": yours, "waiting": waiting})
        }
    }
}

fn pictured(picture: Picture) -> Value {
    let Rect { x, y, width, height } = picture.place;
    let scale = (f64::from(picture.image_width) / f64::from(width) * 1e6).round() / 1e6;
    let mut value = picture.elements.as_ref().map_or_else(|| json!({}), listed);
    value["area"] = json!({"x": x, "y": y, "width": width, "height": height});
    value["scale"] = scale.into();
    value["picture"] = json!({"width": picture.image_width, "height": picture.image_height});
    value["image"] = json!({"mime": picture.mime, "data": picture.data});
    value
}

fn listed(elements: &Elements) -> Value {
    let mut lines = String::new();
    for row in &elements.rows {
        let Rect { x, y, width, height } = row.place;
        let indent = usize::from(row.depth) * 2;
        write!(lines, "{:indent$}{} {}", "", row.id, row.role).unwrap();
        if !row.name.is_empty() {
            write!(lines, " {}", json!(row.name)).unwrap();
        }
        write!(lines, " {x},{y} {width}x{height}").unwrap();
        for state in &row.states {
            write!(lines, " {state}").unwrap();
        }
        if let Some(value) = &row.value {
            write!(lines, " = {}", json!(value)).unwrap();
        }
        lines.push('\n');
    }
    json!({"elements": lines, "complete": elements.complete})
}

/// The size of the picture in a result, if it has one.
pub fn picture_bytes(value: &Value) -> Option<usize> {
    let data = value["image"]["data"].as_str()?;
    Some(STANDARD.decode(data).map_or(data.len(), |bytes| bytes.len()))
}

#[derive(Default)]
pub struct Reservations(Mutex<HashMap<(Uuid, Owner), Kept>>);

struct Kept(AbortHandle);

impl Drop for Kept {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Reservations {
    /// Keeps the connection open until the reservation ends, AI may no longer use the desktop, the key no longer
    /// reaches the host, the line breaks or Rokan locks.
    pub fn keep(&self, vault: Arc<Mutex<Vault>>, (host, owner): (Uuid, Owner), mut line: DesktopLine, end: Instant, mut locked: watch::Receiver<bool>) {
        let key = owner.key;
        let task = tokio::spawn(async move {
            let keeping = async {
                let mut again = interval_at(Instant::now() + KEEP, KEEP);
                loop {
                    again.tick().await;
                    if line.keep().await != Ok(true) {
                        return;
                    }
                }
            };
            tokio::select! {
                () = keeping => {}
                () = sleep_until(end) => {}
                () = auth::out_of_reach(vault, key, host) => {}
                _ = locked.wait_for(|locked| *locked) => {}
            }
        });
        let mut kept = self.0.lock().unwrap();
        kept.retain(|_, Kept(task)| !task.is_finished());
        kept.insert((host, owner), Kept(task.abort_handle()));
    }

    pub fn release(&self, host: Uuid, owner: &Owner) {
        self.0.lock().unwrap().remove(&(host, owner.clone()));
    }

    pub fn revoked(&self, key: Uuid) {
        self.0.lock().unwrap().retain(|(_, owner), _| owner.key != key);
    }

    pub fn left(&self, session: &str) {
        self.0.lock().unwrap().retain(|(_, owner), _| owner.session.as_deref() != Some(session));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Script {
        asked: u32,
        takes: Duration,
        replies: std::vec::IntoIter<UseReply>,
        then: Option<UseReply>,
    }

    impl Ask for Script {
        async fn ask(&mut self, _: &Action) -> Result<UseReply, ToolError> {
            self.asked += 1;
            sleep(self.takes).await;
            Ok(self.replies.next().or_else(|| self.then.clone()).unwrap())
        }
    }

    fn waiting(holder: Option<Holder>) -> UseReply {
        UseReply::Waiting { ahead: 0, holder }
    }

    fn found(found: bool) -> UseReply {
        UseReply::Done {
            method: None,
            app: None,
            role: None,
            result: Outcome::Found { found, complete: true },
        }
    }

    fn unfinished() -> UseReply {
        UseReply::Done {
            method: None,
            app: None,
            role: None,
            result: Outcome::Found { found: false, complete: false },
        }
    }

    #[test]
    fn every_reason_has_a_code_and_a_sentence() {
        use Reason::*;
        for reason in [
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
        ] {
            let bare = refusal(reason, None, None, None, &[]);
            let full = refusal(reason, Some("excel.exe".into()), Some(42), Some(7), &["Word".into(), "Word 2".into()]);
            for fault in [&bare, &full] {
                assert_eq!(json!(fault.code), json!(reason));
                assert!(fault.message.ends_with('.') && !fault.message.contains(['{', '}']), "{}", fault.message);
            }
            assert!(full.message.ends_with(" 7 characters were already typed."));
        }
        let app = refusal(AdminWindow, Some("excel.exe".into()), None, None, &[]).message;
        assert!(app.starts_with("excel.exe runs as administrator"));
        let names = refusal(NotFound, None, None, None, &["Word".into(), "WordPad".into()]).message;
        assert_eq!(names, "No single program matches. Candidates: Word, WordPad.");
    }

    #[tokio::test(start_paused = true)]
    async fn waiting_asks_again_then_names_the_holder() {
        let start = Instant::now();
        let holder = Holder {
            name: "Codex".into(),
            purpose: Some("tests".into()),
            until: 1_765_000_000,
        };
        let mut agent = Script {
            then: Some(waiting(Some(holder))),
            ..Default::default()
        };
        let reply = in_turn(&mut agent, &Action::Windows).await.unwrap();
        assert_eq!((start.elapsed(), agent.asked), (PATIENCE - AGAIN, 90));
        let UseReply::Waiting { holder, .. } = reply else { panic!("it had its turn") };
        let fault = busy(holder);
        assert_eq!(fault.code, ErrorCode::DesktopBusy);
        assert_eq!(fault.message, "Another key is using this desktop: Codex, until 05:46 UTC.");
        assert_eq!(busy(None).message, "Another key is using this desktop. Try again.");

        let mut agent = Script {
            replies: vec![waiting(None), waiting(None), found(true)].into_iter(),
            ..Default::default()
        };
        assert_eq!(in_turn(&mut agent, &Action::Windows).await.unwrap(), found(true));
    }

    #[tokio::test(start_paused = true)]
    async fn wait_looks_every_second() {
        let gone_window = || UseReply::Refused {
            reason: Reason::WindowGone,
            app: None,
            seconds: None,
            typed: None,
            names: Vec::new(),
        };
        for (gone, replies, result, seconds) in [
            (false, vec![found(false), waiting(None), found(true)], Ok(true), 2),
            (false, vec![], Ok(false), 5),
            (true, vec![], Ok(true), 0),
            (true, vec![found(true), gone_window()], Ok(true), 1),
            (true, vec![unfinished(), unfinished()], Ok(true), 2),
            (false, vec![gone_window()], Err(ErrorCode::WindowGone), 0),
        ] {
            let start = Instant::now();
            let mut agent = Script {
                replies: replies.into_iter(),
                then: Some(found(false)),
                ..Default::default()
            };
            let waited = wait(&mut agent, Duration::from_secs(5), &Action::Windows, gone).await;
            assert_eq!((waited.map_err(|fault| fault.code), start.elapsed().as_secs()), (result, seconds));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_after_the_end_does_not_count() {
        let start = Instant::now();
        let mut agent = Script {
            takes: Duration::from_secs(3),
            then: Some(found(true)),
            ..Default::default()
        };
        let waited = wait(&mut agent, Duration::from_secs(2), &Action::Windows, false).await;
        assert_eq!((waited, start.elapsed().as_secs(), agent.asked), (Ok(false), 2, 1));
    }
}
