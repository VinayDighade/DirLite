import { Channel, invoke } from '@tauri-apps/api/core';
import type {
  ApplyReport,
  AttrMod,
  AuditLogEntry,
  CmdError,
  ConnectionProfile,
  DnParts,
  ExportSummary,
  ImportPlanView,
  LdapAttribute,
  LdifAttr,
  PageResult,
  ResolvedClassSchema,
  SavedSearch,
  SchemaOverview,
  SearchEvent,
  SearchRequest,
  SearchSummary,
  ServerInfo,
} from './types';

export function toCmdError(e: unknown): CmdError {
  if (typeof e === 'object' && e !== null && 'kind' in e && 'message' in e) {
    const err = e as { kind: unknown; message: unknown; code?: unknown };
    return {
      kind: String(err.kind),
      message: String(err.message),
      code: typeof err.code === 'number' ? err.code : null,
    };
  }
  return { kind: 'unknown', message: e instanceof Error ? e.message : String(e), code: null };
}

export function formatWriteError(e: unknown): string {
  const err = toCmdError(e);
  return err.kind === 'writeOutcomeUnknown'
    ? 'The connection dropped while saving; the outcome is unknown. Refresh and verify the directory state before retrying.'
    : err.message;
}

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (e) {
    throw toCmdError(e);
  }
}

export const api = {
  // Phase 1
  listProfiles: () => call<ConnectionProfile[]>('list_profiles'),
  saveProfile: (profile: ConnectionProfile, password: string | null) =>
    call<ConnectionProfile>('save_profile', { profile, password }),
  deleteProfile: (profileId: string) => call<void>('delete_profile', { profileId }),
  testConnection: (profile: ConnectionProfile, password: string | null) =>
    call<ServerInfo>('test_connection', { profile, password }),
  connect: (profileId: string) => call<ServerInfo>('connect', { profileId }),
  disconnect: (profileId: string) => call<void>('disconnect', { profileId }),
  setReadOnly: (profileId: string, readOnly: boolean) =>
    call<ConnectionProfile>('set_read_only', { profileId, readOnly }),
  fetchChildren: (connId: string, parentDn: string, cookie: string | null) =>
    call<PageResult>('fetch_children', { connId, parentDn, cookie }),
  getEntry: (connId: string, dn: string, includeOperational: boolean) =>
    call<LdapAttribute[]>('get_entry', { connId, dn, includeOperational }),

  // Phase 2
  previewEntryLdif: (dn: string, attributes: LdifAttr[]) =>
    call<string>('preview_entry_ldif', { dn, attributes }),
  previewModifyLdif: (dn: string, mods: AttrMod[]) =>
    call<string>('preview_modify_ldif', { dn, mods }),

  // Phase 3
  getSchemaOverview: (connId: string) => call<SchemaOverview>('get_schema_overview', { connId }),
  getClassSchema: (connId: string, objectClasses: string[]) =>
    call<ResolvedClassSchema>('get_class_schema', { connId, objectClasses }),
  refreshSchema: (connId: string) => call<SchemaOverview>('refresh_schema', { connId }),

  // Phase 4
  searchEntries: (
    connId: string,
    searchId: string,
    request: SearchRequest,
    onEvent: (event: SearchEvent) => void,
  ) => {
    const channel = new Channel<SearchEvent>();
    channel.onmessage = onEvent;
    return call<SearchSummary>('search_entries', { connId, searchId, request, onEvent: channel });
  },
  cancelSearch: (searchId: string) => call<boolean>('cancel_search', { searchId }),
  listSavedSearches: (connId: string) => call<SavedSearch[]>('list_saved_searches', { connId }),
  saveSearch: (search: SavedSearch) => call<SavedSearch>('save_search', { search }),
  deleteSavedSearch: (id: string) => call<void>('delete_saved_search', { id }),
  saveTextFile: (defaultName: string, content: string, kind: 'csv' | 'json' | 'ldif') =>
    call<string | null>('save_text_file', { defaultName, content, kind }),
  modifyEntry: (connId: string, dn: string, mods: AttrMod[], expected?: LdifAttr[]) =>
    call<number>('modify_entry', { connId, dn, mods, expected }),
  createEntry: (
    connId: string,
    parentDn: string,
    rdnAttr: string,
    rdnValue: string,
    attributes: LdifAttr[],
  ) => call<string>('create_entry', { connId, parentDn, rdnAttr, rdnValue, attributes }),
  buildChildDn: (parentDn: string, rdnAttr: string, rdnValue: string) =>
    call<string>('build_child_dn', { parentDn, rdnAttr, rdnValue }),
  describeDn: (dn: string) => call<DnParts>('describe_dn', { dn }),
  countSubtree: (connId: string, dn: string) => call<number>('count_subtree', { connId, dn }),
  deleteEntry: (connId: string, dn: string, expectedCount: number) =>
    call<number>('delete_entry', { connId, dn, expectedCount }),
  renameEntry: (
    connId: string,
    dn: string,
    newRdnAttr: string,
    newRdnValue: string,
    deleteOldRdn: boolean,
    newParent: string | null,
  ) =>
    call<string>('rename_entry', { connId, dn, newRdnAttr, newRdnValue, deleteOldRdn, newParent }),
  exportLdif: (connId: string, baseDn: string, subtree: boolean) =>
    call<ExportSummary | null>('export_ldif', { connId, baseDn, subtree }),
  importLdifDryRun: (connId: string) =>
    call<ImportPlanView | null>('import_ldif_dry_run', { connId }),
  importLdifApply: (planId: string, skipConflicts: boolean) =>
    call<ApplyReport>('import_ldif_apply', { planId, skipConflicts }),
  discardImportPlan: (planId: string) => call<void>('discard_import_plan', { planId }),
  listAudit: (connId: string, limit: number) =>
    call<AuditLogEntry[]>('list_audit', { connId, limit }),
  undoAudit: (connId: string, auditId: number) => call<number>('undo_audit', { connId, auditId }),
};
