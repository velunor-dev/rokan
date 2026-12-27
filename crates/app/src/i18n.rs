//! Fluent messages for models and native views. Keep `Text` until render time and use one
//! language per snapshot. The current language is process-wide. Use numeric arguments for
//! plural selection and `Arg::Label` for a message that names a field. Disable isolation
//! marks because views display plain strings. Match locales by exact tag, then likely script,
//! then language. Only the current bundle stays cached. Load it on first use, then build
//! replacements outside the lock so readers can keep rendering. Read literal language names
//! without loading the other bundles. Missing messages show their ID. Keep Fluent's partial
//! output for formatting errors.
//! Native `ui-*` and `plugin-view-*` IDs have no required model call site.
//! A saved entry is a host in every language, and "connection" is only the network link. Tests keep
//! the retired wording out. Allowed uses: the agent note is about the open SSH link, a duplicated
//! session repeats its link, the SSH server software decides where a remote forward listens, and
//! the Russian firewall note is about a new SSH link.
//! A message that names the Return key needs `.windows` and `.linux` variants that name Enter. In English,
//! "Return to Rokan" and the return route are not the key.
//! Linux shows the value of a message without a `.linux` variant, which is the Mac one. Tests keep words that belong to
//! macOS or Windows out of what Linux shows, unless the message is about such a host or never shows on Linux.

use fluent_bundle::{FluentArgs, FluentResource, concurrent::FluentBundle};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, PoisonError, RwLock};
use unic_langid::LanguageIdentifier;

include!(concat!(env!("OUT_DIR"), "/locales.rs"));

const SOURCE: &str = "en";

static CATALOGUE: Catalogue = Catalogue::new();

type Bundle = FluentBundle<FluentResource>;

