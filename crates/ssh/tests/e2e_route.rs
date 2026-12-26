//! Jump chains against the OpenSSH containers; run through `scripts/e2e.sh`. The target container
//! is not published, so it can only be reached through the jump container's direct-tcpip.

mod common;

use std::sync::Arc;

use common::{Script, hop, route};
use rokan_ssh::auth::AuthKind;
use rokan_ssh::transport::{ConnectSpec, connect};
use rokan_ssh_testkit::E2eEnv;

const PASSWORD: &str = "rokan-test-pw";

fn env() -> E2eEnv {
    E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh")
}

fn jump_route(env: &E2eEnv) -> ConnectSpec {
    route(vec![
        hop(&env.host, env.port, "pw", vec![AuthKind::Password]),
        hop(&env.target_name, 22, "pw", vec![AuthKind::Password]),
    ])
}

fn script(env: &E2eEnv) -> Arc<Script> {
    Arc::new(Script {
        trusted: vec![env.host_key.clone(), env.target_host_key.clone()],
        password: Ok(Some(PASSWORD.to_owned())),
        ..Script::default()
    })
}

#[tokio::test]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_jump_hops_verified_in_order() {
    let env = env();
    let script = script(&env);
    let transport = connect(jump_route(&env), script.clone()).await.unwrap();
    assert!(!transport.is_closed());
    assert_eq!(script.log().passwords, 2);
    let verified = script
        .log()
        .verified
        .iter()
        .map(|(hop, key)| (*hop, key.key_data().clone()))
        .collect::<Vec<_>>();
    assert_eq!(verified, [(0, env.host_key.key_data().clone()), (1, env.target_host_key.key_data().clone())]);
}
