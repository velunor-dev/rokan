//! The form of a plugin's action, and the arguments it is answered with. `manifest::check_value`, the rule the agent
//! applies, decides whether a value is accepted; the texts here only say which part of that rule it breaks.
//! A form on a status block shows the values in use, never the field's default in their place: sending the form would
//! change a setting nobody touched. A missing value or null means «not set» and starts empty; a switch cannot show that,
//! so `readable` keeps its form closed. The choice in use is offered even when the table no longer has it. One the field
//! refuses stays in `text` without an option, so `check` asks for another; an empty text could pass for an answer.
//! Every declared field is sent, an empty optional one as `""`: the agent refuses arguments with a field missing.
//! `visible` and `enabled` are always true until `ui.js` runs in the app.

use std::fmt;

use rokan_core::collect::plugins::PluginArgs;
use rokan_core::collect::sites::Secret;
use rokan_plugin_core::manifest::{Action, Choice, Field, FieldKind, Manifest, Query, QueryKind, chars, check_value, fixed_default, in_set};
use serde_json::{Map, Value};

use super::page::{QueryData, keys};
use super::text::{line, local, visible};
use super::{PluginText, say};
use crate::i18n::list;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PluginFieldKind {
    Text,
    Secret,
    Number,
    Bool,
    Choice,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginOption {
    pub value: String,
    pub label: String,
}

/// `on` is the value of a `Bool` and `text` that of the others, always empty for a `Secret`. A choice whose `text` is
/// no option shows as not chosen. `free_text`: a choice whose options are not known, answered by typing. `beside`: a number on the line of the text before it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginField {
    pub id: String,
    pub label: String,
    pub kind: PluginFieldKind,
    pub hint: String,
    pub optional: bool,
    pub options: Vec<PluginOption>,
    pub free_text: bool,
    pub text: String,
    pub on: bool,
    pub visible: bool,
    pub enabled: bool,
    pub beside: bool,
}

/// `row` is the identifier the action is sent with. `issue` and `busy` are the state's to fill.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginForm {
    pub ticket: u64,
    pub title: String,
    pub message: Option<String>,
    pub confirm: String,
    pub danger: bool,
    pub row: Option<String>,
    pub fields: Vec<PluginField>,
    pub issue: Option<PluginText>,
    pub busy: bool,
}

#[derive(Clone)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginInput {
    pub id: String,
    pub text: Secret,
    pub on: bool,
}

impl fmt::Debug for PluginInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PluginInput({})", self.id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginFieldIssue {
    pub id: String,
    pub message: String,
}

pub(crate) fn form<'a>(m: &Manifest, a: &Action, row: Option<&str>, data: &dyn Fn(&str) -> Option<&'a QueryData>, lang: &str) -> PluginForm {
    let label = local(&a.label, lang);
    let title = match row.map(line) {
        None => label.clone(),
        Some(row) => {
            let asks = a.danger && a.fields.is_empty();
            let id = if asks { "plugin-page-row-question" } else { "plugin-page-row-title" };
            say(id, &[("action", &label), ("row", &row)], lang)
        }
    };
    let status = a.on.as_deref().and_then(|on| m.query(on)).filter(|q| q.kind == QueryKind::Status);
    let values = status.and_then(|q| data(&q.id)).and_then(|d| d.rows.first());
    let mut fields: Vec<PluginField> = Vec::new();
    for f in &a.fields {
        let in_use = status.is_some_and(|q| q.columns.iter().any(|c| c.id == f.id));
        let start = if in_use {
            values.and_then(|row| row.get(&f.id)).cloned().unwrap_or_default()
        } else {
            fixed_default(f)
        };
        let mut options: Vec<_> = match (&f.options, &f.options_from) {
            (Some(options), _) => options.iter().map(|o| option(o, lang)).collect(),
            (None, Some(from)) => m
                .query(from)
                .zip(data(from).filter(|d| !d.truncated))
                .map(|(q, d)| keys(q, d).filter(|key| check_value(f, &Value::from(*key)).is_ok()).map(named).collect())
                .unwrap_or_default(),
            (None, None) => Vec::new(),
        };
        let free_text = f.options_from.is_some() && options.is_empty();
        let mut text = match (f.kind, &start) {
            (FieldKind::Secret | FieldKind::Bool, _) | (_, Value::Null) => String::new(),
            (_, Value::String(text)) => visible(text),
            (_, value) => value.to_string(),
        };
        if f.kind == FieldKind::Choice && !free_text && !options.iter().any(|o| o.value == text) {
            if !in_use {
                text.clear();
            } else if !text.is_empty() && check_value(f, &Value::from(&*text)).is_ok() {
                options.push(named(&text));
            }
        }
        fields.push(PluginField {
            id: f.id.clone(),
            label: local(&f.label, lang),
            kind: match f.kind {
                FieldKind::Text => PluginFieldKind::Text,
                FieldKind::Secret => PluginFieldKind::Secret,
                FieldKind::Number => PluginFieldKind::Number,
                FieldKind::Bool => PluginFieldKind::Bool,
                FieldKind::Choice => PluginFieldKind::Choice,
            },
            hint: hint(f, lang),
            optional: f.optional,
            options,
            free_text,
            text,
            on: f.kind == FieldKind::Bool && start == Value::Bool(true),
            visible: true,
            enabled: true,
            beside: f.kind == FieldKind::Number && fields.last().is_some_and(|before| before.kind == PluginFieldKind::Text),
        });
    }
    PluginForm {
        ticket: 0,
        title,
        message: a.confirm.as_ref().map(|text| local(text, lang)),
        confirm: if status.is_some() && !fields.is_empty() {
            say("ui-save", &[], lang)
        } else {
            label
        },
        danger: a.danger,
        row: row.map(Into::into),
        fields,
        issue: None,
        busy: false,
    }
}

