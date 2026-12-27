macro_rules! icons {
    ($($name:ident = $file:literal,)*) => {
        #[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Icon {
            $($name,)*
        }

        impl Icon {
            pub const ALL: [Icon; 110] = [$(Icon::$name,)*];

            pub fn file(self) -> &'static str {
                match self {
                    $(Self::$name => $file,)*
                }
            }

            pub fn svg(self) -> &'static [u8] {
                match self {
                    $(Self::$name => include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icons/", $file, ".svg")),)*
                }
            }
        }
    };
}

icons! {
    ArrowClockwise = "arrow-clockwise",
    ArrowCounterClockwise = "arrow-counter-clockwise",
    ArrowDown = "arrow-down",
    ArrowsIn = "arrows-in",
    ArrowLineDown = "arrow-line-down",
    ArrowsLeftRight = "arrows-left-right",
    ArrowLeft = "arrow-left",
    ArrowRight = "arrow-right",
    ArrowLineRight = "arrow-line-right",
    ArrowUp = "arrow-up",
    ArrowsDownUp = "arrows-down-up",
    ArrowsOut = "arrows-out",
    ArrowSquareOut = "arrow-square-out",
    ArrowLineUp = "arrow-line-up",
    Bell = "bell",
    Lightning = "lightning",
    CursorText = "cursor-text",
    ChartBar = "chart-bar",
    ChartLine = "chart-line",
    ListChecks = "list-checks",
    Check = "check",
    CheckCircle = "check-circle",
    SealCheck = "seal-check",
    CalendarBlank = "calendar-blank",
    CaretDown = "caret-down",
    Code = "code",
    CaretRight = "caret-right",
    CaretUp = "caret-up",
    Circle = "circle",
    RadioButton = "radio-button",
    CircleFill = "circle-fill",
    Clock = "clock",
    ClockCounterClockwise = "clock-counter-clockwise",
    Cloud = "cloud",
    Cpu = "cpu",
    Cube = "cube",
    CurrencyCircleDollar = "currency-circle-dollar",
    File = "file",
    ClipboardText = "clipboard-text",
    Copy = "copy",
    FileText = "file-text",
    Broadcast = "broadcast",
    DotsThree = "dots-three",
    WarningCircle = "warning-circle",
    Warning = "warning",
    WarningFill = "warning-fill",
    Eye = "eye",
    EyeSlash = "eye-slash",
    Folder = "folder",
    FolderPlus = "folder-plus",
    Gauge = "gauge",
    Gear = "gear",
    Globe = "globe",
    Info = "info",
    Key = "key",
    RadioButtonFill = "radio-button-fill",
    FunnelSimple = "funnel-simple",
    Funnel = "funnel",
    Link = "link",
    ListBullets = "list-bullets",
    Article = "article",
    Lock = "lock",
    ShieldCheck = "shield-check",
    AppWindow = "app-window",
    MagnifyingGlass = "magnifying-glass",
    Minus = "minus",
    Monitor = "monitor",
    Network = "network",
    Hash = "hash",
    Pause = "pause",
    Path = "path",
    PencilSimple = "pencil-simple",
    Play = "play",
    Plus = "plus",
    PlusSquare = "plus-square",
    Power = "power",
    PushPin = "push-pin",
    PushPinSlash = "push-pin-slash",
    Sparkle = "sparkle",
    Spinner = "spinner",
    Puzzle = "puzzle-piece",
    Question = "question",
    SquareHalfBottom = "square-half-bottom",
    SquareHalf = "square-half",
    SquareHalfMirror = "square-half-mirror",
    SquareSplitHorizontal = "square-split-horizontal",
    SquareHalfBottomFlip = "square-half-bottom-flip",
    HardDrives = "hard-drives",
    Shield = "shield",
    Package = "package",
    Sidebar = "sidebar",
    SidebarMirror = "sidebar-mirror",
    DownloadSimple = "download-simple",
    Export = "export",
    Selection = "selection",
    CopySimple = "copy-simple",
    Stack = "stack",
    Star = "star",
    StarFill = "star-fill",
    Stop = "stop",
    StopCircle = "stop-circle",
    StopFill = "stop-fill",
    TerminalWindow = "terminal-window",
    TextAlignLeft = "text-align-left",
    Trash = "trash",
    TrayArrowDown = "tray-arrow-down",
    TrayArrowUp = "tray-arrow-up",
    User = "user",
    X = "x",
    XCircle = "x-circle",
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn icon_svg(icon: Icon) -> Vec<u8> {
    icon.svg().to_vec()
}

#[cfg(test)]
mod tests {
    use super::Icon;
    use std::collections::BTreeSet;
    use std::fs;

    #[test]
    fn every_icon_is_a_16pt_phosphor_svg() {
        for icon in Icon::ALL {
            let svg = str::from_utf8(icon.svg()).unwrap();
            assert!(svg.trim_start().starts_with("<svg"), "{icon:?}");
            assert!(svg.contains(r#"viewBox="16 16 224 224""#), "{icon:?}");
            assert!(svg.contains(r#"width="16""#), "{icon:?}");
            assert!(svg.contains(r#"height="16""#), "{icon:?}");
            assert!(!svg.contains("fill="), "{icon:?}");
        }
    }

    #[test]
    fn icon_files_match_the_list() {
        let files: BTreeSet<_> = fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/icons"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.ends_with(".svg"))
            .collect();
        let listed: BTreeSet<_> = Icon::ALL.iter().map(|icon| format!("{}.svg", icon.file())).collect();
        assert_eq!(files.len(), 110);
        assert_eq!(listed.len(), 110);
        assert!(listed.contains("puzzle-piece.svg"));
        assert_eq!(files, listed);
    }

    #[test]
    fn menu_actions_have_icons() {
        use crate::files::{FileAction as F, file_action_destructive, file_action_icon};
        use crate::forwards::{ForwardAction as W, forward_action_destructive, forward_action_icon};
        use crate::hosts::{HostAction as H, host_action_destructive, host_action_icon};
        use crate::processes::{ProcessAction as P, process_action_destructive, process_action_icon};
        let host = |a| (host_action_icon(a), host_action_destructive(a));
        let file = |a| (file_action_icon(a), file_action_destructive(a));
        let forward = |a| (forward_action_icon(a), forward_action_destructive(a));
        let process = |a| (process_action_icon(a), process_action_destructive(a));
        let table = [
            (host(H::Connect), Icon::TerminalWindow, false),
            (host(H::Edit), Icon::PencilSimple, false),
            (host(H::OpenTerminal), Icon::TerminalWindow, false),
            (host(H::OpenFiles), Icon::Folder, false),
            (host(H::ClosePreview), Icon::EyeSlash, false),
            (host(H::OpenPreview), Icon::Eye, false),
            (host(H::Disconnect), Icon::Power, false),
            (host(H::RouteTest), Icon::Path, false),
            (host(H::ForwardToHost), Icon::ArrowsLeftRight, false),
            (host(H::DuplicateConnection), Icon::PlusSquare, false),
            (host(H::Favorite), Icon::Star, false),
            (host(H::Unfavorite), Icon::StarFill, false),
            (host(H::CopyAddress), Icon::Copy, false),
            (host(H::MoveToGroup), Icon::Folder, false),
            (host(H::Delete), Icon::Trash, true),
            (host(H::PinToMenuBar), Icon::PushPin, false),
            (host(H::UnpinFromMenuBar), Icon::PushPinSlash, false),
            (file(F::Open), Icon::ArrowSquareOut, false),
            (file(F::OpenBuiltIn), Icon::FileText, false),
            (file(F::OpenExternal), Icon::ArrowSquareOut, false),
            (file(F::Download), Icon::TrayArrowDown, false),
            (file(F::CopyPath), Icon::Copy, false),
            (file(F::Rename), Icon::PencilSimple, false),
            (file(F::Move), Icon::ArrowRight, false),
            (file(F::Permissions), Icon::Lock, false),
            (file(F::Delete), Icon::Trash, true),
            (file(F::NewFolder), Icon::FolderPlus, false),
            (file(F::Upload), Icon::TrayArrowUp, false),
            (file(F::Refresh), Icon::ArrowClockwise, false),
            (forward(W::Start), Icon::Play, false),
            (forward(W::Stop), Icon::Stop, true),
            (forward(W::Edit), Icon::PencilSimple, false),
            (forward(W::RouteTest), Icon::Path, false),
            (forward(W::CopyAddress), Icon::Copy, false),
            (forward(W::OpenInBrowser), Icon::ArrowSquareOut, false),
            (forward(W::Delete), Icon::Trash, true),
            (process(P::End), Icon::StopCircle, true),
            (process(P::Kill), Icon::XCircle, true),
        ];
        for ((icon, destructive), expected, danger) in table {
            assert_eq!((icon, destructive), (expected, danger));
        }
    }

    #[test]
    fn variants_are_transformed() {
        for icon in Icon::ALL {
            let svg = str::from_utf8(icon.svg()).unwrap();
            let matrix = match icon {
                Icon::SidebarMirror | Icon::SquareHalfMirror => Some("-1 0 0 1 256 0"),
                Icon::SquareHalfBottomFlip => Some("1 0 0 -1 0 256"),
                _ => None,
            };
            let actual = svg.split_once(r#"transform="matrix("#).map(|(_, rest)| rest.split_once(')').unwrap().0);
            assert_eq!(actual, matrix, "{icon:?}");
        }
    }
}
