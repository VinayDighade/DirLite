//! RFC 2849 LDIF writer and parser (dependency-free; Section 8.2 of the plan).

use crate::ldap::is_known_binary_attribute;
use crate::models::{AttrMod, AttrModOp, LdifAttr, RawValue};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use thiserror::Error;

/// Maximum physical line length before folding.
pub const MAX_LINE_LEN: usize = 76;
/// Header written at the top of exported LDIF files.
pub const VERSION_HEADER: &str = "version: 1\n\n";

#[derive(Debug, Clone, PartialEq)]
pub enum LdifRecord {
    Content {
        dn: String,
        attrs: Vec<LdifAttr>,
    },
    Add {
        dn: String,
        attrs: Vec<LdifAttr>,
    },
    Delete {
        dn: String,
    },
    Modify {
        dn: String,
        mods: Vec<AttrMod>,
    },
    ModDn {
        dn: String,
        new_rdn: String,
        delete_old_rdn: bool,
        new_superior: Option<String>,
    },
}

impl LdifRecord {
    pub fn dn(&self) -> &str {
        match self {
            LdifRecord::Content { dn, .. }
            | LdifRecord::Add { dn, .. }
            | LdifRecord::Delete { dn }
            | LdifRecord::Modify { dn, .. }
            | LdifRecord::ModDn { dn, .. } => dn,
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum LdifError {
    #[error("LDIF line {line}: {message}")]
    Syntax { line: usize, message: String },
}

fn syntax(line: usize, message: impl Into<String>) -> LdifError {
    LdifError::Syntax {
        line,
        message: message.into(),
    }
}

// ============================================================================
// Writer
// ============================================================================

/// RFC 2849: values that are not SAFE-STRINGs must be Base64-encoded.
pub fn needs_base64(bytes: &[u8]) -> bool {
    match bytes.first() {
        None => return false,
        Some(b' ' | b':' | b'<') => return true,
        _ => {}
    }
    if bytes.last() == Some(&b' ') {
        return true;
    }
    bytes
        .iter()
        .any(|&b| b == 0 || b == b'\n' || b == b'\r' || b > 0x7F)
}

/// Writes `line`, folding at `MAX_LINE_LEN` bytes on character boundaries.
fn push_folded(out: &mut String, line: &str) {
    if line.len() <= MAX_LINE_LEN {
        out.push_str(line);
        out.push('\n');
        return;
    }
    let mut rest = line;
    let mut first = true;
    while !rest.is_empty() {
        let budget = if first {
            MAX_LINE_LEN
        } else {
            MAX_LINE_LEN - 1
        };
        let mut cut = budget.min(rest.len());
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        if !first {
            out.push(' ');
        }
        out.push_str(&rest[..cut]);
        out.push('\n');
        rest = &rest[cut..];
        first = false;
    }
}

fn push_value(out: &mut String, name: &str, value: &[u8]) {
    let line = if value.is_empty() {
        format!("{name}:")
    } else if needs_base64(value) {
        format!("{name}:: {}", B64.encode(value))
    } else {
        format!("{name}: {}", String::from_utf8_lossy(value))
    };
    push_folded(out, &line);
}

/// objectClass first, then attributes alphabetically (case-insensitive).
fn push_attrs(out: &mut String, attrs: &[LdifAttr]) {
    let mut ordered: Vec<&LdifAttr> = attrs.iter().collect();
    ordered.sort_by_key(|a| {
        (
            !a.name.eq_ignore_ascii_case("objectClass"),
            a.name.to_ascii_lowercase(),
        )
    });
    for attr in ordered {
        for value in &attr.values {
            push_value(out, &attr.name, value.as_bytes());
        }
    }
}

/// Appends one record terminated by a blank line.
pub fn write_record(out: &mut String, record: &LdifRecord) {
    push_value(out, "dn", record.dn().as_bytes());
    match record {
        LdifRecord::Content { attrs, .. } => push_attrs(out, attrs),
        LdifRecord::Add { attrs, .. } => {
            push_folded(out, "changetype: add");
            push_attrs(out, attrs);
        }
        LdifRecord::Delete { .. } => push_folded(out, "changetype: delete"),
        LdifRecord::Modify { mods, .. } => {
            push_folded(out, "changetype: modify");
            for m in mods {
                let op = match m.op {
                    AttrModOp::Add => "add",
                    AttrModOp::Delete => "delete",
                    AttrModOp::Replace => "replace",
                };
                push_folded(out, &format!("{op}: {}", m.name));
                for value in &m.values {
                    push_value(out, &m.name, value.as_bytes());
                }
                push_folded(out, "-");
            }
        }
        LdifRecord::ModDn {
            new_rdn,
            delete_old_rdn,
            new_superior,
            ..
        } => {
            push_folded(out, "changetype: modrdn");
            push_value(out, "newrdn", new_rdn.as_bytes());
            push_folded(
                out,
                if *delete_old_rdn {
                    "deleteoldrdn: 1"
                } else {
                    "deleteoldrdn: 0"
                },
            );
            if let Some(sup) = new_superior {
                push_value(out, "newsuperior", sup.as_bytes());
            }
        }
    }
    out.push('\n');
}

/// LDIF content record for one entry (no `version:` header).
pub fn entry_to_ldif(dn: &str, attrs: &[LdifAttr]) -> String {
    let mut out = String::new();
    push_value(&mut out, "dn", dn.as_bytes());
    push_attrs(&mut out, attrs);
    out.push('\n');
    out
}

pub fn record_to_ldif(record: &LdifRecord) -> String {
    let mut out = String::new();
    write_record(&mut out, record);
    out
}

// ============================================================================
// Parser
// ============================================================================

/// Maximum total size accepted by `ldif::parse` (50 MiB).
pub const MAX_LDIF_INPUT_BYTES: usize = 50 * 1024 * 1024;
/// Maximum length of a single unfolded LDIF line (16 MiB).
pub const MAX_UNFOLDED_LINE_BYTES: usize = 16 * 1024 * 1024;

struct Line {
    no: usize,
    text: String,
}

/// Unfolds continuation lines; `None` marks a record separator (blank line).
fn unfold(input: &str) -> Result<Vec<Option<Line>>, LdifError> {
    unfold_with_limit(input, MAX_UNFOLDED_LINE_BYTES)
}

fn unfold_with_limit(input: &str, max_line_bytes: usize) -> Result<Vec<Option<Line>>, LdifError> {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut out: Vec<Option<Line>> = Vec::new();
    let mut in_comment = false;
    for (idx, raw) in input.split('\n').enumerate() {
        let no = idx + 1;
        let text = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(cont) = text.strip_prefix(' ') {
            if in_comment {
                continue;
            }
            match out.last_mut() {
                Some(Some(prev)) => {
                    if prev.text.len().saturating_add(cont.len()) > max_line_bytes {
                        return Err(syntax(
                            no,
                            format!("unfolded line exceeds {max_line_bytes} bytes"),
                        ));
                    }
                    prev.text.push_str(cont);
                }
                _ => return Err(syntax(no, "continuation line without a preceding line")),
            }
            continue;
        }
        in_comment = false;
        if text.is_empty() {
            if matches!(out.last(), Some(Some(_))) {
                out.push(None);
            }
            continue;
        }
        if text.starts_with('#') {
            in_comment = true;
            continue;
        }
        if text.len() > max_line_bytes {
            return Err(syntax(
                no,
                format!("unfolded line exceeds {max_line_bytes} bytes"),
            ));
        }
        out.push(Some(Line {
            no,
            text: text.to_string(),
        }));
    }
    Ok(out)
}

fn group_records(lines: Vec<Option<Line>>) -> Vec<Vec<Line>> {
    let mut records = Vec::new();
    let mut current = Vec::new();
    for line in lines {
        match line {
            Some(l) => current.push(l),
            None => {
                if !current.is_empty() {
                    records.push(std::mem::take(&mut current));
                }
            }
        }
    }
    if !current.is_empty() {
        records.push(current);
    }
    records
}

fn parse_attr_line(line: &Line) -> Result<(String, Vec<u8>), LdifError> {
    let Some(colon) = line.text.find(':') else {
        return Err(syntax(line.no, "expected 'attribute: value'"));
    };
    let name = &line.text[..colon];
    if name.is_empty() || name.contains(char::is_whitespace) {
        return Err(syntax(
            line.no,
            format!("invalid attribute description '{name}'"),
        ));
    }
    let rest = &line.text[colon + 1..];
    if let Some(encoded) = rest.strip_prefix(':') {
        let cleaned: String = encoded.chars().filter(|c| !c.is_whitespace()).collect();
        let bytes = B64
            .decode(cleaned.as_bytes())
            .map_err(|_| syntax(line.no, format!("invalid base64 value for '{name}'")))?;
        Ok((name.to_string(), bytes))
    } else if rest.starts_with('<') {
        Err(syntax(
            line.no,
            "URL values (attr:< file://...) are not supported for security reasons",
        ))
    } else {
        Ok((
            name.to_string(),
            rest.trim_start_matches(' ').as_bytes().to_vec(),
        ))
    }
}

fn to_raw(name: &str, bytes: Vec<u8>) -> RawValue {
    if is_known_binary_attribute(name) {
        return RawValue::Binary(bytes);
    }
    match String::from_utf8(bytes) {
        Ok(text) => RawValue::Text(text),
        Err(e) => RawValue::Binary(e.into_bytes()),
    }
}

fn value_text(line: &Line, bytes: Vec<u8>, what: &str) -> Result<String, LdifError> {
    String::from_utf8(bytes).map_err(|_| syntax(line.no, format!("{what} is not valid UTF-8")))
}

/// Parses an LDIF document into content and change records.
pub fn parse(input: &str) -> Result<Vec<LdifRecord>, LdifError> {
    if input.len() > MAX_LDIF_INPUT_BYTES {
        return Err(syntax(
            1,
            format!("LDIF input exceeds {MAX_LDIF_INPUT_BYTES} bytes"),
        ));
    }
    let mut groups = group_records(unfold(input)?);
    if let Some(first) = groups.first_mut() {
        let is_version = first.first().is_some_and(|l| {
            l.text
                .get(..8)
                .is_some_and(|p| p.eq_ignore_ascii_case("version:"))
        });
        if is_version {
            let line = first.remove(0);
            let value = line.text[8..].trim();
            if value != "1" {
                return Err(syntax(
                    line.no,
                    format!("unsupported LDIF version '{value}'"),
                ));
            }
        }
    }
    groups.retain(|g| !g.is_empty());
    groups.iter().map(|g| parse_record(g)).collect()
}

fn parse_record(lines: &[Line]) -> Result<LdifRecord, LdifError> {
    let first = &lines[0];
    let (name, dn_bytes) = parse_attr_line(first)?;
    if !name.eq_ignore_ascii_case("dn") {
        return Err(syntax(first.no, "record must start with 'dn:'"));
    }
    let dn = value_text(first, dn_bytes, "DN")?;

    let mut idx = 1;
    if let Some(line) = lines.get(idx)
        && line
            .text
            .split(':')
            .next()
            .is_some_and(|n| n.eq_ignore_ascii_case("control"))
    {
        return Err(syntax(line.no, "LDIF 'control:' lines are not supported"));
    }
    let mut changetype: Option<(usize, String)> = None;
    if let Some(line) = lines.get(idx) {
        let (n, v) = parse_attr_line(line)?;
        if n.eq_ignore_ascii_case("changetype") {
            changetype = Some((
                line.no,
                String::from_utf8_lossy(&v).trim().to_ascii_lowercase(),
            ));
            idx += 1;
        }
    }
    let rest = &lines[idx..];

    match changetype {
        None => Ok(LdifRecord::Content {
            dn,
            attrs: collect_attrs(first.no, rest)?,
        }),
        Some((_, ct)) if ct == "add" => Ok(LdifRecord::Add {
            dn,
            attrs: collect_attrs(first.no, rest)?,
        }),
        Some((_, ct)) if ct == "delete" => match rest.first() {
            Some(extra) => Err(syntax(
                extra.no,
                "'changetype: delete' must not be followed by attribute lines",
            )),
            None => Ok(LdifRecord::Delete { dn }),
        },
        Some((no, ct)) if ct == "modrdn" || ct == "moddn" => parse_moddn(dn, no, rest),
        Some((no, ct)) if ct == "modify" => parse_modify(dn, no, rest),
        Some((no, ct)) => Err(syntax(no, format!("unsupported changetype '{ct}'"))),
    }
}

fn collect_attrs(dn_line: usize, lines: &[Line]) -> Result<Vec<LdifAttr>, LdifError> {
    let mut attrs: Vec<LdifAttr> = Vec::new();
    for line in lines {
        let (name, bytes) = parse_attr_line(line)?;
        if name.eq_ignore_ascii_case("control") {
            return Err(syntax(line.no, "LDIF 'control:' lines are not supported"));
        }
        if name.eq_ignore_ascii_case("changetype") || name.eq_ignore_ascii_case("dn") {
            return Err(syntax(
                line.no,
                format!("unexpected '{name}:' inside a record"),
            ));
        }
        let value = to_raw(&name, bytes);
        let position = attrs
            .iter()
            .position(|a| a.name.eq_ignore_ascii_case(&name));
        match position {
            Some(i) => attrs[i].values.push(value),
            None => attrs.push(LdifAttr {
                name,
                values: vec![value],
            }),
        }
    }
    if attrs.is_empty() {
        return Err(syntax(dn_line, "entry has no attributes"));
    }
    Ok(attrs)
}

fn parse_moddn(
    dn: String,
    changetype_line: usize,
    lines: &[Line],
) -> Result<LdifRecord, LdifError> {
    let mut new_rdn = None;
    let mut delete_old = None;
    let mut new_superior = None;
    for line in lines {
        let (name, bytes) = parse_attr_line(line)?;
        match name.to_ascii_lowercase().as_str() {
            "newrdn" => new_rdn = Some(value_text(line, bytes, "newrdn")?),
            "deleteoldrdn" => {
                delete_old = Some(match String::from_utf8_lossy(&bytes).trim() {
                    "0" => false,
                    "1" => true,
                    other => {
                        return Err(syntax(
                            line.no,
                            format!("deleteoldrdn must be 0 or 1, found '{other}'"),
                        ));
                    }
                })
            }
            "newsuperior" => {
                let sup = value_text(line, bytes, "newsuperior")?;
                new_superior = if sup.trim().is_empty() {
                    None
                } else {
                    Some(sup)
                };
            }
            _ => {
                return Err(syntax(
                    line.no,
                    format!("unexpected '{name}:' in a modrdn record"),
                ));
            }
        }
    }
    let new_rdn = new_rdn
        .filter(|r| !r.trim().is_empty())
        .ok_or_else(|| syntax(changetype_line, "modrdn requires 'newrdn:'"))?;
    let delete_old_rdn =
        delete_old.ok_or_else(|| syntax(changetype_line, "modrdn requires 'deleteoldrdn:'"))?;
    Ok(LdifRecord::ModDn {
        dn,
        new_rdn,
        delete_old_rdn,
        new_superior,
    })
}

fn parse_modify(
    dn: String,
    changetype_line: usize,
    lines: &[Line],
) -> Result<LdifRecord, LdifError> {
    let mut mods = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let header = &lines[i];
        let (op_name, attr_bytes) = parse_attr_line(header)?;
        let op = match op_name.to_ascii_lowercase().as_str() {
            "add" => AttrModOp::Add,
            "delete" => AttrModOp::Delete,
            "replace" => AttrModOp::Replace,
            "increment" => {
                return Err(syntax(
                    header.no,
                    "'increment:' modifications are not supported",
                ));
            }
            _ => {
                return Err(syntax(
                    header.no,
                    format!("expected 'add:', 'delete:' or 'replace:', found '{op_name}:'"),
                ));
            }
        };
        let attr = value_text(header, attr_bytes, "attribute name")?
            .trim()
            .to_string();
        if attr.is_empty() {
            return Err(syntax(header.no, "missing attribute name"));
        }
        i += 1;
        let mut values = Vec::new();
        while i < lines.len() && lines[i].text.trim_end() != "-" {
            let (name, bytes) = parse_attr_line(&lines[i])?;
            if !name.eq_ignore_ascii_case(&attr) {
                return Err(syntax(
                    lines[i].no,
                    format!("expected a value for '{attr}', found '{name}'"),
                ));
            }
            values.push(to_raw(&name, bytes));
            i += 1;
        }
        if i < lines.len() {
            i += 1; // skip "-"
        }
        if op == AttrModOp::Add && values.is_empty() {
            return Err(syntax(
                header.no,
                format!("'add: {attr}' requires at least one value"),
            ));
        }
        mods.push(AttrMod {
            op,
            name: attr,
            values,
        });
    }
    if mods.is_empty() {
        return Err(syntax(
            changetype_line,
            "'changetype: modify' without modifications",
        ));
    }
    Ok(LdifRecord::Modify { dn, mods })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> RawValue {
        RawValue::Text(s.to_string())
    }

    fn attr(name: &str, values: Vec<RawValue>) -> LdifAttr {
        LdifAttr {
            name: name.to_string(),
            values,
        }
    }

    fn line_of(err: LdifError) -> usize {
        match err {
            LdifError::Syntax { line, .. } => line,
        }
    }

    #[test]
    fn writes_simple_entry_with_object_class_first() {
        let attrs = vec![
            attr("sn", vec![text("Doe")]),
            attr("cn", vec![text("Doe, Jane")]),
            attr("objectClass", vec![text("top"), text("inetOrgPerson")]),
        ];
        assert_eq!(
            entry_to_ldif("cn=Doe\\2c Jane,dc=corp", &attrs),
            "dn: cn=Doe\\2c Jane,dc=corp\nobjectClass: top\nobjectClass: inetOrgPerson\ncn: Doe, Jane\nsn: Doe\n\n"
        );
    }

    #[test]
    fn base64_rules_follow_rfc2849() {
        assert!(!needs_base64(b"plain value"));
        assert!(!needs_base64(b""));
        for v in [
            &b" leading"[..],
            b":colon",
            b"<angle",
            b"trailing ",
            b"nul\0",
            b"line\nbreak",
            "Jürgen".as_bytes(),
        ] {
            assert!(needs_base64(v), "{v:?} must be base64");
        }
        let out = entry_to_ldif("cn=x", &[attr("description", vec![text(" lead")])]);
        assert!(out.contains("description:: IGxlYWQ=\n"));
    }

    #[test]
    fn long_lines_fold_and_unfold() {
        let long = "x".repeat(200);
        let out = entry_to_ldif("cn=long,dc=corp", &[attr("description", vec![text(&long)])]);
        for line in out.lines() {
            assert!(line.len() <= MAX_LINE_LEN, "line too long: {line}");
        }
        assert!(out.lines().nth(2).unwrap().starts_with(' '));
        let parsed = parse(&out).unwrap();
        assert_eq!(
            parsed,
            vec![LdifRecord::Content {
                dn: "cn=long,dc=corp".into(),
                attrs: vec![attr("description", vec![text(&long)])],
            }]
        );
    }

    #[test]
    fn binary_unicode_and_known_binary_roundtrip() {
        let photo = vec![0xFF, 0xD8, 0xFF, 0x00, 0x10];
        let attrs = vec![
            attr("jpegPhoto", vec![RawValue::Binary(photo)]),
            attr("cn", vec![text("Jürgen")]),
        ];
        let parsed = parse(&entry_to_ldif("cn=J\\c3\\bcrgen,dc=corp", &attrs)).unwrap();
        match &parsed[0] {
            LdifRecord::Content { attrs: got, .. } => {
                assert!(got.contains(&attrs[0]));
                assert!(got.contains(&attrs[1]));
            }
            other => panic!("unexpected record {other:?}"),
        }
        let sid = vec![1u8, 2, 0, 0, 0, 0, 0, 5, 32, 0, 0, 0, 32, 2, 0, 0];
        let ldif = format!("dn: cn=x\nobjectSid:: {}\n", B64.encode(&sid));
        match &parse(&ldif).unwrap()[0] {
            LdifRecord::Content { attrs, .. } => {
                assert_eq!(attrs[0].values[0], RawValue::Binary(sid));
            }
            other => panic!("unexpected record {other:?}"),
        }
    }

    #[test]
    fn parses_crlf_comments_bom_and_version() {
        let input = "\u{feff}version: 1\r\n# a comment\r\n  that continues\r\ndn: cn=A,dc=corp\r\nobjectClass: top\r\ncn: A\r\n\r\n\r\ndn: cn=B,dc=corp\r\ncn: B\r\n";
        let records = parse(input).unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].dn(), "cn=A,dc=corp");
        assert_eq!(records[1].dn(), "cn=B,dc=corp");
    }