fn option(o: &Choice, lang: &str) -> PluginOption {
    PluginOption {
        value: o.value.clone(),
        label: local(&o.label, lang),
    }
}

fn named(key: &str) -> PluginOption {
    PluginOption {
        value: key.into(),
        label: line(key),
    }
}

pub(crate) fn readable(q: &Query, a: &Action, data: Option<&QueryData>) -> bool {
    let mut switches = a.fields.iter().filter(|f| f.kind == FieldKind::Bool && q.columns.iter().any(|c| c.id == f.id));
    data.and_then(|d| d.rows.first())
        .is_some_and(|row| switches.all(|f| row.get(&f.id).is_some_and(Value::is_boolean)))
}

pub(crate) fn check(a: &Action, inputs: &[PluginInput], lang: &str) -> Vec<PluginFieldIssue> {
    let broken = a.fields.iter().filter_map(|f| {
        let value = value(f, inputs);
        check_value(f, &value).err().map(|_| PluginFieldIssue {
            id: f.id.clone(),
            message: problem(f, &value, lang),
        })
    });
    broken.collect()
}

pub(crate) fn args(a: &Action, row: Option<&str>, inputs: &[PluginInput], lang: &str) -> Result<PluginArgs, Vec<PluginFieldIssue>> {
    let issues = check(a, inputs, lang);
    if !issues.is_empty() {
        return Err(issues);
    }
    let mut args: Map<_, _> = a.fields.iter().map(|f| (f.id.clone(), value(f, inputs))).collect();
    if let Some(row) = row {
        args.insert("row".into(), row.into());
    }
    Ok(PluginArgs(args))
}

fn value(f: &Field, inputs: &[PluginInput]) -> Value {
    let input = inputs.iter().find(|input| input.id == f.id);
    let text = input.map_or("", |input| input.text.expose());
    match f.kind {
        FieldKind::Bool => input.map(|input| input.on).into(),
        FieldKind::Number => text.trim().parse::<i64>().ok().into(),
        FieldKind::Text | FieldKind::Secret | FieldKind::Choice => text.into(),
    }
}

fn problem(f: &Field, value: &Value, lang: &str) -> String {
    let text = value.as_str().unwrap_or_default();
    let length = |id, n: Option<i64>| say(id, &[("n", &n.unwrap_or(0).to_string())], lang);
    match f.kind {
        FieldKind::Number => number(f, lang),
        FieldKind::Bool => say("plugin-page-rule-choice", &[], lang),
        FieldKind::Choice if text.is_empty() || f.options.is_some() => say("plugin-page-rule-choice", &[], lang),
        FieldKind::Secret if text.chars().any(char::is_control) => say("plugin-page-rule-control", &[], lang),
        FieldKind::Text | FieldKind::Choice if !chars(spec(f)).is_ok_and(|set| in_set(set, text)) => characters(f, lang),
        _ if text.is_empty() => say("plugin-page-rule-empty", &[], lang),
        _ if (text.chars().count() as i64) < f.min.unwrap_or(0) => length("plugin-page-rule-min", f.min),
        _ => length("plugin-page-rule-max", f.max),
    }
}

