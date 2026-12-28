import { api, toCmdError } from './ipc';
import type { ConnectionProfile, SchemaOverview, ServerInfo, TreeNode } from './types';
import { withoutKey } from './util';

export interface NodeEntry {
  node: TreeNode;
  expanded: boolean;
  loading: boolean;
  children: string[] | null;
  nextCookie: string | null;
  hasMore: boolean;
  truncated: boolean;
  error: string | null;
}

export type TreeRow =
  | { kind: 'node'; dn: string; depth: number }
  | { kind: 'more'; parent: string; depth: number }
  | { kind: 'loading'; parent: string; depth: number }
  | { kind: 'truncated'; parent: string; depth: number }
  | { kind: 'error'; parent: string; depth: number; message: string };

function rootNode(dn: string): TreeNode {
  return {
    dn,
    rdn: dn,
    objectClasses: [],
    hasChildren: true,
    isReferral: false,
    iconType: 'domain',
  };
}

function newEntry(node: TreeNode): NodeEntry {
  return {
    node,
    expanded: false,
    loading: false,
    children: null,
    nextCookie: null,
    hasMore: false,
    truncated: false,
    error: null,
  };
}

/** Lazily loaded DIT of one connection, flattened into virtualizable rows (G4.1). */
export class TreeModel {
  readonly connId: string;
  roots = $state<string[]>([]);
  nodes = $state<Record<string, NodeEntry>>({});
  filter = $state('');
  rows = $derived.by(() => this.flatten());
  private parents: Record<string, string> = {};
  private pendingRefresh = new Set<string>();

  constructor(connId: string) {
    this.connId = connId;
  }

  setRoots(roots: string[]): void {
    const nodes: Record<string, NodeEntry> = {};
    for (const dn of roots) nodes[dn] = newEntry(rootNode(dn));
    this.parents = {};
    this.pendingRefresh.clear();
    this.nodes = nodes;
    this.roots = [...roots];
  }

  parentOf(dn: string): string | null {
    return this.parents[dn] ?? null;
  }

  async toggle(dn: string): Promise<void> {
    const entry = this.nodes[dn];
    if (!entry || entry.node.isReferral || !entry.node.hasChildren) return;
    if (entry.expanded) {
      entry.expanded = false;
      return;
    }
    entry.expanded = true;
    if (entry.children === null) await this.loadPage(dn, null);
  }

  async expand(dn: string): Promise<void> {
    const entry = this.nodes[dn];
    if (entry && !entry.expanded) await this.toggle(dn);
  }

  collapse(dn: string): void {
    const entry = this.nodes[dn];
    if (entry) entry.expanded = false;
  }

  async loadMore(dn: string): Promise<void> {
    const entry = this.nodes[dn];
    if (entry?.nextCookie) await this.loadPage(dn, entry.nextCookie);
  }

  async refresh(dn: string): Promise<void> {
    const entry = this.nodes[dn];
    if (!entry) return;
    if (entry.loading) {
      this.pendingRefresh.add(dn);
      return;
    }
    entry.children = null;
    entry.nextCookie = null;
    entry.hasMore = false;
    entry.truncated = false;
    entry.error = null;
    entry.expanded = true;
    entry.node.hasChildren = true;
    await this.loadPage(dn, null);
  }

  /** Removes a node from its parent's children after a delete or move. */
  detach(dn: string): void {
    const parent = this.parents[dn];
    if (parent) {
      const p = this.nodes[parent];
      if (p?.children) p.children = p.children.filter((c) => c !== dn);
    }
    delete this.nodes[dn];
    delete this.parents[dn];
    this.pendingRefresh.delete(dn);
  }

  private async loadPage(dn: string, cookie: string | null): Promise<void> {
    const entry = this.nodes[dn];
    if (!entry || entry.loading) return;
    entry.loading = true;
    entry.error = null;
    try {
      const page = await api.fetchChildren(this.connId, dn, cookie);
      if (this.nodes[dn] !== entry || this.pendingRefresh.has(dn)) return;
      const append = Boolean(cookie && entry.children);
      const children = append && entry.children ? entry.children : [];
      const seen = new Set(children);
      const added: Record<string, NodeEntry> = {};
      for (const node of page.nodes) {
        const existing = this.nodes[node.dn];
        if (existing) existing.node = node;
        else added[node.dn] = newEntry(node);
        this.parents[node.dn] = dn;
        if (!seen.has(node.dn)) {
          seen.add(node.dn);
          children.push(node.dn);
        }
      }
      Object.assign(this.nodes, added);
      if (!append) entry.children = children;
      entry.nextCookie = page.nextCookie;
      entry.hasMore = page.hasMore;
      entry.truncated = page.sizeLimitExceeded;
      if (!cookie && page.nodes.length === 0) {
        entry.node.hasChildren = false;
        entry.expanded = false;
      }
    } catch (err) {
      if (this.nodes[dn] === entry && !this.pendingRefresh.has(dn))
        entry.error = toCmdError(err).message;
    } finally {
      entry.loading = false;
      if (this.nodes[dn] === entry && this.pendingRefresh.delete(dn)) await this.refresh(dn);
    }
  }

