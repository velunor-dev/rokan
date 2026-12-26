//! A dropped run gives its place back about a tenth of a second later. A new
//! one that finds no place until then tries again.
use super::{TURN, WAIT, env, panel::decode};
use rokan_collect::{
    manage::ManageRequest,
    route::{RouteMethod, RouteRequest, RouteUpdate},
};
use rokan_core::ssh::ManageFault;
use std::time::Duration;
use tokio::{
    sync::mpsc,
    time::{sleep, timeout},
};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh --run e2e_route"]
async fn e2e_route() {
    let _turn = TURN.lock().await;
    let env = env("agent", false);
    let _terminal = env.terminal(1).await;
    let target = env.root("hostname -I").split_whitespace().next().unwrap().to_owned();
    let icmp = RouteMethod::Icmp;
    for methods in [&[icmp, RouteMethod::Tcp { port: 1 }][..], &[icmp; 4]] {
        let mut runs = Vec::new();
        for &method in methods {
            let route = RouteRequest {
                target: target.clone(),
                method,
                family: None,
            };
            let start = || {
                let manager = env.manager.clone();
                let line = env.line();
                let request = ManageRequest::RouteTest { route: route.clone() };
                let (tx, rx) = mpsc::channel(4);
                (rx, tokio::spawn(async move { manager.manage(line, request, Some(tx)).await }))
            };
            let run = timeout(WAIT, async {
                let (mut rx, mut job) = start();
                loop {
                    let Some(frame) = rx.recv().await else {
                        assert_eq!(job.await.unwrap(), Err(ManageFault::Busy));
                        sleep(Duration::from_millis(50)).await;
                        (rx, job) = start();
                        continue;
                    };
                    let RouteUpdate::Report(report) = decode(&frame).unwrap() else {
                        panic!("route failed")
                    };
                    if report.end.arrived() {
                        assert_eq!(report.hops.len(), 1);
                        assert_eq!(report.hops[0].addresses[0].0, report.target);
                        break (rx, job);
                    }
                }
            })
            .await
            .unwrap();
            runs.push(run);
        }
        for (rx, job) in runs {
            drop(rx);
            timeout(WAIT, job).await.unwrap().unwrap().unwrap();
        }
    }
}
