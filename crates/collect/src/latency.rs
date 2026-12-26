//! Wire types of the latency monitor. Delays are microseconds, limits for alerts percent and
//! milliseconds, times seconds. A point is an array in the order of its fields. It starts at
//! `at` and covers a minute in the fine layer and half an hour in the coarse one. Without a
//! received reply its last four fields are zero.
//!
//! A target has the ID 0 until the agent gives it one. The label is for a target that is none
//! of Rokan's hosts: the name of a host never leaves the computer.

use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::route::{RouteFault, RouteMethod};

pub const LATENCY_TARGETS: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LatencyTarget {
    pub id: u32,
    pub address: String,
    pub host: Option<String>,
    pub label: Option<String>,
    pub method: RouteMethod,
    pub alert_loss: Option<u8>,
    pub alert_delay: Option<u32>,
}

type Fields = (u64, u16, u16, u32, u32, u32, u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Fields", into = "Fields")]
pub struct LatencyPoint {
    pub at: u64,
    pub received: u16,
    pub lost: u16,
    pub min: u32,
    pub average: u32,
    pub max: u32,
    pub jitter: u32,
}

impl From<Fields> for LatencyPoint {
    fn from((at, received, lost, min, average, max, jitter): Fields) -> Self {
        Self {
            at,
            received,
            lost,
            min,
            average,
            max,
            jitter,
        }
    }
}

impl From<LatencyPoint> for Fields {
    fn from(p: LatencyPoint) -> Self {
        (p.at, p.received, p.lost, p.min, p.average, p.max, p.jitter)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LatencyRow {
    pub target: LatencyTarget,
    pub address: Option<IpAddr>,
    pub fault: Option<RouteFault>,
    pub last: Option<u32>,
    pub recent: Vec<LatencyPoint>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LatencyState {
    pub revision: u64,
    pub now: u64,
    pub rows: Vec<LatencyRow>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LatencyLayer {
    Fine,
    Coarse,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LatencyHistory {
    pub now: u64,
    pub epoch: u64,
    pub points: Vec<LatencyPoint>,
    pub more: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manage::{ManageError, ManageReply, ManageRequest};

    fn target() -> LatencyTarget {
        LatencyTarget {
            id: 3,
            address: "example.org".into(),
            host: None,
            label: Some("Example".into()),
            method: RouteMethod::Tcp { port: 443 },
            alert_loss: Some(10),
            alert_delay: None,
        }
    }

    const TARGET: &str = r#"{"id":3,"address":"example.org","host":null,"label":"Example","method":{"tcp":{"port":443}},"alert_loss":10,"alert_delay":null}"#;

    #[test]
    fn latency_requests_round_trip() {
        use ManageRequest::*;
        for (name, json, expected) in [
            ("manage.latency_list", r#"{"after":71}"#.to_owned(), LatencyList { after: 71 }),
            (
                "manage.latency_history",
                r#"{"id":3,"layer":"coarse","after":0}"#.to_owned(),
                LatencyHistory {
                    id: 3,
                    layer: LatencyLayer::Coarse,
                    after: 0,
                },
            ),
            (
                "manage.latency_set",
                format!(r#"{{"revision":7,"targets":[{TARGET}]}}"#),
                LatencySet {
                    revision: 7,
                    targets: vec![target()],
                },
            ),
        ] {
            let request = ManageRequest::decode(name, json.as_bytes()).unwrap();
            assert_eq!(request, expected);
            assert!(!request.follows());
            let encoded = request.encode().unwrap();
            assert_eq!((encoded.name(), encoded.body()), (name, json.as_bytes().to_vec()));
            let extra = json.replacen('{', r#"{"more":1,"#, 1);
            assert_eq!(ManageRequest::decode(name, extra.as_bytes()), Err(ManageError::Invalid), "{name}");
        }
        let extra = format!(r#"{{"revision":7,"targets":[{}]}}"#, TARGET.replacen('{', r#"{"name":"web","#, 1));
        assert_eq!(ManageRequest::decode("manage.latency_set", extra.as_bytes()), Err(ManageError::Invalid));
    }

    #[test]
    fn latency_replies_have_a_fixed_form() {
        let point = LatencyPoint {
            at: 1_765_000_020,
            received: 11,
            lost: 1,
            min: 9800,
            average: 10_500,
            max: 14_000,
            jitter: 700,
        };
        let state = LatencyState {
            revision: 7,
            now: 1_765_000_085,
            rows: vec![LatencyRow {
                target: target(),
                address: Some([192, 0, 2, 1].into()),
                fault: Some(RouteFault::Resolve),
                last: Some(10_100),
                recent: vec![point],
            }],
        };
        let json = format!(
            r#"{{"data":{{"revision":7,"now":1765000085,"rows":[{{"target":{TARGET},"address":"192.0.2.1","fault":"resolve","last":10100,"recent":[[1765000020,11,1,9800,10500,14000,700]]}}]}},"truncated":false}}"#
        );
        let reply = ManageReply::Data { data: state, truncated: false };
        assert_eq!(String::from_utf8(reply.encode().unwrap()).unwrap(), json);
        assert_eq!(ManageReply::decode(json.as_bytes()), Ok(reply));

        let history = LatencyHistory {
            now: 1_765_000_085,
            epoch: 5,
            points: vec![point],
            more: false,
        };
        let json = r#"{"now":1765000085,"epoch":5,"points":[[1765000020,11,1,9800,10500,14000,700]],"more":false}"#;
        assert_eq!(serde_json::to_string(&history).unwrap(), json);
        assert_eq!(serde_json::from_str::<LatencyHistory>(json).unwrap(), history);
    }
}