    #[test]
    fn parses_change_records() {
        let input = "dn: cn=A,dc=corp\nchangetype: modify\nadd: mail\nmail: a@corp.local\nmail: b@corp.local\n-\ndelete: description\n-\nreplace: telephoneNumber\ntelephoneNumber: 123\n-\n\ndn: cn=B,dc=corp\nchangetype: delete\n\ndn: cn=C,dc=corp\nchangetype: modrdn\nnewrdn: cn=C2\ndeleteoldrdn: 1\nnewsuperior: ou=Moved,dc=corp\n\ndn: cn=D,dc=corp\nchangetype: add\nobjectClass: person\ncn: D\nsn: D\n";
        let records = parse(input).unwrap();
        assert_eq!(
            records[0],
            LdifRecord::Modify {
                dn: "cn=A,dc=corp".into(),
                mods: vec![
                    AttrMod {
                        op: AttrModOp::Add,
                        name: "mail".into(),
                        values: vec![text("a@corp.local"), text("b@corp.local")],
                    },
                    AttrMod {
                        op: AttrModOp::Delete,
                        name: "description".into(),
                        values: vec![],
                    },
                    AttrMod {
                        op: AttrModOp::Replace,
                        name: "telephoneNumber".into(),
                        values: vec![text("123")],
                    },
                ],
            }
        );
        assert_eq!(
            records[1],
            LdifRecord::Delete {
                dn: "cn=B,dc=corp".into()
            }
        );
        assert_eq!(
            records[2],
            LdifRecord::ModDn {
                dn: "cn=C,dc=corp".into(),
                new_rdn: "cn=C2".into(),
                delete_old_rdn: true,
                new_superior: Some("ou=Moved,dc=corp".into()),
            }
        );
        assert!(matches!(&records[3], LdifRecord::Add { attrs, .. } if attrs.len() == 3));
    }

