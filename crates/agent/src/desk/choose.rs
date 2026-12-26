//! How something is done to a window: with messages to it, through its accessibility interface or with the real mouse
//! and keyboard. The first two leave the mouse and the window in front alone, so they come first where they work.
//!
//! Programs that draw their own interface react to messages. Windows' newer interfaces ignore them and have complete
//! accessibility. Classic windows know both. Enter cannot be pressed through the accessibility interface, so it goes
//! as a message, and where those are ignored the whole text is typed for real. Whoever asks for the accessibility
//! interface and Enter gets neither. `is_edit` knows the classes that take EM_SETSEL.
//!
//! `Act::Click` is one click of the left button and `Add` the same with Ctrl held, to select more. `OtherClick` is
//! another button or several clicks, `HeldClick` one with Shift or Alt held or another button with Ctrl. A target is
//! `fixed` when it is known to take no text, as it is read-only or disabled. The order of `Way` goes from the least to
//! the most noticeable, and a reply names the most noticeable one.
//!
//! A name the Start menu does not have is run as the Run box of Windows does (`command`): `msedge` stands for
//! msedge.exe, which Windows finds by itself. Only a plain word is a name like that.

use rokan_collect::desktop::Method;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Drawn,
    Xaml,
    Classic,
}

pub(crate) fn kind(top: &str, child: &str) -> Kind {
    let drawn = ["MozillaWindowClass", "Zed::Window", "GpuiFast::Window"];
    let xaml = ["ApplicationFrameWindow", "Windows.UI.Core.CoreWindow", "WinUIDesktopWin32WindowClass"];
    if top.starts_with("Chrome_WidgetWin_") || drawn.contains(&top) || child == "Chrome_RenderWidgetHostHWND" {
        Kind::Drawn
    } else if xaml.contains(&top) || top.starts_with("HwndWrapper[") {
        Kind::Xaml
    } else {
        Kind::Classic
    }
}

pub(crate) fn is_edit(class: &str) -> bool {
    let class = class.to_ascii_lowercase();
    class == "edit" || class.starts_with("richedit")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    Click,
    Add,
    OtherClick,
    HeldClick,
    Append,
    Replace { enter: bool },
    Scroll,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Can {
    pub press: bool,
    pub select: bool,
    pub value: bool,
    pub scroll: bool,
    pub edit: bool,
    pub fixed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Way {
    Message,
    Accessibility,
    Real,
}

impl From<Way> for Method {
    fn from(way: Way) -> Self {
        match way {
            Way::Message => Self::Message,
            Way::Accessibility => Self::Accessibility,
            Way::Real => Self::Real,
        }
    }
}

pub(crate) fn choose(kind: Kind, act: Act, can: Can, asked: Method) -> Option<Way> {
    if can.fixed && matches!(act, Act::Append | Act::Replace { .. }) {
        return None;
    }
    let message = kind != Kind::Xaml
        && match act {
            Act::Click | Act::OtherClick | Act::Append | Act::Scroll => true,
            Act::Replace { .. } => kind == Kind::Classic && can.edit,
            Act::Add | Act::HeldClick => false,
        };
    let accessible = match act {
        Act::Click => can.press,
        Act::Add => can.select,
        Act::Replace { enter } => can.value && !(enter && kind == Kind::Xaml),
        Act::Scroll => can.scroll,
        Act::OtherClick | Act::HeldClick | Act::Append => false,
    };
    match asked {
        Method::Auto => Some(match (kind, act) {
            (Kind::Drawn, Act::Add) => Way::Real,
            (Kind::Drawn, Act::Click | Act::Scroll) => Way::Message,
            _ if accessible => Way::Accessibility,
            _ if message => Way::Message,
            _ => Way::Real,
        }),
        Method::Message => message.then_some(Way::Message),
        Method::Accessibility => (accessible && act != Act::Replace { enter: true }).then_some(Way::Accessibility),
        Method::Real => Some(Way::Real),
    }
}

pub(crate) fn program<'a>(names: &'a [String], wanted: &str) -> Result<usize, Vec<&'a str>> {
    let wanted = wanted.trim().to_lowercase();
    let lower: Vec<String> = names.iter().map(|name| name.to_lowercase()).collect();
    let fits: [fn(&str, &str) -> bool; 3] = [
        |name, wanted| name == wanted,
        |name, wanted| name.starts_with(wanted),
        |name, wanted| name.contains(wanted),
    ];
    for fit in fits {
        let found: Vec<usize> = (0..names.len()).filter(|&at| !wanted.is_empty() && fit(&lower[at], &wanted)).collect();
        match found[..] {
            [] => {}
            [one] => return Ok(one),
            _ => return Err(found.into_iter().take(10).map(|at| names[at].as_str()).collect()),
        }
    }
    Err(Vec::new())
}