fn hint(f: &Field, lang: &str) -> String {
    let max = f.max.unwrap_or(0).to_string();
    let length = match f.min.unwrap_or(0) {
        0 => say("plugin-page-rule-max", &[("n", &max)], lang),
        min => say("plugin-page-rule-length", &[("min", &min.to_string()), ("max", &max)], lang),
    };
    let mut rules = match f.kind {
        FieldKind::Number => vec![number(f, lang)],
        FieldKind::Bool => vec![],
        FieldKind::Choice if f.options.is_some() => vec![],
        FieldKind::Secret => vec![length],
        FieldKind::Text | FieldKind::Choice => vec![length, characters(f, lang)],
    };
    if f.optional {
        rules.push(say("plugin-page-rule-optional", &[], lang));
    }
    rules.join(" · ")
}

fn number(f: &Field, lang: &str) -> String {
    let bound = |n: Option<i64>| n.unwrap_or(0).to_string();
    say("plugin-page-rule-number", &[("min", &bound(f.min)), ("max", &bound(f.max))], lang)
}

fn spec(f: &Field) -> &str {
    f.chars.as_deref().unwrap_or_default()
}

fn characters(f: &Field, lang: &str) -> String {
    let mut items = Vec::new();
    let mut rest: Vec<char> = spec(f).chars().collect();
    while let Some(&first) = rest.first() {
        let range = rest.len() > 2 && rest[1] == '-';
        items.push(match first {
            _ if range => format!("{first}–{}", rest[2]),
            ' ' => say("plugin-page-rule-space", &[], lang),
            _ => first.into(),
        });
        rest.drain(..if range { 3 } else { 1 });
    }
    let last = items.pop().unwrap_or_default();
    let all = if items.is_empty() {
        last
    } else {
        say("plugin-page-rule-and", &[("a", &list(&items, lang)), ("b", &last)], lang)
    };
    say("plugin-page-rule-chars", &[("chars", &all)], lang)
}

#[cfg(test)]
mod tests {
    use super::super::official::official;
    use super::super::testing::{LANGUAGES, bundle, manifest};
    use super::*;
    use rokan_core::collect::plugins::PluginSource;
    use rokan_plugin_core::call::check_args;
    use serde_json::json;

    fn parsed(more: Value) -> Manifest {
        let b = bundle(manifest(more), &[("server.js", b"")], PluginSource::File);
        Manifest::from_json(&b.package.manifest_json).unwrap()
    }

    fn data(rows: Value) -> QueryData {
        QueryData {
            rows: rows.as_array().unwrap().iter().map(|r| r.as_object().unwrap().clone()).collect(),
            ..QueryData::default()
        }
    }

    fn input(id: &str, text: &str, on: bool) -> PluginInput {
        PluginInput {
            id: id.into(),
            text: Secret::from(text.to_owned()),
            on,
        }
    }

