//! All management operations use a new streamlocal channel on the installed agent's SSH
//! line. Only the fixture creates external edits and appends to logs. The systemctl stub
//! records whether service actions run directly under the agent.

use super::{Env, TURN, WAIT, env};
use rokan_collect::manage::{
    CronBackup, CronSource, CronTable, JournalFilter, JournalPage, LogRange, ManageError, ManageReply, ManageRequest, Scope, Service, ServiceAction,
};
use serde::de::DeserializeOwned;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::timeout;

const UNIT: &str = "nginx.service";
const LOG: &str = "rokan-panel.log";
const FILE: &str = "/etc/cron.d/rokan-panel";

pub(super) fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, ManageError> {
    match ManageReply::decode(bytes).unwrap() {
        ManageReply::Data { data, truncated } => {
            assert!(!truncated);
            Ok(data)
        }
        ManageReply::Error(error) => Err(error),
    }
}

impl Env {
    pub(super) async fn request<T: DeserializeOwned>(&self, request: ManageRequest) -> Result<T, ManageError> {
        let bytes = timeout(WAIT, self.manager.manage(self.line(), request, None)).await.unwrap().unwrap();
        decode(&bytes)
    }

    async fn service_state(&self, expected: &str) {
        let services: Vec<Service> = self.request(ManageRequest::ServiceList { scope: Scope::System }).await.unwrap();
        let nginx = services.iter().find(|s| s.unit == UNIT).unwrap();
        assert_eq!(nginx.active, expected);
        assert_eq!(nginx.unit_file_state, "enabled");
    }

    async fn services(&self) {
        self.service_state("inactive").await;
        for (action, after) in [(ServiceAction::Start, "active"), (ServiceAction::Stop, "inactive")] {
            self.request::<()>(ManageRequest::ServiceAction {
                scope: Scope::System,
                unit: UNIT.into(),
                action,
            })
            .await
            .unwrap();
            self.service_state(after).await;
            assert_eq!(self.root("cat /run/rokan-panel-caller").trim(), "direct");
        }
    }

    async fn table(&self, source: CronSource) -> CronTable {
        self.request(ManageRequest::CronRead { source }).await.unwrap()
    }

    async fn save(&self, table: &CronTable, content: String) -> Result<(), ManageError> {
        self.request(ManageRequest::CronSave {
            source: table.source.clone(),
            digest: table.digest.clone(),
            content,
        })
        .await
    }

    async fn crontab_round_trip(&self, source: CronSource) {
        self.docker(self.user, "crontab -", b"# fixture\n");
        let initial = self.table(source.clone()).await;
        assert_eq!(initial.content, self.crontab());
        let updated = format!("{}17 3 * * * true\n", initial.content);
        self.save(&initial, updated.clone()).await.unwrap();
        assert_eq!(self.crontab(), updated);
        let saved = self.table(source.clone()).await;
        assert_eq!(saved.content, updated);
        assert!(saved.entries.iter().any(|e| e.expression == "17 3 * * *" && e.command == "true"));
        let backups: Vec<CronBackup> = self.request(ManageRequest::CronBackups { source: source.clone() }).await.unwrap();
        assert_eq!(backups.len(), 1);
        assert_eq!((backups[0].added, backups[0].removed), (1, 0));
        self.request::<()>(ManageRequest::CronRollback {
            source: source.clone(),
            backup: backups[0].id.clone(),
        })
        .await
        .unwrap();
        assert_eq!(self.crontab(), initial.content);
        let current = self.table(source).await;
        let external = format!("{}# external edit\n", current.content);
        self.docker(self.user, "crontab -", external.as_bytes());
        assert_eq!(self.save(&current, updated).await, Err(ManageError::Conflict));
        assert_eq!(self.crontab(), external);
    }

    async fn system_table(&self) {
        let source = CronSource::File("rokan-panel".into());
        let old = self.table(source.clone()).await;
        assert_eq!(old.entries[0].user.as_deref(), Some("root"));
        let stat = || self.root(&format!("stat -c '%i %u:%g %a' {FILE}"));
        let before = stat();
        let content = "13 4 * * * root true\n".to_owned();
        self.save(&old, content.clone()).await.unwrap();
        assert_eq!(self.table(source).await.content, content);
        let after = stat();
        assert_ne!(before, after);
        assert_eq!(before.split_once(' ').unwrap().1, after.split_once(' ').unwrap().1);
    }

    async fn privileged_logs(&self) {
        let path = "rokan-panel-private.log".to_owned();
        let running = || {
            !self
                .root(
                    r#"for dir in /proc/[0-9]*; do
            if [ "$(cat "$dir/comm" 2>/dev/null)" = tail ] && grep -aq rokan-panel-private.log "$dir/cmdline"; then echo running; fi
        done; true"#,
                )
                .is_empty()
        };
        let read: LogRange = self
            .request(ManageRequest::LogRead {
                path: path.clone(),
                offset: Some(0),
                length: 262144,
            })
            .await
            .unwrap();
        assert_eq!(read.bytes.len(), 262144);
        assert!(!running());
        self.follow_log(path, read, None).await;
        assert!(!running());
    }

    async fn logs(&self) {
        let filter = JournalFilter {
            scope: Scope::System,
            unit: Some(UNIT.into()),
            priority: Some(4),
            keyword: Some("upstream".into()),
            since: None,
            until: None,
        };
        let page: JournalPage = self.request(ManageRequest::JournalQuery { filter, cursor: None }).await.unwrap();
        assert_eq!(page.entries.len(), 2);
        assert_eq!(page.entries[0].message, "upstream timed out");
        assert_eq!(page.entries[1].priority, Some(4));
        let request = ManageRequest::LogRead {
            path: LOG.into(),
            offset: Some(0),
            length: 64,
        };
        let first: LogRange = self.request(request).await.unwrap();
        assert_eq!(first.bytes, b"initial\n");
        self.follow_log(LOG.into(), first, Some(8)).await;
    }

    async fn follow_log(&self, path: String, first: LogRange, offset: Option<u64>) {
        let append = format!("echo appended >> /var/log/{path}");
        let (tx, mut rx) = mpsc::channel(2);
        let manager = self.manager.clone();
        let line = self.line();
        let job = tokio::spawn(async move {
            manager
                .manage(
                    line,
                    ManageRequest::LogFollow {
                        path,
                        offset,
                        identity: Some(first.identity),
                    },
                    Some(tx),
                )
                .await
        });
        let next = timeout(Duration::from_secs(15), async {
            loop {
                if let Ok(chunk) = timeout(Duration::from_millis(250), rx.recv()).await {
                    return decode::<LogRange>(&chunk.expect("follow closed before append")).unwrap();
                }
                self.root(&append);
            }
        })
        .await
        .unwrap();
        assert!(next.offset >= first.bytes.len() as u64);
        assert!(next.bytes.starts_with(b"appended\n"));
        drop(rx);
        timeout(Duration::from_secs(5), job).await.unwrap().unwrap().unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh --run e2e_panel"]
async fn e2e_panel() {
    let _turn = TURN.lock().await;
    for user in ["panel", "panelsudo", "root"] {
        let env = env(user, false);
        let _terminal = env.terminal(1).await;
        env.services().await;
        env.system_table().await;
        if user == "panel" {
            env.crontab_round_trip(CronSource::User).await;
            env.logs().await;
        } else if user == "panelsudo" {
            env.privileged_logs().await;
        } else if user == "root" {
            env.crontab_round_trip(CronSource::Root).await;
        }
    }
}

#[path = "panel2.rs"]
mod panel2;
