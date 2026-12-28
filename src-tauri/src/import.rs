//! Pure dry-run planner for LDIF imports and undo-record construction (no network, no storage).

use crate::ldap::{extract_first_rdn, normalize_dn, parent_dn, split_rdn_components};
use crate::ldif::{self, LdifRecord};
use crate::models::{AttrMod, AttrModOp, ChangeKind, LdifAttr, PlannedChange, RawValue};
use std::collections::{HashMap, HashSet};

/// Returns `true` if `s` contains a `,` not preceded by an odd number of `\`.
pub(crate) fn has_unescaped_comma(s: &str) -> bool {
    let mut escaped = false;
    for ch in s.chars() {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == ',' {
            return true;
        }
    }
    false
}

/// Non-operational attributes of an entry as it exists on the server.
pub type Snapshot = Vec<LdifAttr>;

#[derive(Debug, Clone)]
pub struct PlannedRecord {
    pub view: PlannedChange,
    pub record: LdifRecord,
}

pub fn kind_of(record: &LdifRecord) -> ChangeKind {
    match record {
        LdifRecord::Content { .. } | LdifRecord::Add { .. } => ChangeKind::Add,
        LdifRecord::Delete { .. } => ChangeKind::Delete,
        LdifRecord::Modify { .. } => ChangeKind::Modify,
        LdifRecord::ModDn { .. } => ChangeKind::ModDn,
    }
}

/// DN after a ModifyDN: new RDN + (new superior, or the current parent).
pub fn moddn_target(dn: &str, new_rdn: &str, new_superior: Option<&str>) -> String {
    match new_superior.map(str::to_string).or_else(|| parent_dn(dn)) {
        Some(parent) => format!("{new_rdn},{parent}"),
        None => new_rdn.to_string(),
    }
}

/// Every DN whose current state the planner needs: record DNs and ModifyDN targets (deduplicated).
pub fn referenced_dns(records: &[LdifRecord]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut push = |dn: &str| {
        if seen.insert(normalize_dn(dn)) {
            out.push(dn.to_string());
        }
    };
    for record in records {
        push(record.dn());
        if let LdifRecord::ModDn {
            dn,
            new_rdn,
            new_superior,
            ..
        } = record
        {
            push(&moddn_target(dn, new_rdn, new_superior.as_deref()));
        }
    }
    out
}

pub fn find_attr<'a>(attrs: &'a [LdifAttr], name: &str) -> Option<&'a LdifAttr> {
    attrs.iter().find(|a| a.name.eq_ignore_ascii_case(name))
}

/// Applies modifications to a snapshot in memory (byte-exact value comparison).
pub fn apply_mods(before: &[LdifAttr], mods: &[AttrMod]) -> Snapshot {
    let mut out = before.to_vec();
    for m in mods {
        let pos = out
            .iter()
            .position(|a| a.name.eq_ignore_ascii_case(&m.name));
        match m.op {
            AttrModOp::Add => match pos {
                Some(i) => {
                    for v in &m.values {
                        if !out[i].values.contains(v) {
                            out[i].values.push(v.clone());
                        }
                    }
                }
                None => out.push(LdifAttr {
                    name: m.name.clone(),
                    values: m.values.clone(),
                }),
            },
            AttrModOp::Delete => {
                if let Some(i) = pos {
                    if m.values.is_empty() {
                        out.remove(i);
                    } else {
                        out[i].values.retain(|v| !m.values.contains(v));
                        if out[i].values.is_empty() {
                            out.remove(i);
                        }
                    }
                }
            }
            AttrModOp::Replace => {
                if let Some(i) = pos {
                    out.remove(i);
                }
                if !m.values.is_empty() {
                    out.push(LdifAttr {
                        name: m.name.clone(),
                        values: m.values.clone(),
                    });
                }
            }
        }
    }
    out
}

