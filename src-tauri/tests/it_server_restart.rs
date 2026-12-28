mod common;

use common::*;
use dirlite_lib::ldap::SessionPool;
use std::net::TcpListener;
use std::process::Command;
use std::time::Duration;
use uuid::Uuid;

struct TestContainer(String);

impl TestContainer {
    fn docker(args: &[&str]) -> String {
        let result = Command::new("docker")
            .args(args)
            .output()
            .expect("docker executable");
        assert!(
            result.status.success(),
            "docker {args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout)
            .expect("docker output")
            .trim()
            .to_owned()
    }

    fn start() -> (Self, u16) {
        // Keep the published port stable across Docker Desktop restarts.
        let listener = TcpListener::bind("127.0.0.1:0").expect("reserve local port");
        let port = listener.local_addr().unwrap().port();
        let mapping = format!("127.0.0.1:{port}:389");
        drop(listener);
        let name = format!("dirlite-restart-{}", Uuid::new_v4());
        let id = Self::docker(&[
            "run",
            "-d",
            "--name",
            &name,
            "-p",
            &mapping,
            "-e",
            "LDAP_ORGANISATION=DirLite Restart Test",
            "-e",
            "LDAP_DOMAIN=corp.local",
            "-e",
            "LDAP_ADMIN_PASSWORD=admin",
            "osixia/openldap:1.5.0",
            "--copy-service",
        ]);
        assert_eq!(id.len(), 64, "unexpected container ID");
        (Self(id), port)
    }
}

impl Drop for TestContainer {
    fn drop(&mut self) {
        let _ = Command::new("docker").args(["rm", "-f", &self.0]).output();
    }
}

async fn wait_for_directory(container: &TestContainer, port: u16) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(45);
    loop {
        let probe = SessionPool::new();
        let profile = profile("restart-probe", port, OPENLDAP_ADMIN, true);
        let last_error = match tokio::time::timeout(
            Duration::from_secs(5),
            probe.connect(profile, Some(PASSWORD.into())),
        )
        .await
        {
            Ok(Ok(_)) => {
                probe.disconnect("restart-probe").await;
                return;
            }
            Ok(Err(error)) => format!("{error:?}"),
            Err(error) => error.to_string(),
        };
        if tokio::time::Instant::now() >= deadline {
            let logs = TestContainer::docker(&["logs", "--tail", "50", &container.0]);
            panic!("directory did not become ready on port {port}: {last_error}\n{logs}");
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

#[tokio::test]
#[ignore = "requires Docker and the OpenLDAP image"]
async fn browsing_recovers_after_server_restart() {
    let (container, port) = TestContainer::start();
    wait_for_directory(&container, port).await;
    let pool = SessionPool::new();
    let id = "restart-session";
    pool.connect(
        profile(id, port, OPENLDAP_ADMIN, true),
        Some(PASSWORD.into()),
    )
    .await
    .unwrap();
    let generation = pool.get_session(id).unwrap().generation;
    pool.fetch_children(id, BASE_DN, None).await.unwrap();

    TestContainer::docker(&["restart", &container.0]);
    wait_for_directory(&container, port).await;
    pool.fetch_children(id, BASE_DN, None)
        .await
        .expect("browse after restart");
    assert!(pool.get_session(id).unwrap().generation > generation);
    pool.disconnect(id).await;
}
