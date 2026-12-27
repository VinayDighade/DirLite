export type SecurityMode = 'plain' | 'startTls' | 'ldaps';

export interface ConnectionProfile {
  id: string;
  name: string;
  host: string;
  port: number;
  security: SecurityMode;
  trustSelfSigned: boolean;
  customCaPem: string | null;
  bindDn: string | null;
  baseDn: string | null;
  pageSize: number;
  readOnly: boolean;
}

export interface ServerInfo {
  roots: string[];
  namingContexts: string[];
  subschemaDn: string | null;
  vendorName: string | null;
  vendorVersion: string | null;
  isActiveDirectory: boolean;
  supportsPagedResults: boolean;
}

export interface TreeNode {
  dn: string;
  rdn: string;
  objectClasses: string[];
  hasChildren: boolean;
  isReferral: boolean;
  iconType: string;
}

export interface PageResult {
  nodes: TreeNode[];
  nextCookie: string | null;
  hasMore: boolean;
  sizeLimitExceeded: boolean;
}

export type RawValue = { kind: 'text'; data: string } | { kind: 'binary'; data: number[] };

export interface AttributeValue {
  raw: RawValue;
  displayText: string;
  decodedHint: string | null;
}

export interface LdapAttribute {
  name: string;
  values: AttributeValue[];
  isOperational: boolean;
  isBinary: boolean;
  isReadonly: boolean;
  mustContain: boolean;
}

export type AttrModOp = 'add' | 'delete' | 'replace';

export interface AttrMod {
  op: AttrModOp;
  name: string;
  values: RawValue[];
}

export interface LdifAttr {
  name: string;
  values: RawValue[];
}

export type SearchScope = 'base' | 'oneLevel' | 'subtree';

export interface SearchRequest {
  baseDn: string;
  scope: SearchScope;
  filter: string;
  attributes: string[];
  maxResults: number;
}

export interface SearchHit {
  dn: string;
  attributes: Record<string, string[]>;
}

export interface SearchSummary {
  count: number;
  truncated: boolean;
  cancelled: boolean;
  elapsedMs: number;
}

export type SearchEvent =
  { type: 'batch'; hits: SearchHit[] } | { type: 'done'; summary: SearchSummary };

export interface SavedSearch {
  id: string;
  connectionId: string;
  name: string;
  baseDn: string;
  scope: SearchScope;
  filter: string;
  attributes: string[];
}

export type ObjectClassKind = 'abstract' | 'structural' | 'auxiliary';

export interface ObjectClassDef {
  oid: string;
  names: string[];
  description: string | null;
  superiors: string[];
  kind: ObjectClassKind;
  must: string[];
  may: string[];
  obsolete: boolean;
}

export interface AttributeTypeDef {
  oid: string;
  names: string[];
  description: string | null;
  superior: string | null;
  syntaxOid: string | null;
  singleValue: boolean;
  noUserModification: boolean;
  usage: string;
  obsolete: boolean;
}

export interface ResolvedClassSchema {
  mustAttributes: string[];
  mayAttributes: string[];
}

export interface SchemaOverview {
  objectClasses: ObjectClassDef[];
  attributeTypes: AttributeTypeDef[];
}

export type ChangeKind = 'add' | 'delete' | 'modify' | 'modDn';

export interface PlannedChange {
  index: number;
  dn: string;
  kind: ChangeKind;
  changeLdif: string;
  beforeLdif: string | null;
  afterLdif: string | null;
  conflict: string | null;
}

export interface ImportPlanView {
  planId: string;
  fileName: string;
  records: PlannedChange[];
  conflictCount: number;
}

export interface ApplyFailure {
  index: number;
  dn: string;
  message: string;
}

export interface ApplyReport {
  applied: number;
  skipped: number;
  failed: ApplyFailure | null;
  auditIds: number[];
}

export interface AuditLogEntry {
  id: number;
  timestampUtc: string;
  connectionId: string;
  targetDn: string;
  operation: string;
  diffLdif: string;
  undoAvailable: boolean;
  undone: boolean;
}

export interface ExportSummary {
  path: string;
  count: number;
}

export interface DnParts {
  rdnAttr: string;
  rdnValue: string;
  parentDn: string | null;
}

export interface CmdError {
  kind: string;
  message: string;
  code: number | null;
}

export interface MenuItem {
  label: string;
  shortcut?: string;
  danger?: boolean;
  disabled?: boolean;
  action: () => void;
}
