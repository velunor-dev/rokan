use crate::{UpdateError, sign::decode_signature};
use serde::Deserialize;
use std::{fmt, str::FromStr};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Version(u64, u64, u64);

impl FromStr for Version {
    type Err = UpdateError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut parts = s.split('.');
        let mut next = || {
            let part = parts.next().ok_or(UpdateError::Version)?;
            if part.starts_with('+') || (part.len() > 1 && part.starts_with('0')) {
                return Err(UpdateError::Version);
            }
            part.parse().map_err(|_| UpdateError::Version)
        };
        let version = Self(next()?, next()?, next()?);
        if parts.next().is_some() {
            return Err(UpdateError::Version);
        }
        Ok(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

#[derive(Clone, Debug)]
pub struct FeedItem {
    pub version: Version,
    pub os: Option<String>,
    pub url: String,
    pub length: u64,
    pub signature: [u8; 64],
    pub minimum_system: Option<String>,
    pub notes: Vec<(String, String)>,
    pub published: Option<String>,
}

#[derive(Deserialize)]
struct Rss {
    channel: Channel,
}

#[derive(Deserialize)]
struct Channel {
    #[serde(default)]
    item: Vec<Item>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    version: String,
    minimum_system_version: Option<String>,
    pub_date: Option<String>,
    #[serde(default)]
    description: Vec<Description>,
    enclosure: Enclosure,
}

#[derive(Deserialize)]
struct Description {
    #[serde(rename = "@xml:lang")]
    language: String,
    #[serde(rename = "$text")]
    text: String,
}

#[derive(Deserialize)]
struct Enclosure {
    #[serde(rename = "@os")]
    os: Option<String>,
    #[serde(rename = "@url")]
    url: String,
    #[serde(rename = "@length")]
    length: u64,
    #[serde(rename = "@edSignature")]
    signature: String,
}

pub fn parse_feed(xml: &[u8]) -> Result<Vec<FeedItem>, UpdateError> {
    let rss: Rss = quick_xml::de::from_reader(xml).map_err(|_| UpdateError::Feed)?;
    rss.channel
        .item
        .into_iter()
        .map(|item| {
            Ok(FeedItem {
                version: item.version.parse()?,
                os: item.enclosure.os,
                url: item.enclosure.url,
                length: item.enclosure.length,
                signature: decode_signature(&item.enclosure.signature)?,
                minimum_system: item.minimum_system_version,
                notes: item.description.into_iter().map(|d| (d.language, d.text)).collect(),
                published: item.pub_date,
            })
        })
        .collect()
}

fn system_version(s: &str) -> Option<Vec<u32>> {
    s.split('.').map(|part| part.parse().ok()).collect()
}

pub fn newest<'a>(items: &'a [FeedItem], current: &Version, system: &str, os: Option<&str>) -> Option<&'a FeedItem> {
    let system = system_version(system)?;
    items
        .iter()
        .filter(|item| {
            item.os.as_deref() == os
                && item.version > *current
                && item
                    .minimum_system
                    .as_deref()
                    .is_none_or(|min| system_version(min).is_some_and(|v| v <= system))
        })
        .max_by_key(|item| item.version)
}