  private flatten(): TreeRow[] {
    const out: TreeRow[] = [];
    const query = this.filter.trim().toLowerCase();
    const cache = new Map<string, boolean>();
    const matches = (dn: string): boolean => {
      const cached = cache.get(dn);
      if (cached !== undefined) return cached;
      const e = this.nodes[dn];
      let ok = !!e && e.node.rdn.toLowerCase().includes(query);
      if (!ok && e?.children) ok = e.children.some(matches);
      cache.set(dn, ok);
      return ok;
    };
    const walk = (dn: string, depth: number): void => {
      const e = this.nodes[dn];
      if (!e) return;
      if (query && !matches(dn)) return;
      out.push({ kind: 'node', dn, depth });
      const open = query ? !!e.children : e.expanded;
      if (!open) return;
      for (const child of e.children ?? []) walk(child, depth + 1);
      if (e.loading) out.push({ kind: 'loading', parent: dn, depth: depth + 1 });
      else if (e.error) out.push({ kind: 'error', parent: dn, depth: depth + 1, message: e.error });
      else if (!query && e.hasMore) out.push({ kind: 'more', parent: dn, depth: depth + 1 });
      else if (!query && e.truncated) out.push({ kind: 'truncated', parent: dn, depth: depth + 1 });
    };
    for (const root of this.roots) walk(root, 0);
    return out;
  }
}

export type TabStatus = 'connecting' | 'connected' | 'error';

export interface ConnectionTab {
  profile: ConnectionProfile;
  server: ServerInfo | null;
  status: TabStatus;
  error: string | null;
  tree: TreeModel;
  selectedDn: string | null;
  recentDns: string[];
}

class Workspace {
  profiles = $state<ConnectionProfile[]>([]);
  tabs = $state<ConnectionTab[]>([]);
  activeId = $state<string | null>(null);
  connectingId = $state<string | null>(null);
  schemas = $state.raw<Record<string, SchemaOverview>>({});
  active = $derived(this.tabs.find((t) => t.profile.id === this.activeId) ?? null);

  async loadProfiles(): Promise<void> {
    this.profiles = await api.listProfiles();
  }

  upsertProfile(profile: ConnectionProfile): void {
    const index = this.profiles.findIndex((p) => p.id === profile.id);
    if (index >= 0) this.profiles[index] = profile;
    else this.profiles.push(profile);
    this.profiles.sort((a, b) => a.name.localeCompare(b.name));
    const tab = this.tabs.find((t) => t.profile.id === profile.id);
    if (tab) tab.profile = profile;
  }

  removeProfile(profileId: string): void {
    this.profiles = this.profiles.filter((p) => p.id !== profileId);
  }

  /**
   * Opens a profile in a tab. If not already open, connects FIRST so failures keep the user
   * on their current page instead of stranding them on an empty error screen.
   */
  async open(profileId: string): Promise<string | null> {
    const existing = this.tabs.find((t) => t.profile.id === profileId);
    if (existing) {
      this.activeId = profileId;
      if (existing.status === 'error') await this.reconnect(profileId);
      return existing.error;
    }
    const profile = this.profiles.find((p) => p.id === profileId);
    if (!profile) return 'Unknown connection profile';
    this.connectingId = profileId;
    try {
      const server = await api.connect(profileId);
      const tree = new TreeModel(profileId);
      tree.setRoots(server.roots);
      this.schemas = withoutKey(this.schemas, profileId);
      this.tabs.push({
        profile,
        server,
        status: 'connected',
        error: null,
        tree,
        selectedDn: null,
        recentDns: [],
      });
      this.activeId = profileId;
      return null;
    } catch (err) {
      return toCmdError(err).message;
    } finally {
      if (this.connectingId === profileId) this.connectingId = null;
    }
  }

  async reconnect(profileId: string): Promise<void> {
    // Always re-read the tab from the proxied array (Section 8.10).
    const tab = this.tabs.find((t) => t.profile.id === profileId);
    if (!tab) return;
    tab.status = 'connecting';
    tab.error = null;
    try {
      const server = await api.connect(profileId);
      tab.server = server;
      tab.status = 'connected';
      tab.tree.setRoots(server.roots);
      this.schemas = withoutKey(this.schemas, profileId);
    } catch (err) {
      tab.status = 'error';
      tab.error = toCmdError(err).message;
    }
  }

  async close(profileId: string): Promise<void> {
    const index = this.tabs.findIndex((t) => t.profile.id === profileId);
    if (index < 0) return;
    this.tabs.splice(index, 1);
    this.schemas = withoutKey(this.schemas, profileId);
    if (this.activeId === profileId) {
      this.activeId = this.tabs[Math.min(index, this.tabs.length - 1)]?.profile.id ?? null;
    }
    await api.disconnect(profileId).catch(() => undefined);
  }

  async setReadOnly(profileId: string, readOnly: boolean): Promise<void> {
    this.upsertProfile(await api.setReadOnly(profileId, readOnly));
  }

  select(dn: string | null): void {
    const tab = this.active;
    if (!tab) return;
    tab.selectedDn = dn;
    if (dn) tab.recentDns = [dn, ...tab.recentDns.filter((d) => d !== dn)].slice(0, 20);
  }

  async loadSchema(connId: string, force = false): Promise<SchemaOverview> {
    const cached = this.schemas[connId];
    if (cached && !force) return cached;
    const overview = force ? await api.refreshSchema(connId) : await api.getSchemaOverview(connId);
    this.schemas = { ...this.schemas, [connId]: overview };
    return overview;
  }
}

export const workspace = new Workspace();
