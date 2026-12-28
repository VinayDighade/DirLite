use serde::Serialize;
use std::collections::{HashMap, HashSet};

/// RFC 4517 syntaxes whose values are not guaranteed to be UTF-8 text.
pub const BINARY_SYNTAX_OIDS: &[&str] = &[
    "1.3.6.1.4.1.1466.115.121.1.4",  // Audio
    "1.3.6.1.4.1.1466.115.121.1.5",  // Binary
    "1.3.6.1.4.1.1466.115.121.1.8",  // Certificate
    "1.3.6.1.4.1.1466.115.121.1.9",  // Certificate List
    "1.3.6.1.4.1.1466.115.121.1.10", // Certificate Pair
    "1.3.6.1.4.1.1466.115.121.1.23", // Fax
    "1.3.6.1.4.1.1466.115.121.1.28", // JPEG
    "1.3.6.1.4.1.1466.115.121.1.40", // Octet String
    "1.3.6.1.4.1.1466.115.121.1.49", // Supported Algorithm
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ObjectClassKind {
    Abstract,
    Structural,
    Auxiliary,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectClassDef {
    pub oid: String,
    pub names: Vec<String>,
    pub description: Option<String>,
    pub superiors: Vec<String>,
    pub kind: ObjectClassKind,
    pub must: Vec<String>,
    pub may: Vec<String>,
    pub obsolete: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttributeTypeDef {
    pub oid: String,
    pub names: Vec<String>,
    pub description: Option<String>,
    pub superior: Option<String>,
    pub syntax_oid: Option<String>,
    pub single_value: bool,
    pub no_user_modification: bool,
    pub usage: String,
    pub obsolete: bool,
}

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedClassSchema {
    pub must_attributes: Vec<String>,
    pub may_attributes: Vec<String>,
}

#[derive(Debug, Default, Clone)]
pub struct DirectorySchema {
    /// Lowercase name/OID -> ObjectClassDef
    pub object_classes: HashMap<String, ObjectClassDef>,
    /// Lowercase name/OID -> AttributeTypeDef
    pub attribute_types: HashMap<String, AttributeTypeDef>,
}

impl DirectorySchema {
    /// Builds a unified schema from RFC 4512 `subschemaSubentry` values (`objectClasses` & `attributeTypes`).
    pub fn from_subschema(raw_object_classes: &[String], raw_attribute_types: &[String]) -> Self {
        let mut schema = Self::default();

        for raw in raw_attribute_types {
            if let Some(def) = parse_attribute_type(raw) {
                schema
                    .attribute_types
                    .insert(def.oid.to_ascii_lowercase(), def.clone());
                for name in &def.names {
                    schema
                        .attribute_types
                        .insert(name.to_ascii_lowercase(), def.clone());
                }
            }
        }

        for raw in raw_object_classes {
            if let Some(def) = parse_object_class(raw) {
                schema
                    .object_classes
                    .insert(def.oid.to_ascii_lowercase(), def.clone());
                for name in &def.names {
                    schema
                        .object_classes
                        .insert(name.to_ascii_lowercase(), def.clone());
                }
            }
        }

        schema
    }

    /// Merges Active Directory `systemMustContain` / `systemMayContain`. Not called by DirLite:
    /// AD's `CN=Aggregate` subschema already publishes the merged sets (Decision D11).
    pub fn apply_ad_system_attributes(
        &mut self,
        class_name: &str,
        sys_must: &[String],
        sys_may: &[String],
    ) {
        if let Some(oc) = self
            .object_classes
            .get_mut(&class_name.to_ascii_lowercase())
        {
            for attr in sys_must {
                if !oc.must.iter().any(|a| a.eq_ignore_ascii_case(attr)) {
                    oc.must.push(attr.clone());
                }
            }
            for attr in sys_may {
                if !oc.may.iter().any(|a| a.eq_ignore_ascii_case(attr)) {
                    oc.may.push(attr.clone());
                }
            }
        }
    }

    /// Resolves effective MUST and MAY attributes across the whole `SUP` hierarchy, using a
    /// `visited` set to guard against cyclic `SUP` loops in broken vendor schemas.
    pub fn resolve_effective_attributes(&self, object_classes: &[String]) -> ResolvedClassSchema {
        let mut visited: HashSet<String> = HashSet::new();
        let mut must: HashMap<String, String> = HashMap::new();
        let mut may: HashMap<String, String> = HashMap::new();

        for oc_name in object_classes {
            self.collect_class_recursive(oc_name, &mut visited, &mut must, &mut may);
        }

        // Remove any MAY attribute that is already required by some class.
        may.retain(|key, _| !must.contains_key(key));

        let mut must_attributes: Vec<String> = must.into_values().collect();
        let mut may_attributes: Vec<String> = may.into_values().collect();

        must_attributes.sort_by_key(|a| a.to_ascii_lowercase());
        may_attributes.sort_by_key(|a| a.to_ascii_lowercase());

        ResolvedClassSchema {
            must_attributes,
            may_attributes,
        }
    }

    fn collect_class_recursive(
        &self,
        class_key: &str,
        visited: &mut HashSet<String>,
        must: &mut HashMap<String, String>,
        may: &mut HashMap<String, String>,
    ) {
        let mut stack: Vec<(String, bool)> = vec![(class_key.to_ascii_lowercase(), false)];
        while let Some((lower, expanded)) = stack.pop() {
            if expanded {
                if let Some(def) = self.object_classes.get(&lower) {
                    for m in &def.must {
                        must.entry(m.to_ascii_lowercase())
                            .or_insert_with(|| m.clone());
                    }
                    for m in &def.may {
                        may.entry(m.to_ascii_lowercase())
                            .or_insert_with(|| m.clone());
                    }
                }
                continue;
            }
            if !visited.insert(lower.clone()) {
                continue; // Cycle guard: already visited this objectClass
            }
            if let Some(def) = self.object_classes.get(&lower) {
                stack.push((lower, true));
                for sup in def.superiors.iter().rev() {
                    stack.push((sup.to_ascii_lowercase(), false));
                }
            }
        }
    }

    /// True if the schema marks this attribute `NO-USER-MODIFICATION` or a non-userApplications usage,
    /// directly or through its `SUP` chain.
    pub fn is_attribute_readonly(&self, attr_name: &str) -> bool {
        let mut visited = HashSet::new();
        self.check_readonly_recursive(&attr_name.to_ascii_lowercase(), &mut visited)
    }

    fn check_readonly_recursive(&self, key: &str, visited: &mut HashSet<String>) -> bool {
        let mut current = key.to_string();
        loop {
            if !visited.insert(current.clone()) {
                return false;
            }
            let Some(def) = self.attribute_types.get(&current) else {
                return false;
            };
            if def.no_user_modification || !def.usage.eq_ignore_ascii_case("userApplications") {
                return true;
            }
            match &def.superior {
                Some(sup) => current = sup.to_ascii_lowercase(),
                None => return false,
            }
        }
    }

    /// True if the attribute's syntax (resolved through `SUP`) is a binary syntax (Section 8.5).
    pub fn is_binary_syntax(&self, attr_name: &str) -> bool {
        let mut visited = HashSet::new();
        let mut key = attr_name.to_ascii_lowercase();
        loop {
            if !visited.insert(key.clone()) {
                return false;
            }
            let Some(def) = self.attribute_types.get(&key) else {
                return false;
            };
            if let Some(syntax) = &def.syntax_oid {
                return BINARY_SYNTAX_OIDS.contains(&syntax.as_str());
            }
            match &def.superior {
                Some(sup) => key = sup.to_ascii_lowercase(),
                None => return false,
            }
        }
    }

    /// Unique object classes (each definition once), sorted by display name.
    pub fn object_class_list(&self) -> Vec<ObjectClassDef> {
        let mut seen = HashSet::new();
        let mut list: Vec<ObjectClassDef> = self
            .object_classes
            .values()
            .filter(|d| seen.insert(d.oid.to_ascii_lowercase()))
            .cloned()
            .collect();
        list.sort_by_key(|d| display_name(&d.names, &d.oid).to_ascii_lowercase());
        list
    }

    /// Unique attribute types (each definition once), sorted by display name.
    pub fn attribute_type_list(&self) -> Vec<AttributeTypeDef> {
        let mut seen = HashSet::new();
        let mut list: Vec<AttributeTypeDef> = self
            .attribute_types
            .values()
            .filter(|d| seen.insert(d.oid.to_ascii_lowercase()))
            .cloned()
            .collect();
        list.sort_by_key(|d| display_name(&d.names, &d.oid).to_ascii_lowercase());
        list
    }
}

fn display_name(names: &[String], oid: &str) -> String {
    names.first().cloned().unwrap_or_else(|| oid.to_string())
}

// ============================================================================
// RFC 4512 Lexical Tokenizer (Quote-Aware & Parenthesis-Safe)
// ============================================================================

#[derive(Debug, PartialEq, Eq)]
enum Token {
    LParen,
    RParen,
    Dollar,
    Quoted(String),
    Word(String),
}

fn push_char(buf: &mut Vec<u8>, c: char) {
    let mut tmp = [0u8; 4];
    buf.extend_from_slice(c.encode_utf8(&mut tmp).as_bytes());
}

fn tokenize_rfc4512(input: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = input.chars().peekable();

    while let Some(&ch) = chars.peek() {
        match ch {
            c if c.is_whitespace() => {
                chars.next();
            }
            '(' => {
                chars.next();
                tokens.push(Token::LParen);
            }
            ')' => {
                chars.next();
                tokens.push(Token::RParen);
            }
            '$' => {
                chars.next();
                tokens.push(Token::Dollar);
            }
            '\'' => {
                // Consume a single-quoted string verbatim: parentheses inside '...' are ignored.
                chars.next();
                let mut bytes: Vec<u8> = Vec::new();
                while let Some(c) = chars.next() {
                    if c == '\'' {
                        break;
                    }
                    if c == '\\' {
                        // RFC 4512 hex escapes, e.g. \27 (') or \5C (\); multi-byte UTF-8 as \C3\A9.
                        let h1 = chars.next();
                        let h2 = chars.next();
                        if let (Some(a), Some(b)) = (h1, h2) {
                            if a.is_ascii_hexdigit() && b.is_ascii_hexdigit() {
                                let hex: String = [a, b].iter().collect();
                                if let Ok(byte) = u8::from_str_radix(&hex, 16) {
                                    bytes.push(byte);
                                    continue;
                                }
                            }
                            push_char(&mut bytes, '\\');
                            push_char(&mut bytes, a);
                            push_char(&mut bytes, b);
                        }
                    } else {
                        push_char(&mut bytes, c);
                    }
                }
                tokens.push(Token::Quoted(String::from_utf8_lossy(&bytes).into_owned()));
            }
            _ => {
                let mut word = String::new();
                while let Some(&c) = chars.peek() {
                    if c.is_whitespace() || c == '(' || c == ')' || c == '$' || c == '\'' {
                        break;
                    }
                    word.push(c);
                    chars.next();
                }
                if !word.is_empty() {
                    tokens.push(Token::Word(word));
                }
            }
        }
    }

    tokens
}

fn parse_qdescrs(tokens: &[Token], idx: &mut usize) -> Vec<String> {
    let mut items = Vec::new();
    if *idx >= tokens.len() {
        return items;
    }

    if tokens[*idx] == Token::LParen {
        *idx += 1;
        while *idx < tokens.len() && tokens[*idx] != Token::RParen {
            if let Token::Quoted(s) | Token::Word(s) = &tokens[*idx] {
                items.push(s.clone());
            }
            *idx += 1;
        }
        if *idx < tokens.len() && tokens[*idx] == Token::RParen {
            *idx += 1;
        }
    } else if let Token::Quoted(s) | Token::Word(s) = &tokens[*idx] {
        items.push(s.clone());
        *idx += 1;
    }

    items
}

fn parse_oids(tokens: &[Token], idx: &mut usize) -> Vec<String> {
    // Same structure in RFC 4512: single `oid` or `( oid $ oid )`
    parse_qdescrs(tokens, idx)
}

pub fn parse_object_class(raw: &str) -> Option<ObjectClassDef> {
    let tokens = tokenize_rfc4512(raw);
    let mut idx = 0;

    if tokens.get(idx) != Some(&Token::LParen) {
        return None;
    }
    idx += 1;

    let oid = match tokens.get(idx)? {
        Token::Word(w) => w.clone(),
        _ => return None,
    };
    idx += 1;

    let mut names = Vec::new();
    let mut description = None;
    let mut superiors = Vec::new();
    let mut kind = ObjectClassKind::Structural; // RFC 4512 default is STRUCTURAL
    let mut must = Vec::new();
    let mut may = Vec::new();
    let mut obsolete = false;

    while idx < tokens.len() {
        match &tokens[idx] {
            Token::RParen => break,
            Token::Word(kw) => match kw.to_ascii_uppercase().as_str() {
                "NAME" => {
                    idx += 1;
                    names = parse_qdescrs(&tokens, &mut idx);
                }
                "DESC" => {
                    idx += 1;
                    if let Some(Token::Quoted(d)) = tokens.get(idx) {
                        description = Some(d.clone());
                        idx += 1;
                    }
                }
                "OBSOLETE" => {
                    obsolete = true;
                    idx += 1;
                }
                "SUP" => {
                    idx += 1;
                    superiors = parse_oids(&tokens, &mut idx);
                }
                "ABSTRACT" => {
                    kind = ObjectClassKind::Abstract;
                    idx += 1;
                }
                "STRUCTURAL" => {
                    kind = ObjectClassKind::Structural;
                    idx += 1;
                }
                "AUXILIARY" => {
                    kind = ObjectClassKind::Auxiliary;
                    idx += 1;
                }
                "MUST" => {
                    idx += 1;
                    must.extend(parse_oids(&tokens, &mut idx));
                }
                "MAY" => {
                    idx += 1;
                    may.extend(parse_oids(&tokens, &mut idx));
                }
                _ => {
                    // Skip vendor-specific X-* extensions (e.g., X-ORIGIN 'RFC 4519')
                    idx += 1;
                    if matches!(
                        tokens.get(idx),
                        Some(Token::Quoted(_)) | Some(Token::LParen)
                    ) {
                        let _ = parse_qdescrs(&tokens, &mut idx);
                    }
                }
            },
            _ => idx += 1,
        }
    }

    Some(ObjectClassDef {
        oid,
        names,
        description,
        superiors,
        kind,
        must,
        may,
        obsolete,
    })
}

pub fn parse_attribute_type(raw: &str) -> Option<AttributeTypeDef> {
    let tokens = tokenize_rfc4512(raw);
    let mut idx = 0;

    if tokens.get(idx) != Some(&Token::LParen) {
        return None;
    }
    idx += 1;

    let oid = match tokens.get(idx)? {
        Token::Word(w) => w.clone(),
        _ => return None,
    };
    idx += 1;

    let mut names = Vec::new();
    let mut description = None;
    let mut superior = None;
    let mut syntax_oid = None;
    let mut single_value = false;
    let mut no_user_modification = false;
    let mut usage = "userApplications".to_string();
    let mut obsolete = false;

    while idx < tokens.len() {
        match &tokens[idx] {
            Token::RParen => break,
            Token::Word(kw) => match kw.to_ascii_uppercase().as_str() {
                "NAME" => {
                    idx += 1;
                    names = parse_qdescrs(&tokens, &mut idx);
                }
                "DESC" => {
                    idx += 1;
                    if let Some(Token::Quoted(d)) = tokens.get(idx) {
                        description = Some(d.clone());
                        idx += 1;
                    }
                }
                "OBSOLETE" => {
                    obsolete = true;
                    idx += 1;
                }
                "SUP" => {
                    idx += 1;
                    if let Some(Token::Word(s) | Token::Quoted(s)) = tokens.get(idx) {
                        superior = Some(s.clone());
                        idx += 1;
                    }
                }
                "SYNTAX" => {
                    idx += 1;
                    if let Some(Token::Word(syn) | Token::Quoted(syn)) = tokens.get(idx) {
                        // Strip optional length bound {128} -> 1.3.6.1.4.1.1466.115.121.1.15
                        let clean = syn.split('{').next().unwrap_or(syn).to_string();
                        syntax_oid = Some(clean);
                        idx += 1;
                    }
                }
                "SINGLE-VALUE" => {
                    single_value = true;
                    idx += 1;
                }
                "NO-USER-MODIFICATION" => {
                    no_user_modification = true;
                    idx += 1;
                }
                "USAGE" => {
                    idx += 1;
                    if let Some(Token::Word(u)) = tokens.get(idx) {
                        usage = u.clone();
                        idx += 1;
                    }
                }
                _ => {
                    idx += 1;
                    if matches!(
                        tokens.get(idx),
                        Some(Token::Quoted(_)) | Some(Token::LParen)
                    ) {
                        let _ = parse_qdescrs(&tokens, &mut idx);
                    }
                }
            },
            _ => idx += 1,
        }
    }

    Some(AttributeTypeDef {
        oid,
        names,
        description,
        superior,
        syntax_oid,
        single_value,
        no_user_modification,
        usage,
        obsolete,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_nested_parens_in_desc_and_sup_chain() {
        let top = "( 2.5.6.0 NAME 'top' DESC 'Top (root) object class' ABSTRACT MUST objectClass )";
        let person = "( 2.5.6.6 NAME 'person' DESC 'RFC2256: a person (human)' SUP top STRUCTURAL MUST ( sn $ cn ) MAY ( userPassword $ telephoneNumber $ description ) )";
        let inet = "( 2.16.840.1.113730.3.2.2 NAME 'inetOrgPerson' DESC 'RFC2798: Internet Organizational Person (v2)' SUP person STRUCTURAL MAY ( mail $ uid $ cn ) X-ORIGIN 'RFC 2798' )";
        let schema =
            DirectorySchema::from_subschema(&[top.into(), person.into(), inet.into()], &[]);
        let resolved = schema.resolve_effective_attributes(&["inetOrgPerson".into()]);
        assert_eq!(resolved.must_attributes, vec!["cn", "objectClass", "sn"]);
        // cn appears in inetOrgPerson MAY, but must NOT duplicate cn already in person MUST
        assert_eq!(
            resolved.may_attributes,
            vec![
                "description",
                "mail",
                "telephoneNumber",
                "uid",
                "userPassword"
            ]
        );
    }

    #[test]
    fn test_cyclic_sup_does_not_stack_overflow() {
        let a = "( 1.2.3.1 NAME 'classA' SUP classB STRUCTURAL MUST attrA )";
        let b = "( 1.2.3.2 NAME 'classB' SUP classA STRUCTURAL MAY attrB )";
        let schema = DirectorySchema::from_subschema(&[a.into(), b.into()], &[]);
        let resolved = schema.resolve_effective_attributes(&["classA".into()]);
        assert_eq!(resolved.must_attributes, vec!["attrA"]);
        assert_eq!(resolved.may_attributes, vec!["attrB"]);
    }

    #[test]
    fn test_operational_and_inherited_readonly_detection() {
        let create_ts = "( 2.5.18.1 NAME 'createTimestamp' EQUALITY generalizedTimeMatch SYNTAX 1.3.6.1.4.1.1466.115.121.1.24 SINGLE-VALUE NO-USER-MODIFICATION USAGE directoryOperation )";
        let child_op = "( 1.2.3.99 NAME 'customAuditTime' SUP createTimestamp )";
        let schema = DirectorySchema::from_subschema(&[], &[create_ts.into(), child_op.into()]);
        assert!(schema.is_attribute_readonly("createTimestamp"));
        assert!(schema.is_attribute_readonly("customAuditTime"));
        assert!(!schema.is_attribute_readonly("mail"));
    }

    #[test]
    fn test_must_may_dedup_is_case_insensitive() {
        let parent = "( 1.2.3.10 NAME 'parentClass' MUST CN MAY Mail )";
        let child =
            "( 1.2.3.11 NAME 'childClass' SUP parentClass MUST cn MAY ( mail $ description ) )";
        let schema = DirectorySchema::from_subschema(&[parent.into(), child.into()], &[]);
        let resolved = schema.resolve_effective_attributes(&["childClass".into()]);
        assert_eq!(resolved.must_attributes, vec!["CN"]);
        assert_eq!(resolved.may_attributes, vec!["description", "Mail"]);
    }

    #[test]
    fn test_hex_escapes_decode_as_utf8() {
        let oc = "( 1.2.3.20 NAME 'caf\\C3\\A9' DESC 'It\\27s (fine)' AUXILIARY )";
        let def = parse_object_class(oc).expect("parsed");
        assert_eq!(def.names, vec!["café"]);
        assert_eq!(def.description.as_deref(), Some("It's (fine)"));
        assert_eq!(def.kind, ObjectClassKind::Auxiliary);
    }

    #[test]
    fn test_binary_syntax_detection_follows_sup() {
        let jpeg =
            "( 0.9.2342.19200300.100.1.60 NAME 'jpegPhoto' SYNTAX 1.3.6.1.4.1.1466.115.121.1.28 )";
        let child = "( 1.2.3.30 NAME 'badgePhoto' SUP jpegPhoto )";
        let cn = "( 2.5.4.3 NAME ( 'cn' 'commonName' ) SYNTAX 1.3.6.1.4.1.1466.115.121.1.15{64} )";
        let schema = DirectorySchema::from_subschema(&[], &[jpeg.into(), child.into(), cn.into()]);
        assert!(schema.is_binary_syntax("jpegPhoto"));
        assert!(schema.is_binary_syntax("badgePhoto"));
        assert!(!schema.is_binary_syntax("commonName"));
        assert!(!schema.is_binary_syntax("unknownAttr"));
    }

    #[test]
    fn test_lists_are_deduplicated_by_oid() {
        let cn = "( 2.5.4.3 NAME ( 'cn' 'commonName' ) SYNTAX 1.3.6.1.4.1.1466.115.121.1.15 )";
        let top = "( 2.5.6.0 NAME 'top' ABSTRACT MUST objectClass )";
        let schema = DirectorySchema::from_subschema(&[top.into()], &[cn.into()]);
        assert_eq!(schema.attribute_types.len(), 3); // oid + two names
        assert_eq!(schema.attribute_type_list().len(), 1);
        assert_eq!(schema.object_class_list().len(), 1);
    }

    #[test]
    fn test_deep_acyclic_sup_chain_does_not_overflow_stack() {
        const DEPTH: usize = 5_000;
        let mut ocs = Vec::with_capacity(DEPTH);
        let mut attrs = Vec::with_capacity(DEPTH);

        ocs.push("( 1.2.840.1.0 NAME 'oc0' STRUCTURAL MUST rootMust MAY rootMay )".to_string());
        attrs.push(
            "( 1.2.840.2.0 NAME 'at0' NO-USER-MODIFICATION USAGE directoryOperation )".to_string(),
        );
        for i in 1..DEPTH {
            ocs.push(format!(
                "( 1.2.840.1.{i} NAME 'oc{i}' SUP oc{} STRUCTURAL )",
                i - 1
            ));
            attrs.push(format!("( 1.2.840.2.{i} NAME 'at{i}' SUP at{} )", i - 1));
        }

        let schema = DirectorySchema::from_subschema(&ocs, &attrs);
        let leaf_oc = format!("oc{}", DEPTH - 1);
        let leaf_at = format!("at{}", DEPTH - 1);

        let resolved = schema.resolve_effective_attributes(&[leaf_oc]);
        assert_eq!(resolved.must_attributes, vec!["rootMust"]);
        assert_eq!(resolved.may_attributes, vec!["rootMay"]);
        assert!(schema.is_attribute_readonly(&leaf_at));
    }
}