    #[test]
    fn errors_report_line_numbers() {
        assert_eq!(
            line_of(parse("dn: cn=A\ncn:< file:///etc/passwd\n").unwrap_err()),
            2
        );
        assert_eq!(line_of(parse("cn: A\n").unwrap_err()), 1);
        assert_eq!(
            line_of(parse("dn: cn=A\nchangetype: modify\nreplace: mail\ncn: x\n-\n").unwrap_err()),
            4
        );
        assert_eq!(line_of(parse(" orphan\n").unwrap_err()), 1);
        assert_eq!(
            line_of(parse("version: 2\n\ndn: cn=A\ncn: A\n").unwrap_err()),
            1
        );
        assert_eq!(
            line_of(parse("dn: cn=A\ncontrol: 1.2.3\nchangetype: delete\n").unwrap_err()),
            2
        );
        assert_eq!(
            line_of(parse("dn: cn=A\nchangetype: increment\n").unwrap_err()),
            2
        );
        assert_eq!(line_of(parse("dn: cn=A\n").unwrap_err()), 1);
    }

    #[test]
    fn write_then_parse_roundtrips_every_record_kind() {
        let records = vec![
            LdifRecord::Add {
                dn: "cn=New,ou=People,dc=corp".into(),
                attrs: vec![
                    attr("objectClass", vec![text("inetOrgPerson")]),
                    attr("cn", vec![text("New")]),
                    attr("sn", vec![text("Person")]),
                ],
            },
            LdifRecord::Delete {
                dn: "cn=Old,ou=People,dc=corp".into(),
            },
            LdifRecord::Modify {
                dn: "cn=Doe\\2c Jane,ou=People,dc=corp".into(),
                mods: vec![
                    AttrMod {
                        op: AttrModOp::Replace,
                        name: "mail".into(),
                        values: vec![text("jane@corp.local")],
                    },
                    AttrMod {
                        op: AttrModOp::Delete,
                        name: "description".into(),
                        values: vec![],
                    },
                ],
            },
            LdifRecord::ModDn {
                dn: "cn=E,dc=corp".into(),
                new_rdn: "cn=E2".into(),
                delete_old_rdn: false,
                new_superior: None,
            },
        ];
        let mut doc = String::from(VERSION_HEADER);
        for r in &records {
            write_record(&mut doc, r);
        }
        assert_eq!(parse(&doc).unwrap(), records);
    }

    #[test]
    fn rejects_mid_record_control_and_oversized_unfolded_line() {
        let content_err = parse("dn: cn=A\ncn: A\ncontrol: 1.2.3\n").unwrap_err();
        assert!(content_err.to_string().contains("control:"));
        assert_eq!(line_of(content_err), 3);

        let add_err = parse("dn: cn=A\nchangetype: add\ncn: A\nCONTROL: 1.2.3\n").unwrap_err();
        assert!(add_err.to_string().contains("control:"));
        assert_eq!(line_of(add_err), 4);

        let folded = format!("description: {}\n {}\n", "a".repeat(40), "b".repeat(30));
        let line_err = unfold_with_limit(&folded, 64).err().expect("should fail");
        assert_eq!(line_of(line_err), 2);
    }
}