/// `replace` of every touched attribute with its previous values (empty `replace` removes it).
fn inverse_mods(before: &[LdifAttr], mods: &[AttrMod]) -> Vec<AttrMod> {
    let mut touched: Vec<&str> = Vec::new();
    for m in mods {
        if !touched.iter().any(|t| t.eq_ignore_ascii_case(&m.name)) {
            touched.push(&m.name);
        }
    }
    touched
        .into_iter()
        .map(|name| AttrMod {
            op: AttrModOp::Replace,
            name: name.to_string(),
            values: find_attr(before, name)
                .map(|a| a.values.clone())
                .unwrap_or_default(),
        })
        .collect()
}

fn has_rdn_values(attrs: &[LdifAttr], rdn: &str) -> bool {
    split_rdn_components(rdn).iter().all(|(attr, value)| {
        find_attr(attrs, attr).is_some_and(|a| {
            a.values
                .iter()
                .any(|v| matches!(v, RawValue::Text(t) if t.eq_ignore_ascii_case(value)))
        })
    })
}

/// Inverse record restoring the pre-change state; `before` is the snapshot taken just before applying.
pub fn undo_for(record: &LdifRecord, before: Option<&[LdifAttr]>) -> Option<LdifRecord> {
    match record {
        LdifRecord::Content { dn, .. } | LdifRecord::Add { dn, .. } => {
            Some(LdifRecord::Delete { dn: dn.clone() })
        }
        LdifRecord::Delete { dn } => before.map(|attrs| LdifRecord::Add {
            dn: dn.clone(),
            attrs: attrs.to_vec(),
        }),
        LdifRecord::Modify { dn, mods } => before.map(|attrs| LdifRecord::Modify {
            dn: dn.clone(),
            mods: inverse_mods(attrs, mods),
        }),
        LdifRecord::ModDn {
            dn,
            new_rdn,
            new_superior,
            ..
        } => Some(LdifRecord::ModDn {
            dn: moddn_target(dn, new_rdn, new_superior.as_deref()),
            new_rdn: extract_first_rdn(dn),
            // Keep the new RDN value on undo if the entry already carried it before the rename.
            delete_old_rdn: !before.is_some_and(|attrs| has_rdn_values(attrs, new_rdn)),
            new_superior: if new_superior.is_some() {
                parent_dn(dn)
            } else {
                None
            },
        }),
    }
}

fn preview_value(value: &RawValue) -> String {
    match value {
        RawValue::Text(t) => t.chars().take(60).collect(),
        RawValue::Binary(b) => format!("<{} bytes>", b.len()),
    }
}

fn modify_conflict(
    current: &[LdifAttr],
    mods: &[AttrMod],
    is_protected: &dyn Fn(&str) -> bool,
) -> Option<String> {
    let mut working = current.to_vec();
    for m in mods {
        if is_protected(&m.name) {
            return Some(format!(
                "Protected attribute '{}' cannot be modified",
                m.name
            ));
        }
        let existing = find_attr(&working, &m.name);
        match m.op {
            AttrModOp::Add => {
                if let Some(v) = m
                    .values
                    .iter()
                    .find(|v| existing.is_some_and(|a| a.values.contains(v)))
                {
                    return Some(format!(
                        "Value already exists in '{}': {}",
                        m.name,
                        preview_value(v)
                    ));
                }
            }
            AttrModOp::Delete => {
                let Some(attr) = existing else {
                    return Some(format!("Attribute '{}' is not present", m.name));
                };
                if let Some(v) = m.values.iter().find(|v| !attr.values.contains(v)) {
                    return Some(format!(
                        "Value not present in '{}': {}",
                        m.name,
                        preview_value(v)
                    ));
                }
            }
            AttrModOp::Replace => {}
        }
        working = apply_mods(&working, std::slice::from_ref(m));
    }
    None
}

