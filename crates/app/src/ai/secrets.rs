//! Only the explicit reveal and import calls return values. Keep them zeroizing across
//! the unlock generation check and report parse errors by line number alone. A draft to save becomes
//! a `SecretDraft` (zeroizing values) before the save is checked and dispatched, so a refused save or
//! a task that returns early (lock, dismissal) wipes it.
//! The macOS caller owns the recoverable trash operation and can substitute it in tests.

use super::{AiModel, AppError, Arg, SecretGrant, Text, app_error, parse};
use crate::backend::SecretValues;
use rokan_core::platform_secrets::{Platform, SecretDraft, VARS_LIMIT, valid_name, valid_value, valid_var};
use std::sync::Arc;
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SecretPlatform {
    Cloudflare,
    Aws,
    Spaceship,
    Github,
    Other,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
#[derive(Clone, PartialEq, Eq)]
pub struct PlatformSecretRow {
    pub id: String,
    pub name: String,
    pub platform: SecretPlatform,
    pub vars: Vec<String>,
    pub note: String,
    pub last_used_at: Option<i64>,
    pub key_count: u32,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SecretVar {
    pub name: String,
    pub value: String,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SecretDraftInput {
    pub name: String,
    pub platform: SecretPlatform,
    pub note: String,
    pub vars: Vec<SecretVar>,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct EnvSource {
    pub(crate) path: String,
    pub(crate) metadata: Option<std::fs::Metadata>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl EnvSource {
    pub fn path(&self) -> String {
        self.path.clone()
    }
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct EnvPreview {
    pub vars: Vec<SecretVar>,
    pub source: Arc<EnvSource>,
}

fn expose(vars: SecretValues) -> Vec<SecretVar> {
    vars.into_iter()
        .map(|(name, mut value)| SecretVar {
            name,
            value: std::mem::take(&mut *value),
        })
        .collect()
}

fn assignment(line: &str) -> Option<(&str, &str)> {
    let line = line.strip_prefix("export").filter(|rest| rest.starts_with(char::is_whitespace)).unwrap_or(line);
    let (name, raw) = line.split_once('=')?;
    let name = name.trim();
    if !valid_var(name) {
        return None;
    }
    let raw = raw.trim();
    let value = match raw.chars().next() {
        Some(quote @ ('\'' | '"')) => {
            let (value, tail) = raw[1..].split_once(quote)?;
            let tail = tail.trim_start();
            if !tail.is_empty() && !tail.starts_with('#') {
                return None;
            }
            value
        }
        _ => raw.split_once('#').map_or(raw, |(value, _)| value.trim_end()),
    };
    valid_value(value.as_bytes()).then_some((name, value))
}

fn parse_env(text: &str) -> Result<SecretValues, usize> {
    let mut vars = vec![];
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (name, value) = assignment(line).ok_or(i + 1)?;
        if vars.len() == VARS_LIMIT {
            return Err(i + 1);
        }
        vars.push((name.to_owned(), Zeroizing::new(value.to_owned())));
    }
    Ok(vars)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl AiModel {
    pub async fn platform_secrets(&self) -> Result<Vec<PlatformSecretRow>, AppError> {
        let rows = self.run(|b| b.platform_secrets()).await?;
        Ok(rows
            .into_iter()
            .map(|(s, key_count)| PlatformSecretRow {
                id: s.id.to_string(),
                name: s.name,
                platform: match s.platform {
                    Platform::Cloudflare => SecretPlatform::Cloudflare,
                    Platform::Aws => SecretPlatform::Aws,
                    Platform::Spaceship => SecretPlatform::Spaceship,
                    Platform::Github => SecretPlatform::Github,
                    Platform::Other => SecretPlatform::Other,
                },
                vars: s.vars,
                note: s.note,
                last_used_at: s.last_used_at,
                key_count,
            })
            .collect())
    }
}

pub(super) fn platform_draft(draft: SecretDraftInput) -> SecretDraft {
    SecretDraft {
        name: draft.name,
        platform: match draft.platform {
            SecretPlatform::Cloudflare => Platform::Cloudflare,
            SecretPlatform::Aws => Platform::Aws,
            SecretPlatform::Spaceship => Platform::Spaceship,
            SecretPlatform::Github => Platform::Github,
            SecretPlatform::Other => Platform::Other,
        },
        note: draft.note,
        vars: draft.vars.into_iter().map(|v| (v.name, Zeroizing::new(v.value))).collect(),
    }
}

impl AiModel {
    pub async fn secret_values(&self, id: String) -> Result<Vec<SecretVar>, AppError> {
        let id = parse(id)?;
        self.run(move |b| b.secret_values(id)).await.map(expose)
    }

    pub async fn save_platform_secret(&self, id: Option<String>, draft: SecretDraftInput) -> Result<(), AppError> {
        self.save_draft(id, platform_draft(draft)).await
    }

    pub(super) async fn save_draft(&self, id: Option<String>, draft: SecretDraft) -> Result<(), AppError> {
        let id = id.map(parse).transpose()?;
        self.run(move |b| b.save_platform_secret(id, draft)).await
    }

    pub async fn delete_platform_secret(&self, id: String) -> Result<(), AppError> {
        let id = parse(id)?;
        self.run(move |b| b.delete_platform_secret(id)).await
    }

    pub async fn secret_delete_impact(&self, id: String) -> Result<Vec<SecretGrant>, AppError> {
        let id = parse(id)?;
        self.run(move |b| b.secret_delete_impact(id)).await
    }

    pub async fn parse_env_file(&self, path: String) -> Result<EnvPreview, AppError> {
        let (vars, source) = self
            .run(move |b| {
                Box::pin(async move {
                    let (bytes, source) = b.read_env_file(path).await?;
                    let vars = std::str::from_utf8(&bytes)
                        .map_err(|e| bytes[..e.valid_up_to()].iter().filter(|&&b| b == b'\n').count() + 1)
                        .and_then(parse_env);
                    Ok((vars, source))
                })
            })
            .await?;
        let vars = vars.map_err(|line| app_error(&Text::new("ai-env-invalid-line").arg("line", Arg::Str(line.to_string()))))?;
        Ok(EnvPreview {
            vars: expose(vars),
            source: Arc::new(source),
        })
    }

    pub async fn trash_file(&self, source: Arc<EnvSource>) -> Result<Option<String>, AppError> {
        let real = source.metadata.is_some();
        let path = self.run(move |b| b.trash_file(source)).await?;
        if real && path.is_none() {
            return Err(app_error(&Text::new("ai-env-changed")));
        }
        Ok(path)
    }
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SecretCheck {
    pub valid_name: bool,
    pub invalid: Vec<String>,
    pub valid: bool,
    pub can_add: bool,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn secret_check(name: String, variables: Vec<String>) -> SecretCheck {
    let valid_name = valid_name(&name);
    let mut valid = valid_name && (1..=VARS_LIMIT).contains(&variables.len());
    let mut invalid = Vec::new();
    for (i, v) in variables.iter().enumerate() {
        if v.is_empty() {
            valid = false;
        } else if !valid_var(v) || variables[..i].contains(v) {
            valid = false;
            if !invalid.contains(v) {
                invalid.push(v.clone());
            }
        }
    }
    SecretCheck {
        valid_name,
        invalid,
        valid,
        can_add: variables.len() < VARS_LIMIT,
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn platform_label(platform: SecretPlatform) -> String {
    crate::i18n::t(match platform {
        SecretPlatform::Cloudflare => "ui-ai-platform-cloudflare",
        SecretPlatform::Aws => "ui-ai-platform-aws",
        SecretPlatform::Spaceship => "ui-ai-platform-spaceship",
        SecretPlatform::Github => "ui-ai-platform-github",
        SecretPlatform::Other => "ui-ai-platform-other",
    })
}