    fn shown<'a>(form: &'a PluginForm, id: &str) -> &'a PluginField {
        form.fields.iter().find(|f| f.id == id).unwrap()
    }

    fn redis() -> &'static Manifest {
        &official().iter().find(|b| b.package.manifest.id == "redis").unwrap().package.manifest
    }

    fn postgresql() -> &'static Manifest {
        &official().iter().find(|b| b.package.manifest.id == "postgresql").unwrap().package.manifest
    }

    #[test]
    fn status_forms_start_from_the_values_in_use() {
        let (m, a) = (redis(), redis().action("access").unwrap());
        let settings = data(json!([{"bind": "0.0.0.0", "port": 6380, "password_required": true}]));
        let form = form(m, a, None, &|id| (id == "settings").then_some(&settings), "zh-Hans");
        assert_eq!((&*form.title, &*form.confirm, form.danger, form.row), ("访问设置", "保存", true, None));
        assert_eq!(form.message.as_deref(), Some("已建立的连接不受影响；客户端下次连接起必须使用新的地址和密码。"));
        let values: Vec<_> = form.fields.iter().map(|f| (&*f.id, f.kind, &*f.text, f.on, f.beside)).collect();
        use PluginFieldKind::*;
        assert_eq!(
            values,
            [
                ("bind", Text, "0.0.0.0", false, false),
                ("port", Number, "6380", false, true),
                ("password_required", Bool, "", true, false),
                ("password", Secret, "", false, false),
            ]
        );
    }

    #[test]
    fn refused_current_value_is_not_defaulted() {
        let m = redis();
        let of = |action: &str, row: Value| {
            let settings = data(json!([row]));
            form(m, m.action(action).unwrap(), None, &|_| Some(&settings), "en")
        };
        let memory = of("memory", json!({"max_memory": "2 g\u{202e}b", "max_memory_policy": "other"}));
        assert_eq!([&*memory.fields[0].text, &*memory.fields[1].text], ["2 g⟨U+202E⟩b", "other"]);
        assert!(memory.fields[1].options.iter().all(|o| o.value != "other"), "it has to be chosen anew");
        let inputs: Vec<_> = memory.fields.iter().map(|f| input(&f.id, &f.text, f.on)).collect();
        let issues = check(m.action("memory").unwrap(), &inputs, "en");
        assert_eq!(issues.iter().map(|i| &*i.id).collect::<Vec<_>>(), ["max_memory", "max_memory_policy"]);
        let access = of("access", json!({"port": 0}));
        assert_eq!(
            [&*shown(&access, "bind").text, &*shown(&access, "port").text],
            ["", "0"],
            "missing is empty, not the default"
        );
    }

    #[test]
    fn a_form_waits_for_what_it_starts_from() {
        let m = redis();
        let access = m.action("access").unwrap();
        for (rows, ready) in [
            (Some(json!([{"bind": "a", "port": 1, "password_required": false}])), true),
            (Some(json!([{"bind": "", "port": 1, "password_required": false}])), true),
            (Some(json!([{"bind": null, "password_required": true}])), true),
            (Some(json!([{"bind": "a", "port": 1}])), false),
            (Some(json!([{"bind": "a", "port": 1, "password_required": "yes"}])), false),
            (Some(json!([])), false),
            (None, false),
        ] {
            assert_eq!(
                readable(m.query("settings").unwrap(), access, rows.clone().map(data).as_ref()),
                ready,
                "{rows:?}"
            );
        }
    }

    #[test]
    fn choices_follow_the_table() {
        let m = postgresql();
        let create = m.action("create_database").unwrap();
        let owner = |roles: Option<&QueryData>| {
            let form = form(m, create, None, &|id| roles.filter(|_| id == "roles"), "en");
            let field = shown(&form, "owner").clone();
            (field.options.into_iter().map(|o| o.value).collect::<Vec<_>>(), field.free_text, field.text)
        };
        let names = |names: &[&str]| data(names.iter().map(|n| json!({"name": n})).collect());
        assert_eq!(owner(None), (vec![], true, "postgres".into()));
        assert_eq!(
            owner(Some(&names(&["app", "postgres"]))),
            (vec!["app".into(), "postgres".into()], false, "postgres".into())
        );
        assert_eq!(
            owner(Some(&names(&["app"]))),
            (vec!["app".into()], false, String::new()),
            "a default that is no option"
        );
        assert_eq!(owner(Some(&names(&["a b"]))), (vec![], true, "postgres".into()), "nothing to choose from");
        let mut invalid = names(&["app", "twice", "twice"]);
        invalid.invalid = vec![1, 2];
        assert_eq!(owner(Some(&invalid)).0, ["app"]);
        let mut cut = names(&["app"]);
        cut.truncated = true;
        assert_eq!(
            owner(Some(&cut)),
            (vec![], true, "postgres".into()),
            "the wanted one may be among those left out"
        );
    }

    #[test]
    fn a_current_choice_is_kept_or_chosen_anew() {
        let m = parsed(json!({
            "queries": [
                {"id": "s", "kind": "status", "label": {"en": "S"}, "columns": [{"id": "owner", "label": {"en": "O"}}]},
                {"id": "t", "label": {"en": "T"}, "columns": [{"id": "name", "label": {"en": "N"}, "chars": "a-z", "max": 1024}]}],
            "actions": [{"id": "set", "on": "s", "label": {"en": "Set"}, "fields": [
                {"id": "owner", "kind": "choice", "label": {"en": "O"}, "options_from": "t", "chars": "a-z", "max": 300}]}]
        }));
        let long = "a".repeat(257);
        let names = data(json!([{"name": "app"}, {"name": &long}]));
        for (name, current, options, saved) in [
            ("listed", json!("app"), vec!["app"], Some("app")),
            ("gone", json!("old"), vec!["app", "old"], Some("old")),
            ("cut name", json!(&long), vec!["app", &long], Some(&*long)),
            ("not set", json!(null), vec!["app"], Some("")),
            ("empty", json!(""), vec!["app"], Some("")),
            ("refused", json!("Old 1"), vec!["app"], None),
        ] {
            let settings = data(json!([{"owner": current}]));
            let form = form(&m, &m.actions[0], None, &|id| Some(if id == "s" { &settings } else { &names }), "en");
            let field = shown(&form, "owner");
            assert_eq!(field.options.iter().map(|o| &*o.value).collect::<Vec<_>>(), options, "{name}");
            let sent = args(&m.actions[0], None, &[input("owner", &field.text, false)], "en");
            assert_eq!(sent.ok().map(|a| a.0["owner"].clone()), saved.map(Value::from), "{name}");
        }
    }

    #[test]
    fn fields_take_only_what_they_may_show() {
        let m = parsed(json!({
            "queries": [
                {"id": "s", "kind": "status", "label": {"en": "S"}, "columns": [{"id": "password", "label": {"en": "P"}}]},
                {"id": "t", "label": {"en": "T"}, "columns": [{"id": "name", "label": {"en": "N"}, "chars": "a-z", "max": 4}]}],
            "actions": [
                {"id": "set", "on": "s", "label": {"en": "Set"}, "fields": [
                    {"id": "password", "kind": "secret", "label": {"en": "a"}, "max": 9},
                    {"id": "name", "kind": "choice", "label": {"en": "b"}, "options_from": "t", "chars": "a-f", "max": 4}]},
                {"id": "restart", "on": "s", "label": {"en": "Restart"}, "danger": true}]
        }));
        let (status, table) = (data(json!([{"password": "hunter2"}])), data(json!([{"name": "abc"}, {"name": "xyz"}])));
        let of = |action: &str| form(&m, m.action(action).unwrap(), None, &|id| Some(if id == "s" { &status } else { &table }), "en");
        let set = of("set");
        assert!(set.fields[0].text.is_empty() && !format!("{set:?}").contains("hunter2"));
        assert_eq!(set.fields[1].options.iter().map(|o| &*o.value).collect::<Vec<_>>(), ["abc"]);
        assert_eq!([&*set.confirm, &*of("restart").confirm], ["Save", "Restart"], "nothing to save without fields");
    }

    #[test]
    fn titles_and_buttons() {
        let postgresql = postgresql();
        let of = |action: &str, row: Option<&str>| {
            let form = form(postgresql, postgresql.action(action).unwrap(), row, &|_| None, "zh-Hans");
            (form.title, form.confirm, form.message.is_some(), form.danger, form.row)
        };
        let text = |s: &str| s.to_owned();
        assert_eq!(of("create_database", None), (text("新建数据库"), text("新建数据库"), false, false, None));
        assert_eq!(
            of("drop_database", Some("billing")),
            (text("删除「billing」？"), text("删除"), true, true, Some(text("billing")))
        );
        assert_eq!(
            of("set_password", Some("app")),
            (text("更改密码「app」"), text("更改密码"), false, false, Some(text("app")))
        );
    }

    fn every_kind() -> Manifest {
        parsed(json!({
            "queries": [{"id": "t", "label": {"en": "T"}, "columns": [{"id": "name", "label": {"en": "N"}, "chars": "a-z", "max": 4}]}],
            "actions": [
                {"id": "one", "label": {"en": "One"}, "fields": [
                    {"id": "text", "kind": "text", "label": {"en": "a"}, "chars": "a-z0-9_ -", "min": 2, "max": 4},
                    {"id": "secret", "kind": "secret", "label": {"en": "b"}, "min": 8, "max": 9, "optional": true},
                    {"id": "number", "kind": "number", "label": {"en": "c"}, "min": -5, "max": 5},
                    {"id": "bool", "kind": "bool", "label": {"en": "d"}},
                    {"id": "fixed", "kind": "choice", "label": {"en": "e"}, "options": [{"value": "x", "label": {"en": "X"}}]},
                    {"id": "table", "kind": "choice", "label": {"en": "f"}, "options_from": "t", "chars": "a-z", "min": 1, "max": 3}]},
                {"id": "row", "label": {"en": "Row"}, "on": "t", "row": true}]
        }))
    }

    #[test]
    fn args_agree_with_the_core() {
        let m = every_kind();
        let a = m.action("one").unwrap();
        let valid = [
            ("text", "ab"),
            ("secret", "12345678"),
            ("number", "3"),
            ("bool", ""),
            ("fixed", "x"),
            ("table", "abc"),
        ];
        for (id, text, value, message) in [
            ("text", "ab", json!("ab"), None),
            ("text", "a_-", json!("a_-"), None),
            ("text", "", json!(""), Some("不能为空")),
            ("text", "a", json!("a"), Some("至少 2 个字符")),
            ("text", "abcde", json!("abcde"), Some("最多 4 个字符")),
            ("text", "Ab", json!("Ab"), Some("只能包含 a–z、0–9、_、空格 和 -")),
            ("secret", "", json!(""), None),
            ("secret", "数据库密码一二三", json!("数据库密码一二三"), None),
            ("secret", "1234567", json!("1234567"), Some("至少 8 个字符")),
            ("secret", "1234567890", json!("1234567890"), Some("最多 9 个字符")),
            ("secret", "12345678\n", json!("12345678\n"), Some("不能包含控制字符")),
            ("number", "-5", json!(-5), None),
            ("number", " 5 ", json!(5), None),
            ("number", "6", json!(6), Some("-5 至 5 之间的整数")),
            ("number", "1.5", json!(1.5), Some("-5 至 5 之间的整数")),
            ("number", "", json!(null), Some("-5 至 5 之间的整数")),
            (
                "number",
                "99999999999999999999",
                json!(99999999999999999999u128 as f64),
                Some("-5 至 5 之间的整数"),
            ),
            ("fixed", "x", json!("x"), None),
            ("fixed", "", json!(""), Some("需选择一项")),
            ("fixed", "y", json!("y"), Some("需选择一项")),
            ("table", "", json!(""), Some("需选择一项")),
            ("table", "A", json!("A"), Some("只能包含 a–z")),
        ] {
            let inputs = valid.map(|(other, value)| input(other, if other == id { text } else { value }, other == "bool"));
            let mut core = json!({"text": "ab", "secret": "12345678", "number": 3, "bool": true, "fixed": "x", "table": "abc"});
            core[id] = value;
            let verdict = check_args(&m, a, &core);
            assert_eq!(verdict.is_err(), message.is_some(), "{id} {text:?}: {verdict:?}");
            match (args(a, None, &inputs, "zh-Hans"), message) {
                (Ok(args), None) => assert_eq!(Value::Object(args.0), core, "{id} {text:?}"),
                (Err(issues), Some(message)) => {
                    let issue = PluginFieldIssue {
                        id: id.into(),
                        message: message.into(),
                    };
                    assert_eq!(issues, [issue], "{text:?}");
                }
                (result, _) => panic!("{id} {text:?}: {result:?}"),
            }
        }
        assert_eq!(check(a, &[], "en").len(), 5, "only the optional field may be missing");
        let row = m.action("row").unwrap();
        let sent = args(row, Some("ab"), &[], "en").unwrap();
        assert_eq!(check_args(&m, row, &Value::Object(sent.0)), Ok(json!({"row": "ab"})));
    }

    #[test]
    fn hints_state_the_rule() {
        let m = every_kind();
        let hints = |lang| {
            form(&m, m.action("one").unwrap(), None, &|_| None, lang)
                .fields
                .into_iter()
                .map(|f| f.hint)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            hints("zh-Hans"),
            [
                "2 至 4 个字符 · 只能包含 a–z、0–9、_、空格 和 -",
                "8 至 9 个字符 · 可留空",
                "-5 至 5 之间的整数",
                "",
                "",
                "1 至 3 个字符 · 只能包含 a–z",
            ]
        );
        for lang in LANGUAGES {
            assert!(hints(lang).iter().all(|h| !h.contains("plugin-") && !h.contains('{')), "{lang}");
        }
    }

    #[test]
    fn secrets_never_reach_debug() {
        let m = postgresql();
        let a = m.action("create_role").unwrap();
        let secret = "hunter2-hunter2";
        let inputs = [input("name", "app", false), input("password", secret, false)];
        let args = args(a, None, &inputs, "en").unwrap();
        assert_eq!(args.0["password"], secret);
        let refused = [input("name", secret, false), input("password", &secret.repeat(20), false)];
        let form = form(m, a, None, &|_| None, "en");
        let shown = format!("{inputs:?} {args:?} {refused:?} {:?} {form:?}", check(a, &refused, "en"));
        assert!(!shown.contains("hunter2"), "{shown}");
        assert!(shown.starts_with("[PluginInput(name), PluginInput(password)]"));
    }
}
