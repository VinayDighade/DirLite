mod common;

use common::*;
use dirlite_lib::ldif;
use dirlite_lib::models::{LdapAttribute, LdifAttr, RawValue};
use ldap3::Mod;
use std::collections::HashSet;

fn find<'a>(attrs: &'a [LdapAttribute], name: &str) -> &'a LdapAttribute {
    attrs
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(name))
        .unwrap_or_else(|| panic!("attribute {name} missing"))
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn entry_has_text_values_and_must_badges() {
    let (pool, _) = connect(openldap_profile("p2-entry", true)).await;
    let attrs = pool
        .get_entry("p2-entry", JANE_DN, false)
        .await
        .expect("entry");
    let cn = find(&attrs, "cn");
    assert_eq!(cn.values[0].raw, RawValue::Text("Doe, Jane".into()));
    assert!(cn.must_contain);
    assert!(find(&attrs, "sn").must_contain);
    let mail = find(&attrs, "mail");
    assert!(!mail.must_contain);
    assert!(!mail.is_readonly);
    assert!(attrs.iter().all(|a| !a.is_operational));
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn operational_attributes_are_readonly_and_decoded() {
    let (pool, _) = connect(openldap_profile("p2-op", true)).await;
    let attrs = pool.get_entry("p2-op", JANE_DN, true).await.expect("entry");
    let created = find(&attrs, "createTimestamp");
    assert!(created.is_operational);
    assert!(created.is_readonly);
    assert!(
        created.values[0]
            .decoded_hint
            .as_deref()
            .unwrap()
            .ends_with(" UTC")
    );
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn binary_jpeg_photo_roundtrips_without_corruption() {
    let photo: Vec<u8> = vec![
        0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x80, 0xFE,
    ];
    let mut admin = admin_ldap(OPENLDAP_PORT, OPENLDAP_ADMIN).await;
    admin
        .modify(
            JOHN_DN,
            vec![Mod::Replace(
                b"jpegPhoto".to_vec(),
                HashSet::from([photo.clone()]),
            )],
        )
        .await
        .expect("modify sent")
        .success()
        .expect("modify ok");

    let (pool, _) = connect(openldap_profile("p2-bin", true)).await;
    let attrs = pool
        .get_entry("p2-bin", JOHN_DN, false)
        .await
        .expect("entry");
    let jpeg = find(&attrs, "jpegPhoto");
    assert!(jpeg.is_binary);
    assert!(jpeg.is_readonly);
    assert_eq!(jpeg.values[0].raw, RawValue::Binary(photo));
    assert_eq!(
        jpeg.values[0].decoded_hint.as_deref(),
        Some("JPEG image (13 bytes)")
    );
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn live_entry_ldif_roundtrips() {
    let (pool, _) = connect(openldap_profile("p2-ldif", true)).await;
    let attrs = pool
        .get_entry("p2-ldif", JANE_DN, false)
        .await
        .expect("entry");
    let ldif_attrs: Vec<LdifAttr> = attrs
        .iter()
        .filter(|a| !a.is_operational)
        .map(|a| LdifAttr {
            name: a.name.clone(),
            values: a.values.iter().map(|v| v.raw.clone()).collect(),
        })
        .collect();
    let text = ldif::entry_to_ldif(JANE_DN, &ldif_attrs);
    match &ldif::parse(&text).expect("parse")[0] {
        ldif::LdifRecord::Content { dn, attrs } => {
            assert_eq!(dn, JANE_DN);
            assert_eq!(attrs.len(), ldif_attrs.len());
            for a in &ldif_attrs {
                assert!(attrs.contains(a), "missing {}", a.name);
            }
        }
        other => panic!("unexpected record {other:?}"),
    }
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn ds389_entry_must_badges() {
    ensure_389ds_tree().await;
    let (pool, _) = connect(ds389_profile("p2-389ds", true)).await;
    let attrs = pool
        .get_entry("p2-389ds", JANE_DN, false)
        .await
        .expect("entry");
    assert!(find(&attrs, "cn").must_contain);
    assert!(find(&attrs, "sn").must_contain);
}
