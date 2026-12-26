#![allow(dead_code)]

use dirlite_lib::ldap::SessionPool;
use dirlite_lib::models::{ConnectionProfile, SecurityMode, ServerInfo};
use ldap3::{Ldap, LdapConnAsync};
use std::collections::HashSet;

pub const OPENLDAP_PORT: u16 = 20389;
pub const DS389_PORT: u16 = 21389;
pub const BASE_DN: &str = "dc=corp,dc=local";
pub const PEOPLE_DN: &str = "ou=People,dc=corp,dc=local";
pub const GROUPS_DN: &str = "ou=Groups,dc=corp,dc=local";
pub const JANE_DN: &str = "cn=Doe\\, Jane,ou=People,dc=corp,dc=local";
pub const JOHN_DN: &str = "cn=John Roe,ou=People,dc=corp,dc=local";
pub const OPENLDAP_ADMIN: &str = "cn=admin,dc=corp,dc=local";
pub const DS389_ADMIN: &str = "cn=Directory Manager";
pub const PASSWORD: &str = "admin";
pub const BULK_OU: &str = "ou=Bulk,dc=corp,dc=local";
pub const BULK_COUNT: usize = 10_000;

pub fn profile(id: &str, port: u16, bind_dn: &str, read_only: bool) -> ConnectionProfile {
    ConnectionProfile {
        id: id.into(),
        name: format!("IT {id}"),
        host: "127.0.0.1".into(),
        port,
        security: SecurityMode::Plain,
        trust_self_signed: false,
        custom_ca_pem: None,
        bind_dn: Some(bind_dn.into()),
        base_dn: None,
        page_size: 500,
        read_only,
    }
}

pub fn openldap_profile(id: &str, read_only: bool) -> ConnectionProfile {
    profile(id, OPENLDAP_PORT, OPENLDAP_ADMIN, read_only)
}

pub fn ds389_profile(id: &str, read_only: bool) -> ConnectionProfile {
    profile(id, DS389_PORT, DS389_ADMIN, read_only)
}

pub async fn connect(profile: ConnectionProfile) -> (SessionPool, ServerInfo) {
    let pool = SessionPool::new();
    let info = pool
        .connect(profile, Some(PASSWORD.into()))
        .await
        .expect("connect");
    (pool, info)
}

/// Raw admin connection used only for fixture setup (bypasses DirLite's guards on purpose).
pub async fn admin_ldap(port: u16, bind_dn: &str) -> Ldap {
    let (conn, mut ldap) = LdapConnAsync::new(&format!("ldap://127.0.0.1:{port}"))
        .await
        .expect("tcp connect");
    tokio::spawn(async move {
        let _ = conn.drive().await;
    });
    ldap.simple_bind(bind_dn, PASSWORD)
        .await
        .expect("bind sent")
        .success()
        .expect("bind ok");
    ldap
}

/// Adds an entry, accepting "already exists" (rc 68) so fixtures are idempotent.
pub async fn ensure_entry(ldap: &mut Ldap, dn: &str, attrs: Vec<(&str, Vec<&str>)>) {
    let attrs: Vec<(String, HashSet<String>)> = attrs
        .into_iter()
        .map(|(k, vs)| (k.to_string(), vs.into_iter().map(str::to_string).collect()))
        .collect();
    let res = ldap.add(dn, attrs).await.expect("add sent");
    assert!(res.rc == 0 || res.rc == 68, "add {dn} failed: {res}");
}

pub async fn ensure_389ds_tree() {
    let mut ldap = admin_ldap(DS389_PORT, DS389_ADMIN).await;
    ensure_entry(
        &mut ldap,
        BASE_DN,
        vec![("objectClass", vec!["top", "domain"]), ("dc", vec!["corp"])],
    )
    .await;
    ensure_entry(
        &mut ldap,
        PEOPLE_DN,
        vec![
            ("objectClass", vec!["top", "organizationalUnit"]),
            ("ou", vec!["People"]),
        ],
    )
    .await;
    ensure_entry(
        &mut ldap,
        JANE_DN,
        vec![
            (
                "objectClass",
                vec!["top", "person", "organizationalPerson", "inetOrgPerson"],
            ),
            ("cn", vec!["Doe, Jane"]),
            ("sn", vec!["Doe"]),
            ("uid", vec!["jdoe"]),
        ],
    )
    .await;
    let _ = ldap.unbind().await;
}

/// Seeds 10,000 entries under ou=Bulk on OpenLDAP (idempotent; 16 concurrent workers on one connection).
pub async fn ensure_bulk_entries() {
    let mut ldap = admin_ldap(OPENLDAP_PORT, OPENLDAP_ADMIN).await;
    ensure_entry(
        &mut ldap,
        BULK_OU,
        vec![
            ("objectClass", vec!["organizationalUnit"]),
            ("ou", vec!["Bulk"]),
        ],
    )
    .await;
    let mut tasks = Vec::new();
    for worker in 0..16usize {
        let mut handle = ldap.clone();
        tasks.push(tokio::spawn(async move {
            let mut i = worker;
            while i < BULK_COUNT {
                let cn = format!("user{i:05}");
                let dn = format!("cn={cn},{BULK_OU}");
                let attrs = vec![
                    (
                        "objectClass".to_string(),
                        HashSet::from(["inetOrgPerson".to_string()]),
                    ),
                    ("cn".to_string(), HashSet::from([cn.clone()])),
                    ("sn".to_string(), HashSet::from([cn])),
                ];
                let res = handle.add(&dn, attrs).await.expect("add sent");
                assert!(res.rc == 0 || res.rc == 68, "bulk add failed: {res}");
                i += 16;
            }
        }));
    }
    for task in tasks {
        task.await.expect("bulk worker");
    }
    let _ = ldap.unbind().await;
}