/// Snapshot after a ModifyDN: old RDN values removed (if requested) and new RDN values added.
fn rename_snapshot(
    current: &[LdifAttr],
    old_rdn: &str,
    new_rdn: &str,
    delete_old: bool,
) -> Snapshot {
    let mut next = current.to_vec();
    if delete_old {
        let removals: Vec<AttrMod> = split_rdn_components(old_rdn)
            .into_iter()
            .map(|(name, value)| AttrMod {
                op: AttrModOp::Delete,
                name,
                values: vec![RawValue::Text(value)],
            })
            .collect();
        next = apply_mods(&next, &removals);
    }
    for (name, value) in split_rdn_components(new_rdn) {
        let v = RawValue::Text(value);
        let pos = next.iter().position(|a| a.name.eq_ignore_ascii_case(&name));
        match pos {
            Some(i) => {
                if !next[i].values.contains(&v) {
                    next[i].values.push(v);
                }
            }
            None => next.push(LdifAttr {
                name,
                values: vec![v],
            }),
        }
    }
    next
}

/// Plans records in order against `existing` (keyed by `normalize_dn`; `None` = does not exist).
pub fn plan(
    records: Vec<LdifRecord>,
    existing: &HashMap<String, Option<Snapshot>>,
    is_protected: &dyn Fn(&str) -> bool,
) -> Vec<PlannedRecord> {
    let mut state: HashMap<String, Option<Snapshot>> = existing.clone();
    records
        .into_iter()
        .enumerate()
        .map(|(index, record)| {
            let dn = record.dn().to_string();
            let key = normalize_dn(&dn);
            let before = state.get(&key).cloned().flatten();
            let mut conflict = None;
            let mut after: Option<Snapshot> = None;
            let mut after_dn = dn.clone();

            match &record {
                LdifRecord::Content { attrs, .. } | LdifRecord::Add { attrs, .. } => {
                    if before.is_some() {
                        conflict = Some("Entry already exists".to_string());
                    } else if let Some(bad) = attrs.iter().find(|a| is_protected(&a.name)) {
                        conflict =
                            Some(format!("Protected attribute '{}' cannot be set", bad.name));
                    }
                    after = Some(attrs.clone());
                    if conflict.is_none() {
                        state.insert(key.clone(), after.clone());
                    }
                }
                LdifRecord::Delete { .. } => {
                    if before.is_none() {
                        conflict = Some("Entry does not exist".to_string());
                    } else {
                        state.insert(key.clone(), None);
                    }
                }
                LdifRecord::Modify { mods, .. } => match &before {
                    None => conflict = Some("Entry does not exist".to_string()),
                    Some(current) => {
                        conflict = modify_conflict(current, mods, is_protected);
                        let next = apply_mods(current, mods);
                        if conflict.is_none() {
                            state.insert(key.clone(), Some(next.clone()));
                        }
                        after = Some(next);
                    }
                },
                LdifRecord::ModDn {
                    new_rdn,
                    delete_old_rdn,
                    new_superior,
                    ..
                } => {
                    let target = moddn_target(&dn, new_rdn, new_superior.as_deref());
                    let target_key = normalize_dn(&target);
                    after_dn = target.clone();
                    let trimmed_rdn = new_rdn.trim();
                    let rdn_parts = split_rdn_components(trimmed_rdn);
                    let rdn_valid = !trimmed_rdn.is_empty()
                        && !has_unescaped_comma(trimmed_rdn)
                        && !rdn_parts.is_empty()
                        && rdn_parts
                            .iter()
                            .all(|(attr, val)| !attr.is_empty() && !val.is_empty());
                    let old_rdn = extract_first_rdn(&dn);
                    let old_rdn_parts = if *delete_old_rdn {
                        split_rdn_components(&old_rdn)
                    } else {
                        Vec::new()
                    };
                    let protected_rdn_attr = rdn_parts
                        .iter()
                        .chain(old_rdn_parts.iter())
                        .find(|(attr, _)| is_protected(attr))
                        .map(|(attr, _)| attr.clone());
                    if !rdn_valid {
                        conflict = Some(format!("Invalid new RDN '{new_rdn}'"));
                    } else if let Some(attr) = protected_rdn_attr {
                        conflict = Some(format!("Attribute '{attr}' is operational or read-only"));
                    } else {
                        match &before {
                            None => conflict = Some("Entry does not exist".to_string()),
                            Some(_)
                                if target_key != key
                                    && state.get(&target_key).cloned().flatten().is_some() =>
                            {
                                conflict = Some(format!("Target DN already exists: {target}"));
                            }
                            Some(current) => {
                                let next =
                                    rename_snapshot(current, &old_rdn, new_rdn, *delete_old_rdn);
                                state.insert(key.clone(), None);
                                state.insert(target_key, Some(next.clone()));
                                after = Some(next);
                            }
                        }
                    }
                }
            }

            let view = PlannedChange {
                index,
                dn: dn.clone(),
                kind: kind_of(&record),
                change_ldif: ldif::record_to_ldif(&record),
                before_ldif: before.as_ref().map(|b| ldif::entry_to_ldif(&dn, b)),
                after_ldif: after.as_ref().map(|a| ldif::entry_to_ldif(&after_dn, a)),
                conflict,
            };
            PlannedRecord { view, record }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> RawValue {
        RawValue::Text(s.to_string())
    }

    fn attr(name: &str, values: &[&str]) -> LdifAttr {
        LdifAttr {
            name: name.to_string(),
            values: values.iter().map(|v| text(v)).collect(),
        }
    }

    fn normalized(mut snapshot: Snapshot) -> Vec<(String, Vec<String>)> {
        snapshot.sort_by_key(|a| a.name.to_ascii_lowercase());
        snapshot
            .into_iter()
            .map(|a| {
                let mut values: Vec<String> = a
                    .values
                    .iter()
                    .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned())
                    .collect();
                values.sort();
                (a.name.to_ascii_lowercase(), values)
            })
            .collect()
    }

    #[test]
    fn apply_mods_semantics() {
        let before = vec![
            attr("cn", &["A"]),
            attr("mail", &["a@x", "b@x"]),
            attr("description", &["d"]),
        ];
        let after = apply_mods(
            &before,
            &[
                AttrMod {
                    op: AttrModOp::Add,
                    name: "mail".into(),
                    values: vec![text("c@x"), text("a@x")],
                },
                AttrMod {
                    op: AttrModOp::Delete,
                    name: "MAIL".into(),
                    values: vec![text("b@x")],
                },
                AttrMod {
                    op: AttrModOp::Delete,
                    name: "description".into(),
                    values: vec![],
                },
                AttrMod {
                    op: AttrModOp::Replace,
                    name: "telephoneNumber".into(),
                    values: vec![text("1")],
                },
                AttrMod {
                    op: AttrModOp::Replace,
                    name: "cn".into(),
                    values: vec![],
                },
            ],
        );
        assert_eq!(
            normalized(after),
            vec![
                (
                    "mail".to_string(),
                    vec!["a@x".to_string(), "c@x".to_string()]
                ),
                ("telephonenumber".to_string(), vec!["1".to_string()]),
            ]
        );
    }

    #[test]
    fn inverse_restores_original_state() {
        let before = vec![attr("cn", &["A"]), attr("mail", &["a@x"])];
        let mods = vec![
            AttrMod {
                op: AttrModOp::Replace,
                name: "mail".into(),
                values: vec![text("z@x")],
            },
            AttrMod {
                op: AttrModOp::Add,
                name: "description".into(),
                values: vec![text("new")],
            },
            AttrMod {
                op: AttrModOp::Delete,
                name: "mail".into(),
                values: vec![],
            },
        ];
        let changed = apply_mods(&before, &mods);
        let Some(LdifRecord::Modify { mods: inverse, .. }) = undo_for(
            &LdifRecord::Modify {
                dn: "cn=A".into(),
                mods,
            },
            Some(&before),
        ) else {
            panic!("expected a modify undo record");
        };
        assert_eq!(
            normalized(apply_mods(&changed, &inverse)),
            normalized(before)
        );
    }

    #[test]
    fn undo_records_for_each_kind() {
        assert_eq!(
            undo_for(
                &LdifRecord::Add {
                    dn: "cn=A,dc=x".into(),
                    attrs: vec![attr("cn", &["A"])]
                },
                None
            ),
            Some(LdifRecord::Delete {
                dn: "cn=A,dc=x".into()
            })
        );
        let snapshot = vec![attr("objectClass", &["person"]), attr("cn", &["B"])];
        assert_eq!(
            undo_for(
                &LdifRecord::Delete {
                    dn: "cn=B,dc=x".into()
                },
                Some(&snapshot)
            ),
            Some(LdifRecord::Add {
                dn: "cn=B,dc=x".into(),
                attrs: snapshot.clone()
            })
        );
        assert_eq!(
            undo_for(
                &LdifRecord::Delete {
                    dn: "cn=B,dc=x".into()
                },
                None
            ),
            None
        );
        assert_eq!(
            undo_for(
                &LdifRecord::ModDn {
                    dn: "cn=E,ou=X,dc=corp".into(),
                    new_rdn: "cn=E2".into(),
                    delete_old_rdn: true,
                    new_superior: Some("ou=Y,dc=corp".into()),
                },
                Some(&[attr("cn", &["E"])]),
            ),
            Some(LdifRecord::ModDn {
                dn: "cn=E2,ou=Y,dc=corp".into(),
                new_rdn: "cn=E".into(),
                delete_old_rdn: true,
                new_superior: Some("ou=X,dc=corp".into()),
            })
        );
    }

    #[test]
    fn plan_simulates_order_and_detects_conflicts() {
        let mut existing = HashMap::new();
        existing.insert(
            normalize_dn("cn=A,dc=x"),
            Some(vec![attr("cn", &["A"]), attr("mail", &["a@x"])]),
        );
        existing.insert(normalize_dn("cn=B,dc=x"), None);
        existing.insert(normalize_dn("cn=C,dc=x"), None);
        existing.insert(normalize_dn("cn=A2,dc=x"), None);
        let protected = |name: &str| name.eq_ignore_ascii_case("createTimestamp");
        let records = vec![
            LdifRecord::Add {
                dn: "cn=B,dc=x".into(),
                attrs: vec![
                    attr("objectClass", &["person"]),
                    attr("cn", &["B"]),
                    attr("sn", &["B"]),
                ],
            },
            LdifRecord::Modify {
                dn: "CN=B,DC=X".into(),
                mods: vec![AttrMod {
                    op: AttrModOp::Add,
                    name: "mail".into(),
                    values: vec![text("b@x")],
                }],
            },
            LdifRecord::Add {
                dn: "cn=A,dc=x".into(),
                attrs: vec![attr("cn", &["A"])],
            },
            LdifRecord::Delete {
                dn: "cn=C,dc=x".into(),
            },
            LdifRecord::Modify {
                dn: "cn=A,dc=x".into(),
                mods: vec![AttrMod {
                    op: AttrModOp::Replace,
                    name: "createTimestamp".into(),
                    values: vec![text("1")],
                }],
            },
            LdifRecord::Modify {
                dn: "cn=A,dc=x".into(),
                mods: vec![AttrMod {
                    op: AttrModOp::Add,
                    name: "mail".into(),
                    values: vec![text("a@x")],
                }],
            },
            LdifRecord::ModDn {
                dn: "cn=A,dc=x".into(),
                new_rdn: "cn=A2".into(),
                delete_old_rdn: true,
                new_superior: None,
            },
            LdifRecord::Add {
                dn: "cn=A2,dc=x".into(),
                attrs: vec![attr("cn", &["A2"])],
            },
        ];
        let planned = plan(records, &existing, &protected);
        let conflicts: Vec<Option<&str>> =
            planned.iter().map(|p| p.view.conflict.as_deref()).collect();
        assert_eq!(conflicts[0], None);
        assert_eq!(
            conflicts[1], None,
            "modify after add in the same file must succeed"
        );
        assert_eq!(conflicts[2], Some("Entry already exists"));
        assert_eq!(conflicts[3], Some("Entry does not exist"));
        assert!(conflicts[4].unwrap().contains("Protected attribute"));
        assert!(conflicts[5].unwrap().contains("Value already exists"));
        assert_eq!(conflicts[6], None);
        assert_eq!(
            conflicts[7],
            Some("Entry already exists"),
            "rename target now exists"
        );
        assert!(
            planned[6]
                .view
                .after_ldif
                .as_deref()
                .unwrap()
                .starts_with("dn: cn=A2,dc=x\n")
        );
        assert!(
            planned[1]
                .view
                .after_ldif
                .as_deref()
                .unwrap()
                .contains("mail: b@x")
        );
    }

    #[test]
    fn referenced_dns_include_moddn_targets_once() {
        let records = vec![
            LdifRecord::Delete {
                dn: "cn=A,dc=x".into(),
            },
            LdifRecord::Delete {
                dn: "CN=A, DC=X".into(),
            },
            LdifRecord::ModDn {
                dn: "cn=B,ou=P,dc=x".into(),
                new_rdn: "cn=B2".into(),
                delete_old_rdn: true,
                new_superior: None,
            },
        ];
        assert_eq!(
            referenced_dns(&records),
            vec![
                "cn=A,dc=x".to_string(),
                "cn=B,ou=P,dc=x".to_string(),
                "cn=B2,ou=P,dc=x".to_string()
            ]
        );
    }

    #[test]
    fn moddn_blocks_protected_rdn_and_unescaped_comma_but_allows_escaped_comma() {
        let protected = |name: &str| name.eq_ignore_ascii_case("createTimestamp");
        let base_snap = vec![LdifAttr {
            name: "cn".into(),
            values: vec![RawValue::Text("Alice".into())],
        }];
        let mut existing = HashMap::new();
        existing.insert(normalize_dn("cn=Alice,dc=x"), Some(base_snap.clone()));
        existing.insert(
            normalize_dn("createTimestamp=20260101000000Z,dc=x"),
            Some(base_snap),
        );

        let records = vec![
            LdifRecord::ModDn {
                dn: "cn=Alice,dc=x".into(),
                new_rdn: "createTimestamp=20260102000000Z".into(),
                delete_old_rdn: false,
                new_superior: None,
            },
            LdifRecord::ModDn {
                dn: "createTimestamp=20260101000000Z,dc=x".into(),
                new_rdn: "cn=AliceNew".into(),
                delete_old_rdn: true,
                new_superior: None,
            },
            LdifRecord::ModDn {
                dn: "cn=Alice,dc=x".into(),
                new_rdn: "cn=a,ou=b".into(),
                delete_old_rdn: true,
                new_superior: None,
            },
            LdifRecord::ModDn {
                dn: "cn=Alice,dc=x".into(),
                new_rdn: r"cn=Doe\, Jane".into(),
                delete_old_rdn: true,
                new_superior: None,
            },
        ];

        let planned = plan(records, &existing, &protected);
        assert!(
            planned[0]
                .view
                .conflict
                .as_deref()
                .unwrap_or("")
                .contains("operational or read-only")
        );
        assert!(
            planned[1]
                .view
                .conflict
                .as_deref()
                .unwrap_or("")
                .contains("operational or read-only")
        );
        assert!(
            planned[2]
                .view
                .conflict
                .as_deref()
                .unwrap_or("")
                .contains("Invalid new RDN")
        );
        assert_eq!(planned[3].view.conflict, None);
    }
}