pub(crate) fn command(name: &str) -> Option<String> {
    let name = name.trim();
    let plain = !name.is_empty() && !name.contains(|character: char| character.is_whitespace() || r#"\/:*?"<>|"#.contains(character));
    plain.then(|| format!("{name}.exe"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Act::*;
    use Kind::*;

    const NONE: Can = Can {
        press: false,
        select: false,
        value: false,
        scroll: false,
        edit: false,
        fixed: false,
    };
    const ALL: Can = Can {
        press: true,
        select: true,
        value: true,
        scroll: true,
        edit: false,
        fixed: false,
    };

    #[test]
    fn ways_follow_the_table() {
        let (message, accessible, real) = (Way::Message, Way::Accessibility, Way::Real);
        let enter = Replace { enter: true };
        let replace = Replace { enter: false };
        let edit = Can { edit: true, ..NONE };
        for (act, can, drawn, xaml, classic) in [
            (Click, ALL, message, accessible, accessible),
            (Click, NONE, message, real, message),
            (Add, ALL, real, accessible, accessible),
            (Add, NONE, real, real, real),
            (OtherClick, ALL, message, real, message),
            (HeldClick, ALL, real, real, real),
            (Append, ALL, message, real, message),
            (replace, ALL, accessible, accessible, accessible),
            (replace, NONE, real, real, real),
            (replace, edit, real, real, message),
            (enter, ALL, accessible, real, accessible),
            (Scroll, ALL, message, accessible, accessible),
            (Scroll, NONE, message, real, message),
        ] {
            for (kind, way) in [(Drawn, drawn), (Xaml, xaml), (Classic, classic)] {
                assert_eq!(choose(kind, act, can, Method::Auto), Some(way), "{kind:?} {act:?} {can:?}");
                assert_eq!(choose(kind, act, can, Method::Real), Some(real));
            }
        }
        for (kind, act, can, asked, way) in [
            (Xaml, Click, ALL, Method::Message, None),
            (Classic, Click, ALL, Method::Message, Some(message)),
            (Drawn, Click, ALL, Method::Accessibility, Some(accessible)),
            (Drawn, Click, NONE, Method::Accessibility, None),
            (Classic, HeldClick, ALL, Method::Message, None),
            (Classic, OtherClick, ALL, Method::Accessibility, None),
            (Drawn, Append, ALL, Method::Accessibility, None),
            (Drawn, replace, ALL, Method::Message, None),
            (Classic, replace, edit, Method::Message, Some(message)),
            (Xaml, enter, ALL, Method::Accessibility, None),
            (Classic, enter, ALL, Method::Accessibility, None),
            (Drawn, enter, ALL, Method::Accessibility, None),
            (Classic, replace, ALL, Method::Accessibility, Some(accessible)),
            (Classic, Scroll, NONE, Method::Accessibility, None),
        ] {
            assert_eq!(choose(kind, act, can, asked), way, "{kind:?} {act:?} {asked:?}");
        }
    }

    #[test]
    fn what_takes_no_text_gets_none() {
        let fixed = Can { fixed: true, ..ALL };
        for asked in [Method::Auto, Method::Message, Method::Accessibility, Method::Real] {
            for act in [Append, Replace { enter: false }, Replace { enter: true }] {
                assert_eq!(choose(Classic, act, fixed, asked), None, "{act:?} {asked:?}");
            }
        }
        assert_eq!(choose(Classic, Click, fixed, Method::Auto), Some(Way::Accessibility));
    }

    #[test]
    fn window_classes_have_a_kind() {
        for (top, child, expected) in [
            ("Chrome_WidgetWin_1", "Chrome_RenderWidgetHostHWND", Drawn),
            ("Chrome_WidgetWin_0", "", Drawn),
            ("MozillaWindowClass", "", Drawn),
            ("Zed::Window", "", Drawn),
            ("GpuiFast::Window", "", Drawn),
            ("WeChatMainWndForPC", "Chrome_RenderWidgetHostHWND", Drawn),
            ("ApplicationFrameWindow", "Windows.UI.Core.CoreWindow", Xaml),
            ("Windows.UI.Core.CoreWindow", "", Xaml),
            ("WinUIDesktopWin32WindowClass", "", Xaml),
            ("HwndWrapper[App.exe;;1]", "", Xaml),
            ("Notepad", "Edit", Classic),
            ("#32770", "Button", Classic),
            ("", "", Classic),
        ] {
            assert_eq!(kind(top, child), expected, "{top}");
        }
        assert!(is_edit("Edit") && is_edit("RICHEDIT50W") && is_edit("RichEditD2DPT") && !is_edit("EditX"));
    }

    #[test]
    fn a_plain_word_may_be_a_command() {
        assert_eq!(command(" msedge ").as_deref(), Some("msedge.exe"));
        assert_eq!(command("notepad++").as_deref(), Some("notepad++.exe"));
        for name in ["", " ", "Google Chrome", r"C:\x", "a/b", "shell:x", "a\"b", "a*", "a\tb"] {
            assert_eq!(command(name), None, "{name}");
        }
    }

    #[test]
    fn programs_are_found_by_name() {
        let names = ["Notepad", "Notepad++", "Word", "WordPad", "Google Chrome", "计算器"].map(String::from);
        for (wanted, found) in [("notepad", 0), ("NOTEPAD+", 1), ("word", 2), (" chrome ", 4), ("计算器", 5), ("pad++", 1)] {
            assert_eq!(program(&names, wanted), Ok(found), "{wanted}");
        }
        assert_eq!(program(&names, "wor"), Err(vec!["Word", "WordPad"]));
        assert_eq!(program(&names, "pad"), Err(vec!["Notepad", "Notepad++", "WordPad"]));
        assert_eq!(program(&names, "excel"), Err(vec![]));
        assert_eq!(program(&names, " "), Err(vec![]));
        let many = vec!["App".to_string(); 30];
        assert_eq!(program(&many, "app").unwrap_err().len(), 10);
    }
}
