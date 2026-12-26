mod common;

use common::*;
use dirlite_lib::models::ConnectionProfile;

async fn both_servers() -> Vec<(String, ConnectionProfile)> {
    ensure_389ds_tree().await;
    vec![
        (
            "p3-openldap".to_string(),
            openldap_profile("p3-openldap", true),
        ),
        ("p3-389ds".to_string(), ds389_profile("p3-389ds", true)),
    ]
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn inet_org_person_must_and_may_resolve_on_both_servers() {
    for (id, profile) in both_servers().await {
        let (pool, _) = connect(profile).await;
        let schema = pool.schema(&id).expect("schema");
        let resolved = schema.resolve_effective_attributes(&["inetOrgPerson".to_string()]);
        let must: Vec<String> = resolved
            .must_attributes
            .iter()
            .map(|a| a.to_ascii_lowercase())
            .collect();
        assert!(
            must.iter().any(|a| a == "cn" || a == "commonname"),
            "{id}: {must:?}"
        );
        assert!(
            must.iter().any(|a| a == "sn" || a == "surname"),
            "{id}: {must:?}"
        );
        assert!(must.iter().any(|a| a == "objectclass"), "{id}: {must:?}");
        assert!(
            resolved
                .may_attributes
                .iter()
                .any(|a| a.eq_ignore_ascii_case("mail")),
            "{id}: mail must be MAY"
        );
    }
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn operational_attributes_are_readonly_in_schema() {
    for (id, profile) in both_servers().await {
        let (pool, _) = connect(profile).await;
        let schema = pool.schema(&id).expect("schema");
        assert!(schema.is_attribute_readonly("createTimestamp"), "{id}");
        assert!(schema.is_attribute_readonly("modifyTimestamp"), "{id}");
        assert!(!schema.is_attribute_readonly("mail"), "{id}");
    }
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn jpeg_photo_has_binary_syntax() {
    for (id, profile) in both_servers().await {
        let (pool, _) = connect(profile).await;
        let schema = pool.schema(&id).expect("schema");
        assert!(schema.is_binary_syntax("jpegPhoto"), "{id}");
        assert!(!schema.is_binary_syntax("cn"), "{id}");
    }
}

#[tokio::test]
#[ignore = "requires docker compose test lab"]
async fn schema_lists_and_refresh_are_stable() {
    let (pool, _) = connect(openldap_profile("p3-refresh", true)).await;
    let before = pool.schema("p3-refresh").unwrap().object_class_list().len();
    assert!(before > 20, "only {before} object classes parsed");
    pool.refresh_schema("p3-refresh").await.expect("refresh");
    assert_eq!(
        pool.schema("p3-refresh").unwrap().object_class_list().len(),
        before
    );
}
