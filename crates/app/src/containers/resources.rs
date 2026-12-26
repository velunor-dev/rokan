//! Resource references come from all container IDs, including stopped containers and images with moved tags.

use super::{Container, ImageRow, NetworkRow, Tab, VolumeRow};
use crate::backend::DockerLink;
use crate::i18n::{self, Arg, tf_in};
use rokan_core::ssh::DockerError;
use std::collections::HashMap;

pub(super) fn anonymous(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) enum Resources {
    Images(Vec<ImageRow>, HashMap<String, Vec<String>>),
    Volumes(Vec<VolumeRow>),
    Networks(Vec<NetworkRow>),
}

pub(super) fn reason(id: &str, names: impl Iterator<Item = String>, lang: &str) -> Option<String> {
    let mut names = names.take(4).collect::<Vec<_>>();
    if names.is_empty() {
        return None;
    }
    let more = names.len() > 3;
    names.truncate(3);
    names.sort();
    let mut text = i18n::list(&names, lang);
    if more || text.len() > 384 {
        text.truncate(text.floor_char_boundary(384));
        text.push('…');
    }
    Some(tf_in(lang, id, &[("names", Arg::Str(text))]))
}

impl super::Rows {
    pub(super) fn localize(&mut self, lang: &str) {
        for row in &mut self.images {
            row.localize(self.image_users.get(&row.image.id).map_or(&[], Vec::as_slice), lang);
        }
        self.volumes.iter_mut().for_each(|row| row.localize(lang));
        self.networks.iter_mut().for_each(|row| row.localize(lang));
    }
}

pub(super) async fn resources(link: &dyn DockerLink, tab: Tab, rows: &[Container]) -> Result<Resources, DockerError> {
    let refs = link.references(rows.iter().map(|r| r.id.clone()).collect()).await?;
    let mut remaining = 1024 * 1024usize;
    let mut charge = |name: &str, value: &str| -> Result<(String, String), DockerError> {
        remaining = remaining.checked_sub(name.len() + value.len()).ok_or(DockerError::InvalidOutput)?;
        Ok((name.into(), value.into()))
    };
    Ok(match tab {
        Tab::Images => {
            let images = link.images().await?;
            let mut users: HashMap<String, Vec<String>> = HashMap::new();
            for d in refs {
                remaining = remaining.checked_sub(d.name.len()).ok_or(DockerError::InvalidOutput)?;
                users.entry(d.image_id).or_default().push(d.name);
            }
            let (mut budget, lang) = (1024 * 1024usize, i18n::current_tag());
            let mut list = Vec::new();
            for image in images {
                let names = users.get(&image.id).map_or(&[][..], Vec::as_slice);
                let row = ImageRow::new(image, names, lang);
                if let Some(reason) = &row.disabled_reason {
                    budget = budget.checked_sub(reason.len()).ok_or(DockerError::InvalidOutput)?;
                }
                list.push(row);
            }
            Resources::Images(list, users)
        }
        Tab::Volumes => {
            let volumes = link.volumes().await?;
            let lang = i18n::current_tag();
            Resources::Volumes(
                volumes
                    .into_iter()
                    .map(|volume| {
                        let mounts: HashMap<_, _> = refs
                            .iter()
                            .filter_map(|d| {
                                d.mounts
                                    .iter()
                                    .find(|m| m.kind == "volume" && m.source == volume.name)
                                    .map(|m| charge(&d.name, &m.destination))
                            })
                            .collect::<Result<_, _>>()?;
                        Ok(VolumeRow::new(volume, mounts, lang))
                    })
                    .collect::<Result<_, DockerError>>()?,
            )
        }
        Tab::Networks => {
            let networks = link.networks().await?;
            let lang = i18n::current_tag();
            Resources::Networks(
                networks
                    .into_iter()
                    .map(|network| {
                        let addresses: HashMap<_, _> = refs
                            .iter()
                            .filter_map(|d| d.networks.iter().find(|(name, _)| *name == network.name).map(|(_, ip)| charge(&d.name, ip)))
                            .collect::<Result<_, _>>()?;
                        Ok(NetworkRow::new(network, addresses, lang))
                    })
                    .collect::<Result<_, DockerError>>()?,
            )
        }
        Tab::Containers => return Err(DockerError::InvalidOutput),
    })
}
