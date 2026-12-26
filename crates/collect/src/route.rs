use serde::{Deserialize, Serialize};
use std::net::IpAddr;

pub const FARTHEST: u8 = 30;
/// The most addresses that a report names for one hop.
pub const HOP_ADDRESSES: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum RouteMethod {
    Icmp,
    Tcp { port: u16 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IpFamily {
    V4,
    V6,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteRequest {
    pub target: String,
    pub method: RouteMethod,
    pub family: Option<IpFamily>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteEnd {
    Searching,
    Reached,
    Refused,
    Blocked,
    Silent,
}

impl RouteEnd {
    pub fn arrived(self) -> bool {
        matches!(self, Self::Reached | Self::Refused)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteHop {
    pub ttl: u8,
    pub addresses: Vec<(IpAddr, u32)>,
    pub received: u32,
    pub lost: u32,
    pub last: Option<u32>,
    pub average: Option<u32>,
    pub min: Option<u32>,
    pub max: Option<u32>,
    pub jitter: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteReport {
    pub target: IpAddr,
    pub end: RouteEnd,
    pub hops: Vec<RouteHop>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteFault {
    Resolve,
    Address,
    Network,
    Denied,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteUpdate {
    Report(RouteReport),
    Failed(RouteFault),
}