#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    Str(String),
    Label(&'static str),
    Num(i64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum LanguageChoice {
    System,
    Tag { tag: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LanguageOption {
    pub tag: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Text {
    pub(crate) id: &'static str,
    args: Vec<(&'static str, Arg)>,
}

impl Text {
    pub(crate) fn new(id: &'static str) -> Self {
        Self { id, args: Vec::new() }
    }

    pub(crate) fn arg(mut self, name: &'static str, value: Arg) -> Self {
        self.args.push((name, value));
        self
    }

    pub(crate) fn render(&self, lang: &str) -> String {
        CATALOGUE.render(Some(lang), self.id, &self.args)
    }
}

pub fn t(id: &str) -> String {
    tf(id, &[])
}

pub fn tf(id: &str, args: &[(&str, Arg)]) -> String {
    CATALOGUE.render(None, id, args)
}

pub(crate) fn tf_in(lang: &str, id: &str, args: &[(&str, Arg)]) -> String {
    CATALOGUE.render(Some(lang), id, args)
}

pub(crate) fn list<T: AsRef<str>>(items: &[T], lang: &str) -> String {
    let items: Vec<&str> = items.iter().map(AsRef::as_ref).collect();
    items.join(&tf_in(lang, "list-separator", &[]))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn label(id: String) -> String {
    t(&id)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn label_count(id: String, n: u32) -> String {
    tf(&id, &[("n", Arg::Num(n.into()))])
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn label_args(id: String, args: HashMap<String, String>) -> String {
    let args: Vec<(&str, Arg)> = args.iter().map(|(name, value)| (name.as_str(), Arg::Str(value.clone()))).collect();
    tf(&id, &args)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn current_language() -> String {
    current()
}

pub fn current() -> String {
    current_tag().to_owned()
}

pub(crate) fn current_tag() -> &'static str {
    CATALOGUE.current.read().unwrap_or_else(PoisonError::into_inner).0
}

pub fn set_language(choice: &LanguageChoice, system_locale: &str) -> &'static str {
    let language = resolve(choice, system_locale);
    CATALOGUE.select(language);
    language
}

pub(crate) fn resolve(choice: &LanguageChoice, system_locale: &str) -> &'static str {
    let chosen = match choice {
        LanguageChoice::Tag { tag } => available(|candidate| candidate == tag),
        LanguageChoice::System => None,
    };
    chosen.unwrap_or_else(|| match_locale(system_locale))
}

pub fn languages() -> Vec<LanguageOption> {
    let mut languages: Vec<_> = LOCALES
        .iter()
        .map(|(tag, source)| LanguageOption {
            tag: (*tag).to_owned(),
            name: source
                .split_once("\n\n")
                .and_then(|(entry, _)| entry.strip_prefix("language-name = "))
                .filter(|name| !name.is_empty() && !name.contains(['{', '}', '\n']) && name.trim() == *name)
                .map_or_else(|| CATALOGUE.render(Some(tag), "language-name", &[]), str::to_owned),
        })
        .collect();
    languages.sort_by_key(|language| match language.tag.as_str() {
        "zh-Hans" => 0,
        SOURCE => 1,
        _ => 2,
    });
    languages
}

fn available(matches: impl Fn(&str) -> bool) -> Option<&'static str> {
    LOCALES.iter().map(|(tag, _)| *tag).find(|tag| matches(tag))
}

fn match_locale(locale: &str) -> &'static str {
    let Ok(wanted) = locale.parse::<LanguageIdentifier>() else {
        return SOURCE;
    };
    let likely = |mut id: LanguageIdentifier| {
        id.maximize();
        (id.language, id.script)
    };
    let target = likely(wanted.clone());
    available(|tag| tag.parse::<LanguageIdentifier>().is_ok_and(|id| id == wanted))
        .or_else(|| available(|tag| tag.parse().is_ok_and(|id| likely(id) == target)))
        .or_else(|| available(|tag| tag.parse::<LanguageIdentifier>().is_ok_and(|id| id.language == target.0)))
        .unwrap_or(SOURCE)
}

fn pattern<'b>(message: fluent_bundle::FluentMessage<'b>, os: &str) -> Option<&'b fluent_syntax::ast::Pattern<&'b str>> {
    if os != "macos"
        && let Some(attr) = message.get_attribute(os)
    {
        return Some(attr.value());
    }
    message.value()
}

struct Catalogue {
    current: RwLock<(&'static str, OnceLock<Arc<Bundle>>)>,
    #[cfg(test)]
    loaded: std::sync::Mutex<Vec<(String, std::sync::Weak<Bundle>)>>,
}

impl Catalogue {
    const fn new() -> Self {
        Self {
            current: RwLock::new((SOURCE, OnceLock::new())),
            #[cfg(test)]
            loaded: std::sync::Mutex::new(Vec::new()),
        }
    }

    fn load(&self, tag: &str) -> Arc<Bundle> {
        let source = LOCALES.iter().find(|(candidate, _)| *candidate == tag).map_or("", |(_, source)| *source);
        let mut bundle = Bundle::new_concurrent(vec![tag.parse().unwrap_or_default()]);
        bundle.set_use_isolating(false);
        bundle.add_resource_overriding(FluentResource::try_new(source.to_owned()).unwrap_or_else(|(partial, _)| partial));
        let bundle = Arc::new(bundle);
        #[cfg(test)]
        self.loaded.lock().unwrap().push((tag.to_owned(), Arc::downgrade(&bundle)));
        bundle
    }

    fn select(&self, tag: &'static str) {
        let mut current = self.current.write().unwrap_or_else(PoisonError::into_inner);
        if current.0 == tag {
            return;
        }
        if current.1.get().is_none() {
            current.0 = tag;
            return;
        }
        drop(current);
        let next = (tag, OnceLock::from(self.load(tag)));
        let old = std::mem::replace(&mut *self.current.write().unwrap_or_else(PoisonError::into_inner), next);
        drop(old);
    }

    fn bundle(&self, lang: Option<&str>) -> Arc<Bundle> {
        let current = self.current.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(tag) = lang.filter(|tag| *tag != current.0) {
            drop(current);
            return self.load(tag);
        }
        current.1.get_or_init(|| self.load(current.0)).clone()
    }

    fn render(&self, lang: Option<&str>, id: &str, args: &[(&str, Arg)]) -> String {
        let bundle = self.bundle(lang);
        let Some(pattern) = bundle.get_message(id).and_then(|message| pattern(message, std::env::consts::OS)) else {
            return id.to_owned();
        };
        let mut fluent_args = FluentArgs::with_capacity(args.len());
        for (name, value) in args {
            match value {
                Arg::Str(text) => fluent_args.set(*name, text.as_str()),
                Arg::Label(id) => fluent_args.set(*name, self.render(lang, id, &[])),
                Arg::Num(number) => fluent_args.set(*name, *number),
            }
        }
        bundle.format_pattern(pattern, Some(&fluent_args), &mut Vec::new()).into_owned()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use fluent_syntax::ast::{CallArguments, Entry, Expression, InlineExpression, Pattern, PatternElement};
    use std::collections::{BTreeMap, BTreeSet};
    use std::{fs, path::Path};

    #[test]
    fn platform_attribute_overrides_value() {
        let mut bundle = Bundle::new_concurrent(vec!["en".parse().unwrap()]);
        bundle
            .add_resource(FluentResource::try_new("a = Mac\n    .windows = PC\nb = Both".into()).unwrap())
            .unwrap();
        for (id, os, expected) in [("a", "windows", "PC"), ("a", "macos", "Mac"), ("b", "windows", "Both"), ("b", "macos", "Both")] {
            let value = pattern(bundle.get_message(id).unwrap(), os).unwrap();
            assert_eq!(bundle.format_pattern(value, None, &mut vec![]), expected);
        }
    }

    #[test]
    fn windows_terminal_rows_and_platform_labels() {
        let catalogue = Catalogue::new();
        for (tag, _) in LOCALES {
            let bundle = catalogue.load(tag);
            for id in [
                "settings-shortcut-modifier",
                "ui-recovery-intro",
                "ui-option-as-meta",
                "ui-tip-option-meta",
                "ui-tip-command-bar",
                "ui-osc52-write-hint",
                "ui-transfers-action-reveal",
                "ui-update-auto-download-hint",
            ] {
                assert!(bundle.get_message(id).unwrap().get_attribute("windows").is_some(), "{tag}: {id}");
            }
            for id in ["ui-osc52-write", "ui-tip-secrets", "ui-transfers-action-remove"] {
                assert!(bundle.get_message(id).unwrap().get_attribute("windows").is_none(), "{tag}: {id}");
            }
        }
        let bundle = catalogue.load("zh-Hans");
        for (id, expected) in [
            ("ui-settings-tray", "托盘"),
            ("ui-settings-launch-at-login", "登录时启动 Rokan"),
            ("ui-settings-launch-at-login-hint", "登录 Windows 后在后台启动，主窗口保持隐藏。"),
            ("ui-host-action-pin", "固定到托盘"),
            ("ui-host-action-unpin", "取消固定"),
            ("ui-scrollback", "回滚行数"),
            ("ui-scrollback-hint", "1000–100000，每次 1000"),
            ("ui-osc52-write", "远程程序写入剪贴板"),
            ("ui-osc52-write-hint", "允许主机上的程序（如 tmux、vim）写入本机剪贴板。"),
            ("ui-option-as-meta", "Alt 键作 Meta 键"),
            ("ui-tip-option-meta", "使 Alt 组合键发送 Esc 前缀，供 vim、emacs 等使用。"),
            ("ui-local-shell", "本机 shell"),
            ("ui-local-shell-hint", "自动：已安装 PowerShell 7 时使用 pwsh，否则使用 Windows PowerShell"),
        ] {
            let value = pattern(bundle.get_message(id).unwrap(), "windows").unwrap();
            assert_eq!(bundle.format_pattern(value, None, &mut vec![]), expected, "{id}");
        }
    }

    fn messages(tag: &str, source: &str) -> BTreeMap<String, BTreeSet<String>> {
        let resource = FluentResource::try_new(source.to_owned()).unwrap_or_else(|(_, errors)| panic!("{tag}.ftl: {errors:?}"));
        let mut messages = BTreeMap::new();
        let mut ids = BTreeSet::new();
        for entry in resource.entries() {
            if let Entry::Message(message) = entry {
                let id = message.id.name;
                assert!(ids.insert(id), "{tag}.ftl: duplicate message {id}");
                let mut insert = |name: String, value: &Pattern<&str>| {
                    let mut variables = BTreeSet::new();
                    pattern_variables(value, &mut variables);
                    assert!(messages.insert(name.clone(), variables).is_none(), "{tag}.ftl: duplicate {name}");
                };
                if let Some(value) = &message.value {
                    insert(id.to_owned(), value);
                }
                for attr in &message.attributes {
                    insert(format!("{id}.{}", attr.id.name), &attr.value);
                }
            }
        }
        messages
    }

    fn pattern_variables(pattern: &Pattern<&str>, out: &mut BTreeSet<String>) {
        for element in &pattern.elements {
            if let PatternElement::Placeable { expression } = element {
                expression_variables(expression, out);
            }
        }
    }

    fn expression_variables(expression: &Expression<&str>, out: &mut BTreeSet<String>) {
        match expression {
            Expression::Inline(inline) => inline_variables(inline, out),
            Expression::Select { selector, variants } => {
                inline_variables(selector, out);
                for variant in variants {
                    pattern_variables(&variant.value, out);
                }
            }
        }
    }

    fn inline_variables(inline: &InlineExpression<&str>, out: &mut BTreeSet<String>) {
        match inline {
            InlineExpression::VariableReference { id } => {
                out.insert(id.name.to_owned());
            }
            InlineExpression::Placeable { expression } => expression_variables(expression, out),
            InlineExpression::FunctionReference { arguments, .. } => call_variables(arguments, out),
            InlineExpression::TermReference {
                arguments: Some(arguments), ..
            } => call_variables(arguments, out),
            _ => {}
        }
    }

    fn call_variables(arguments: &CallArguments<&str>, out: &mut BTreeSet<String>) {
        for value in arguments.positional.iter().chain(arguments.named.iter().map(|named| &named.value)) {
            inline_variables(value, out);
        }
    }

    fn sources(dir: &Path, out: &mut String) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push_str(&fs::read_to_string(&path).unwrap());
            }
        }
    }

    fn source_ftl() -> &'static str {
        LOCALES.iter().find(|(tag, _)| *tag == SOURCE).unwrap().1
    }

    fn message_values(source: &str) -> BTreeMap<String, BTreeSet<String>> {
        let mut values = messages(SOURCE, source);
        values.retain(|id, _| !id.contains('.'));
        values
    }

    pub(crate) fn source_messages() -> BTreeMap<String, BTreeSet<String>> {
        message_values(source_ftl())
    }

    pub(crate) fn assert_complete(text: &Text) -> &'static str {
        let en = source_messages();
        let variables = en.get(text.id).unwrap_or_else(|| panic!("{} is not in en.ftl", text.id));
        let args: BTreeSet<String> = text.args.iter().map(|(name, _)| (*name).to_owned()).collect();
        assert_eq!(&args, variables, "{} arguments", text.id);
        text.id
    }

    #[test]
    fn locales_name_themselves_and_match_the_source_catalogue() {
        let tags: Vec<_> = LOCALES.iter().map(|(tag, _)| *tag).collect();
        assert!(tags.contains(&"en") && tags.contains(&"zh-Hans"), "{tags:?}");
        let en = messages(SOURCE, source_ftl());
        for (tag, source) in LOCALES {
            assert_eq!(messages(tag, source), en, "{tag}.ftl differs from en.ftl in message IDs or variables");
        }

        let option = |tag: &str, name: &str| LanguageOption {
            tag: tag.into(),
            name: name.into(),
        };
        assert_eq!(
            languages(),
            [
                option("zh-Hans", "简体中文"),
                option("en", "English"),
                option("ja", "日本語"),
                option("ko", "한국어"),
                option("ru", "Русский"),
            ]
        );
    }

    #[test]
    #[should_panic(expected = "duplicate message item")]
    fn duplicate_message_cannot_split_body_and_attributes() {
        messages("test", "item = Name\nitem =\n    .tip = Hint\n");
    }

    fn literal_ids(src: &str) -> (BTreeSet<&str>, BTreeSet<&str>) {
        let mut calls = BTreeSet::new();
        let mut literals = BTreeSet::new();
        let mut chars = src.char_indices().peekable();
        while let Some((i, ch)) = chars.next() {
            match ch {
                '/' if chars.next_if(|&(_, ch)| ch == '/').is_some() => {
                    chars.find(|&(_, ch)| ch == '\n');
                }
                '/' if chars.next_if(|&(_, ch)| ch == '*').is_some() => {
                    let mut depth = 1;
                    while depth > 0 {
                        match chars.next().unwrap().1 {
                            '/' if chars.next_if(|&(_, ch)| ch == '*').is_some() => depth += 1,
                            '*' if chars.next_if(|&(_, ch)| ch == '/').is_some() => depth -= 1,
                            _ => {}
                        }
                    }
                }
                '"' if src[..i].ends_with('\'') && src[i + 1..].starts_with('\'') => {}
                '"' => {
                    let before = &src[..i];
                    let prefix = before.trim_end_matches('#');
                    let raw = prefix.ends_with('r');
                    let end = loop {
                        let (end, ch) = chars.next().unwrap();
                        if ch == '"' && (!raw || src[end + 1..].starts_with(&before[prefix.len()..])) {
                            break end;
                        }
                        if !raw && ch == '\\' {
                            chars.next();
                        }
                    };
                    let literal = &src[i + 1..end];
                    literals.insert(literal);
                    let before = if raw { &prefix[..prefix.len() - 1] } else { before };
                    if let Some(name) = before.trim_end().strip_suffix('(')
                        && ["t", "tf", "Text::new"].iter().any(|call| {
                            name.trim_end()
                                .strip_suffix(call)
                                .is_some_and(|s| !s.ends_with(|c: char| c.is_alphanumeric() || c == '_'))
                        })
                    {
                        calls.insert(literal);
                    }
                }
                _ => {}
            }
        }
        (calls, literals)
    }

    #[test]
    fn literals_exist() {
        let mut src = String::new();
        sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut src);
        let en = source_messages();
        let (calls, literals) = literal_ids(&src);
        for id in calls {
            assert!(en.contains_key(id), "{id} is not in en.ftl");
        }
        let drawn = [
            "ui-",
            "plugin-view-",
            "plugin-list-from-file",
            "win-setup-",
            "desktop-",
            "ai-desktop",
            "document-",
        ];
        for id in en.keys().filter(|id| !drawn.iter().any(|prefix| id.starts_with(prefix))) {
            assert!(literals.contains(id.as_str()), "{id} is never referenced");
        }
    }

    fn locale_lines(tag: &str) -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
        let source = LOCALES.iter().find(|(name, _)| *name == tag).unwrap().1;
        source.lines().scan(("", ""), |(id, os), line| {
            if line.starts_with(|c: char| c.is_ascii_alphabetic()) {
                (*id, *os) = (line.split_once('=').unwrap().0.trim_end(), "");
            } else if let Some((name, _)) = line.trim_start().strip_prefix('.').and_then(|line| line.split_once(' ')) {
                *os = name;
            }
            Some((*id, *os, line))
        })
    }

    fn lines_on(tag: &str, os: &'static str) -> impl Iterator<Item = (&'static str, &'static str)> {
        let own: BTreeSet<_> = locale_lines(tag).filter(|(_, own, _)| *own == os).map(|(id, ..)| id).collect();
        locale_lines(tag)
            .filter(move |(id, line_os, _)| *line_os == if own.contains(id) { os } else { "" })
            .map(|(id, _, line)| (id, line))
    }

    fn retired_wording(phrases: &[(&str, &[&str])], allowed: &[(&str, &str, &str)]) -> Vec<String> {
        let mut found = Vec::new();
        let mut unused: BTreeSet<_> = allowed.iter().collect();
        for (tag, phrases) in phrases {
            for (id, _, line) in locale_lines(tag) {
                for phrase in phrases.iter().filter(|phrase| line.contains(**phrase)) {
                    let entry = (*tag, id, *phrase);
                    if allowed.contains(&entry) {
                        unused.remove(&entry);
                    } else {
                        found.push(format!("{tag}: {id}: {phrase}"));
                    }
                }
            }
        }
        found.extend(
            unused
                .into_iter()
                .map(|(tag, id, phrase)| format!("{tag}: {id}: {phrase} is allowed but not used")),
        );
        found
    }

    #[test]
    fn saved_hosts_are_called_hosts() {
        let phrases: &[(&str, &[&str])] = &[
            (
                "zh-Hans",
                &[
                    "新建连接",
                    "编辑连接",
                    "删除连接",
                    "复制连接",
                    "保存连接",
                    "导入连接",
                    "所选连接",
                    "已有连接",
                    "保存的连接",
                    "此连接",
                    "该连接",
                    "任何连接",
                    "同一连接",
                    "连接名称",
                    "连接配置",
                    "连接设置",
                    "连接和分组",
                    "连接与 SSH 密钥",
                    "密钥的连接",
                    "密钥的其他连接",
                    "跳板机的连接",
                ],
            ),
            (
                "en",
                &[
                    "New Connection",
                    "Edit Connection",
                    "Delete Connection",
                    "Import Connections",
                    "Selected Connections",
                    "Existing Connections",
                    "Connection Name",
                    "Connections & SSH",
                    "Connection not found",
                    "onnection settings",
                    "connection's settings",
                    "connection's options",
                    "connections and groups",
                    "aved connection",
                    "connection is saved",
                    "his connection was",
                    "for this connection",
                    "the same connection",
                    "No connection references",
                    "Add Server",
                    "Choose a server",
                    "inned server",
                    "inned Server",
                    "on the server",
                    "to the server",
                ],
            ),
            (
                "ja",
                &[
                    "接続を編集",
                    "接続を削除",
                    "接続を複製",
                    "接続をインポート",
                    "接続設定",
                    "接続名",
                    "保存済みの接続",
                    "サーバーを追加",
                    "固定サーバー",
                    "接続とグループ",
                    "接続と SSH",
                    "選択した接続",
                    "接続を保存",
                    "サーバー上",
                    "サーバーの Rokan",
                    "サーバーに Rokan",
                    "固定したサーバー",
                    "固定できるサーバー",
                    "サーバーを選択",
                ],
            ),
            (
                "ko",
                &[
                    "연결 편집",
                    "연결 삭제",
                    "연결 복제",
                    "연결 가져오기",
                    "연결 이름",
                    "저장된 연결",
                    "연결 설정을",
                    "연결 설정이",
                    "서버 추가",
                    "고정 서버",
                    "연결과 그룹",
                    "연결 및 SSH",
                    "선택한 연결",
                    "연결 저장",
                    "서버의 Rokan",
                    "서버에 Rokan",
                    "고정된 서버",
                    "서버는 최대",
                    "서버 선택",
                ],
            ),
            (
                "ru",
                &[
                    "Новое подключение",
                    "Изменить подключение",
                    "Удалить подключение",
                    "Импорт подключений",
                    "Имя подключения",
                    "астройки подключения",
                    "охранённые подключения",
                    "Добавить сервер",
                    "акреплённый сервер",
                    "акреплённые серверы",
                    "подключения и группы",
                    "Подключения и ключи",
                    "уществующие подключения",
                    "ыбранные подключения",
                    "сохранения подключения",
                    "астройках подключения",
                    "Rokan на сервере",
                    "На сервере",
                    "закреплённому серверу",
                    "Выбрать сервер",
                ],
            ),
        ];
        let allowed = [
            ("zh-Hans", "manage-unsupported-note", "此连接"),
            ("en", "ui-tip-duplicate-session", "the same connection"),
            ("en", "ui-forward-bind-remote-note", "to the server"),
            ("ru", "manage-firewall-reverted-others", "Новое подключение"),
        ];
        assert_eq!(retired_wording(phrases, &allowed), Vec::<String>::new());
    }

    #[test]
    fn sites_and_scheduled_tasks_have_one_name() {
        let phrases: &[(&str, &[&str])] = &[
            ("zh-Hans", &["网站目录", "定时任务", "网站仍在使用", "网站开始使用"]),
            ("en", &["website directory", "The website", "web root", "scheduled job"]),
        ];
        assert_eq!(retired_wording(phrases, &[]), Vec::<String>::new());
    }

    #[test]
    fn return_key_is_enter_off_the_mac() {
        for os in ["windows", "linux"] {
            let named = |tag| lines_on(tag, os).filter(|(_, line)| line.contains("Return")).map(move |(id, _)| (tag, id));
            let found: BTreeSet<_> = ["en", "ja", "ko", "ru"].into_iter().flat_map(named).collect();
            assert_eq!(found, [("en", "route-back"), ("en", "transfer-edit-changed")].into(), "{os}");
        }
    }

    #[test]
    fn linux_shows_no_words_of_other_systems() {
        let shared = "Mac macOS Windows Finder PowerShell WSL Option ⌘ ⌥ ⌃ ⇧";
        let own = [
            ("zh-Hans", "访达 钥匙串 资源管理器 凭据管理器 通知区域 任务栏 菜单栏 程序坞 废纸篓 记事本"),
            (
                "en",
                "eychain Explorer Credential_Manager notification_area askbar enu_Bar menu_bar Recycle_Bin Notepad _PC",
            ),
            (
                "ja",
                "キーチェーン エクスプローラー 資格情報マネージャー 通知領域 タスクバー メニューバー メモ帳 PC",
            ),
            ("ko", "키체인 탐색기 자격_증명_관리자 알림_영역 작업_표시줄 메뉴_막대 메모장 PC"),
            (
                "ru",
                "роводник испетчер_учётных области_уведомлений анели_задач трок_меню троке_меню Блокнот ПК",
            ),
        ];
        let about_other_hosts = ["win-", "desktop-agent-", "manage-mac-", "ui-files-follow-windows", "monitor-info-macos-vm"];
        let about_other_hosts = [&about_other_hosts[..], &["monitor-status-needs-agent", "processes-status-needs-agent"]].concat();
        let never_shown = ["ui-local-shell", "ui-settings-menubar"];
        let mut found = Vec::new();
        for (tag, own) in own {
            let words: Vec<_> = shared.split(' ').chain(own.split(' ')).map(|word| word.replace('_', " ")).collect();
            for (id, line) in lines_on(tag, "linux").filter(|(id, _)| !about_other_hosts.iter().chain(&never_shown).any(|skip| id.starts_with(skip))) {
                let line = line.replace("Optional", "");
                found.extend(words.iter().filter(|word| line.contains(*word)).map(|word| format!("{tag}: {id}: {word}")));
            }
        }
        assert_eq!(found, Vec::<String>::new(), "add a .linux variant");
    }

    #[test]
    fn cloud_restore_requires_reopening() {
        for lang in ["zh-Hans", "en", "ja", "ko", "ru"] {
            let restore = Text::new("ui-backup-restore-confirm").render(lang);
            assert_eq!(Text::new("ui-cloud-restart-confirm").render(lang), restore);
            assert_eq!(Text::new("ui-cloud-restart-more").render(lang), format!("{restore}…"));
        }
    }

    #[test]
    fn agent_actions_and_sudo_dialog() {
        for (id, zh, en) in [
            ("monitor-agent-authorize", "授权此账户", "Authorize this account"),
            ("monitor-agent-reinstall", "重新安装", "Reinstall"),
            ("monitor-agent-retry", "重试", "Retry"),
            ("monitor-agent-root-note", "agent 以 root 权限运行。", "The agent runs as root."),
            ("prompt-sudo-title", "需要管理员权限", "Administrator privileges required"),
            (
                "prompt-sudo-note",
                "密码仅用于本次操作，不会保存。",
                "The password is used only for this operation and will not be saved.",
            ),
            ("prompt-sudo-wrong", "密码不正确，请重新输入。", "The password is incorrect. Try again."),
        ] {
            assert_eq!(Text::new(id).render("zh-Hans"), zh);
            assert_eq!(Text::new(id).render("en"), en);
        }
        for (id, verb) in [
            ("prompt-sudo-install", "安装"),
            ("prompt-sudo-authorize", "授权此账户使用"),
            ("prompt-sudo-uninstall", "卸载"),
        ] {
            let message = Text::new(id).arg("host", Arg::Str("db".into())).arg("user", Arg::Str("alex".into()));
            assert_complete(&message);
            assert_eq!(
                message.render("zh-Hans"),
                format!("在「db」上{verb} agent 需要 root 权限。请输入「alex」的 sudo\u{a0}密码。")
            );
        }
    }

    #[test]
    fn switches_keep_only_the_current_bundle() {
        let catalogue = Catalogue::new();
        for (tag, name, loads) in [("zh-Hans", "简体中文", 0), ("ru", "Русский", 2), ("en", "English", 3)] {
            catalogue.select(tag);
            assert_eq!(catalogue.loaded.lock().unwrap().len(), loads);
            assert_eq!(catalogue.render(None, "language-name", &[]), name);
            assert_eq!(catalogue.render(Some(tag), "language-name", &[]), name);
            let loaded = catalogue.loaded.lock().unwrap();
            let live: Vec<_> = loaded
                .iter()
                .filter(|(_, bundle)| bundle.strong_count() > 0)
                .map(|(tag, _)| tag.as_str())
                .collect();
            assert_eq!(live, [tag]);
        }
        assert_eq!(catalogue.loaded.lock().unwrap().len(), 3);
    }

    #[test]
    fn russian_does_not_load_english_or_cache_other_languages() {
        let catalogue = Catalogue::new();
        catalogue.select("ru");
        assert_eq!(catalogue.render(None, "missing", &[]), "missing");
        assert_eq!(catalogue.render(None, "error-key-unsupported", &[]), "Тип ключа {$algorithm} не поддерживается");
        assert_eq!(catalogue.render(Some("ja"), "language-name", &[]), "日本語");
        assert_eq!(catalogue.render(None, "language-name", &[]), "Русский");
        let loaded = catalogue.loaded.lock().unwrap();
        assert_eq!(loaded.iter().map(|(tag, _)| tag.as_str()).collect::<Vec<_>>(), ["ru", "ja"]);
        assert_eq!(loaded[1].1.strong_count(), 0);
    }

    #[test]
    fn localized_labels_render_counts_dates_and_named_arguments() {
        assert_eq!(
            (super::label_count("hosts-count".into(), 1), super::label_count("hosts-count".into(), 3)),
            ("1 host".into(), "3 hosts".into())
        );
        let count_in = |lang: &str, id: &str, n: u32| CATALOGUE.render(Some(lang), id, &[("n", Arg::Num(n.into()))]);
        assert_eq!(
            (count_in("zh-Hans", "hosts-count", 1), count_in("zh-Hans", "hosts-count", 3)),
            ("主机 1".into(), "主机 3".into())
        );
        for (lang, n, expected) in [
            ("zh-Hans", 6, "6 天"),
            ("en", 1, "1 day"),
            ("en", 6, "6 days"),
            ("ru", 2, "2 дня"),
            ("ja", 6, "6日"),
            ("ko", 6, "6일"),
        ] {
            assert_eq!(count_in(lang, "ui-container-duration-day", n), expected);
        }
        let sync = |lang: &str, n: u32| count_in(lang, "ui-sync-receiving", n);
        assert_eq!(
            [
                sync("en", 0),
                sync("en", 1),
                sync("en", 3),
                sync("zh-Hans", 0),
                sync("zh-Hans", 1),
                sync("zh-Hans", 3)
            ],
            [
                "This terminal receives synchronized input, no other terminal does",
                "This terminal receives synchronized input, with 1 other",
                "This terminal receives synchronized input, with 3 others",
                "仅此终端接收同步输入",
                "此终端接收同步输入 · 其他接收终端 1",
                "此终端接收同步输入 · 其他接收终端 3",
            ]
        );
        assert_eq!(count_in("en", "hosts-count", 1), "1 host");
        assert_eq!(count_in("en", "hosts-count", 2), "2 hosts");
        assert_eq!(
            Text::new("date-month-day").arg("month", Arg::Num(5)).arg("day", Arg::Num(9)).render("en"),
            "May 9"
        );

        let args = |pairs: &[(&str, &str)]| pairs.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
        assert_eq!(
            super::label_args("ui-status-connected".into(), args(&[("n", "1"), ("total", "12")])),
            "Connected 1 / 12"
        );
        assert_eq!(
            super::label_args("ui-status-transfers-speed".into(), args(&[("down", "1"), ("up", "2"), ("speed", "3 MB/s")])),
            "Downloads 1 · Uploads 2 · 3 MB/s"
        );
    }
}
