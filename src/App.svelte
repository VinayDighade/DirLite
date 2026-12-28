<script lang="ts">
  import { onMount } from 'svelte';
  import {
    BookOpen,
    History,
    LayoutGrid,
    LoaderCircle,
    Lock,
    LockOpen,
    Monitor,
    Moon,
    Pencil,
    Plug,
    Plus,
    Search,
    Sun,
    Trash2,
    X,
  } from '@lucide/svelte';
  import AuditDrawer from './lib/components/AuditDrawer.svelte';
  import CommandPalette, { type PaletteCommand } from './lib/components/CommandPalette.svelte';
  import ConfirmDialog from './lib/components/ConfirmDialog.svelte';
  import ConnectModal from './lib/components/ConnectModal.svelte';
  import ContextMenu from './lib/components/ContextMenu.svelte';
  import DeleteConfirmModal from './lib/components/DeleteConfirmModal.svelte';
  import EntryEditor from './lib/components/EntryEditor.svelte';
  import EntryView from './lib/components/EntryView.svelte';
  import LdifImportModal from './lib/components/LdifImportModal.svelte';
  import NewEntryModal from './lib/components/NewEntryModal.svelte';
  import QuickSwitch from './lib/components/QuickSwitch.svelte';
  import RenameModal from './lib/components/RenameModal.svelte';
  import SchemaModal from './lib/components/SchemaModal.svelte';
  import SearchDrawer from './lib/components/SearchDrawer.svelte';
  import SidebarTree from './lib/components/SidebarTree.svelte';
  import { api, toCmdError } from './lib/ipc';
  import { workspace } from './lib/state.svelte';
  import { getThemeMode, nextThemeMode, setThemeMode } from './lib/theme';
  import type {
    ApplyReport,
    ConnectionProfile,
    ImportPlanView,
    MenuItem,
    SavedSearch,
  } from './lib/types';
  import { MOD_LABEL, copyText, modKey } from './lib/util';

  let editing = $state<{ profile: ConnectionProfile | null } | null>(null);
  let menu = $state<{ x: number; y: number; items: MenuItem[] } | null>(null);
  let confirmUnlock = $state<ConnectionProfile | null>(null);
  let confirmDeleteProfile = $state<ConnectionProfile | null>(null);
  let connectError = $state<{ profile: ConnectionProfile; message: string } | null>(null);
  let quickSwitchOpen = $state(false);
  let paletteOpen = $state(false);
  let schemaOpen = $state(false);
  let search = $state<{ preset: SavedSearch | null } | null>(null);
  let auditOpen = $state(false);
  let editingDn = $state<string | null>(null);
  let newEntryParent = $state<string | null>(null);
  let renameDn = $state<string | null>(null);
  let deleteDn = $state<string | null>(null);
  let importPlan = $state.raw<ImportPlanView | null>(null);
  let savedSearches = $state<SavedSearch[]>([]);
  let toast = $state<string | null>(null);
  let sidebarWidth = $state(300);
  let includeOperational = $state(false);
  let refreshKey = $state(0);
  let themeMode = $state(getThemeMode());
  let toastTimer: ReturnType<typeof setTimeout> | undefined;

  const ThemeIcon = $derived(themeMode === 'dark' ? Moon : themeMode === 'light' ? Sun : Monitor);

  function cycleTheme() {
    themeMode = nextThemeMode(themeMode);
    setThemeMode(themeMode);
  }

  const tab = $derived(workspace.active);
  const connected = $derived(tab?.status === 'connected');
  const selectedNode = $derived(
    tab?.selectedDn ? (tab.tree.nodes[tab.selectedDn]?.node ?? null) : null,
  );
  const openStatuses = $derived(
    Object.fromEntries(workspace.tabs.map((t) => [t.profile.id, t.status])),
  );
  const modalOpen = $derived(
    editing !== null ||
      confirmUnlock !== null ||
      confirmDeleteProfile !== null ||
      connectError !== null ||
      quickSwitchOpen ||
      menu !== null ||
      paletteOpen ||
      schemaOpen ||
      search !== null ||
      auditOpen ||
      editingDn !== null ||
      newEntryParent !== null ||
      renameDn !== null ||
      deleteDn !== null ||
      importPlan !== null,
  );

  let lastActiveTabId = $state<string | null>(null);

  $effect(() => {
    const id = workspace.activeId;
    if (id !== lastActiveTabId) {
      lastActiveTabId = id;
      editingDn = null;
      newEntryParent = null;
      renameDn = null;
      deleteDn = null;
      const stalePlanId = importPlan?.planId;
      if (stalePlanId) void api.discardImportPlan(stalePlanId).catch(() => undefined);
      importPlan = null;
      auditOpen = false;
      schemaOpen = false;
    }
  });

  onMount(() => {
    workspace.loadProfiles().catch((e) => showToast(toCmdError(e).message));
  });

  function showToast(message: string) {
    toast = message;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (toast = null), 5000);
  }

  function entryCount(n: number): string {
    return n === 1 ? '1 entry' : `${n} entries`;
  }

  function copyDn(dn: string) {
    copyText(dn)
      .then(() => showToast('DN copied'))
      .catch((e) => showToast(String(e)));
  }

  /** UI-side guard; the Rust backend enforces the lock again for every write (G3.6). */
  function guardWritable(): boolean {
    if (!tab || !connected) return false;
    if (tab.profile.readOnly) {
      showToast(`‘${tab.profile.name}’ is locked in Read-Only mode`);
      return false;
    }
    return true;
  }

  function isReferral(dn: string | null): boolean {
    return !!dn && (tab?.tree.nodes[dn]?.node.isReferral ?? false);
  }

  function requestLockToggle(profile: ConnectionProfile) {
    if (profile.readOnly) {
      confirmUnlock = profile;
    } else {
      workspace.setReadOnly(profile.id, true).catch((e) => showToast(toCmdError(e).message));
    }
  }

  async function unlockConfirmed() {
    const profile = confirmUnlock;
    confirmUnlock = null;
    if (!profile) return;
    try {
      await workspace.setReadOnly(profile.id, false);
      showToast(`‘${profile.name}’ is now writable`);
    } catch (e) {
      showToast(toCmdError(e).message);
    }
  }

  async function deleteProfileConfirmed() {
    const profile = confirmDeleteProfile;
    confirmDeleteProfile = null;
    if (!profile) return;
    try {
      await workspace.close(profile.id);
      await api.deleteProfile(profile.id);
      workspace.removeProfile(profile.id);
    } catch (e) {
      showToast(toCmdError(e).message);
    }
  }

  async function openProfile(profileId: string): Promise<string | null> {
    const err = await workspace.open(profileId);
    if (err) {
      const profile = workspace.profiles.find((p) => p.id === profileId);
      if (profile) connectError = { profile, message: err };
      else showToast(err);
    }
    return err;
  }

  async function onSaved(profile: ConnectionProfile, connectNow: boolean): Promise<string | null> {
    workspace.upsertProfile(profile);
    if (!connectNow) {
      editing = null;
      return null;
    }
    const err = await workspace.open(profile.id);
    if (err) return err;
    editing = null;
    return null;
  }

  function openTabMenu(profileId: string, name: string, e: MouseEvent) {
    e.preventDefault();
    menu = {
      x: e.clientX,
      y: e.clientY,
      items: [
        { label: `Reconnect ${name}`, action: () => void workspace.reconnect(profileId) },
        {
          label: 'Close tab',
          shortcut: `${MOD_LABEL}⇧W`,
          action: () => void workspace.close(profileId),
        },
      ],
    };
  }

  function startEdit(dn: string | null) {
    if (!dn || isReferral(dn) || !guardWritable()) return;
    editingDn = dn;
  }

  function startNewEntry(parent: string | null) {
    if (!parent || isReferral(parent) || !guardWritable()) return;
    newEntryParent = parent;
  }

  function startRename(dn: string | null) {
    if (!dn || isReferral(dn) || !guardWritable()) return;
    renameDn = dn;
  }

  function startDelete(dn: string | null) {
    if (!dn || isReferral(dn) || !guardWritable()) return;
    deleteDn = dn;
  }

  async function exportLdif(dn: string | null, subtree: boolean) {
    if (!tab || !dn || isReferral(dn)) return;
    try {
      const result = await api.exportLdif(tab.profile.id, dn, subtree);
      if (result) showToast(`Exported ${entryCount(result.count)} to ${result.path}`);
    } catch (e) {
      showToast(toCmdError(e).message);
    }
  }

  async function startImport() {
    if (!tab || !connected) return;
    try {
      const plan = await api.importLdifDryRun(tab.profile.id);
      if (plan) importPlan = plan;
    } catch (e) {
      showToast(toCmdError(e).message);
    }
  }

  function refreshExpandedTree() {
    if (!tab) return;
    const tree = tab.tree;
    const expanded = Object.entries(tree.nodes)
      .filter(([, entry]) => entry.expanded)
      .map(([dn]) => dn);
    void (async () => {
      for (const dn of expanded) await tree.refresh(dn);
    })();
    refreshKey += 1;
  }

  function onImportApplied(report: ApplyReport) {
    importPlan = null;
    const parts = [`Applied ${report.applied}`];
    if (report.skipped) parts.push(`skipped ${report.skipped}`);
    if (report.failed)
      parts.push(
        `failed at #${report.failed.index + 1} (${report.failed.dn}): ${report.failed.message}`,
      );
    showToast(parts.join(' · '));
    refreshExpandedTree();
  }

  function onCreated(dn: string) {
    const parent = newEntryParent;
    newEntryParent = null;
    if (tab && parent) void tab.tree.refresh(parent);
    workspace.select(dn);
    showToast('Entry created');
  }

  async function onRenamed(newDn: string) {
    const old = renameDn;
    renameDn = null;
    if (!tab || !old) return;
    const oldParent = tab.tree.parentOf(old);
    tab.tree.detach(old);
    if (oldParent) void tab.tree.refresh(oldParent);
    const parts = await api.describeDn(newDn).catch(() => null);
    if (parts?.parentDn && parts.parentDn !== oldParent && tab.tree.nodes[parts.parentDn]) {
      void tab.tree.refresh(parts.parentDn);
    }
    workspace.select(newDn);
    showToast('Entry renamed');
  }

  function onDeleted(count: number) {
    const dn = deleteDn;
    deleteDn = null;
    if (!tab || !dn) return;
    const parent = tab.tree.parentOf(dn);
    tab.tree.detach(dn);
    if (parent) void tab.tree.refresh(parent);
    workspace.select(parent);
    showToast(`Deleted ${entryCount(count)}`);
  }

  function openPalette() {
    paletteOpen = true;
    if (tab && connected) {
      api
        .listSavedSearches(tab.profile.id)
        .then((list) => (savedSearches = list))
        .catch(() => (savedSearches = []));
    } else {
      savedSearches = [];
    }
  }

  function openTreeMenu(dn: string, x: number, y: number) {
    const locked = tab?.profile.readOnly ?? true;
    const referral = isReferral(dn);
    menu = {
      x,
      y,
      items: [
        {
          label: 'New child entry…',
          disabled: locked || referral,
          action: () => startNewEntry(dn),
        },
        { label: 'Copy DN', shortcut: `${MOD_LABEL}⇧C`, action: () => copyDn(dn) },
        { label: 'Refresh children', shortcut: 'F5', action: () => void tab?.tree.refresh(dn) },
        {
          label: 'Rename / Move…',
          shortcut: 'F2',
          disabled: locked || referral,
          action: () => startRename(dn),
        },
        {
          label: 'Export entry as LDIF…',
          disabled: referral,
          action: () => void exportLdif(dn, false),
        },
        {
          label: 'Export subtree as LDIF…',
          shortcut: `${MOD_LABEL}⇧E`,
          disabled: referral,
          action: () => void exportLdif(dn, true),
        },
        {
          label: 'Delete…',
          shortcut: 'Del',
          danger: true,
          disabled: locked || referral,
          action: () => startDelete(dn),
        },
      ],
    };
  }

  function paletteCommands(): PaletteCommand[] {
    const commands: PaletteCommand[] = workspace.profiles.map((p) => ({
      id: `conn:${p.id}`,
      group: 'Connections',
      label: `Open ${p.name}`,
      hint: `${p.host}:${p.port}`,
      run: () => void openProfile(p.id),
    }));
    commands.push({
      id: 'new-connection',
      group: 'Actions',
      label: 'New connection',
      hint: `${MOD_LABEL}N`,
      run: () => (editing = { profile: null }),
    });
    const current = tab;
    if (current && current.status === 'connected') {
      const selected = current.selectedDn;
      commands.push(
        {
          id: 'search',
          group: 'Actions',
          label: 'Search directory',
          hint: `${MOD_LABEL}⇧F`,
          run: () => (search = { preset: null }),
        },
        {
          id: 'import',
          group: 'Actions',
          label: 'Import LDIF (dry run)…',
          hint: `${MOD_LABEL}I`,
          run: () => void startImport(),
        },
        {
          id: 'audit',
          group: 'Actions',
          label: 'Audit log & undo',
          hint: `${MOD_LABEL}⇧A`,
          run: () => (auditOpen = true),
        },
        {
          id: 'schema',
          group: 'Actions',
          label: 'Open schema browser',
          hint: `${MOD_LABEL}⇧S`,
          run: () => (schemaOpen = true),
        },
        {
          id: 'lock',
          group: 'Actions',
          label: current.profile.readOnly
            ? 'Unlock connection for writing'
            : 'Lock connection (read-only)',
          hint: `${MOD_LABEL}L`,
          run: () => requestLockToggle(current.profile),
        },
        {
          id: 'operational',
          group: 'Actions',
          label: includeOperational ? 'Hide operational attributes' : 'Show operational attributes',
          hint: `${MOD_LABEL}⇧O`,
          run: () => (includeOperational = !includeOperational),
        },
        {
          id: 'close-tab',
          group: 'Actions',
          label: `Close ${current.profile.name}`,
          hint: `${MOD_LABEL}⇧W`,
          run: () => void workspace.close(current.profile.id),
        },
      );
      if (selected) {
        const ro = current.profile.readOnly;
        commands.push(
          {
            id: 'edit',
            group: 'Entry',
            label: 'Edit entry',
            hint: ro ? `${MOD_LABEL}E · Read-only` : `${MOD_LABEL}E`,
            disabled: ro,
            run: () => startEdit(selected),
          },
          {
            id: 'new-child',
            group: 'Entry',
            label: 'New child entry…',
            hint: ro ? 'Read-only' : undefined,
            disabled: ro,
            run: () => startNewEntry(selected),
          },
          {
            id: 'rename',
            group: 'Entry',
            label: 'Rename / move…',
            hint: ro ? 'F2 · Read-only' : 'F2',
            disabled: ro,
            run: () => startRename(selected),
          },
          {
            id: 'export-subtree',
            group: 'Entry',
            label: 'Export subtree as LDIF…',
            hint: `${MOD_LABEL}⇧E`,
            run: () => void exportLdif(selected, true),
          },
          {
            id: 'delete',
            group: 'Entry',
            label: 'Delete entry…',
            hint: ro ? 'Read-only' : undefined,
            disabled: ro,
            run: () => startDelete(selected),
          },
          {
            id: 'copy-dn',
            group: 'Entry',
            label: 'Copy DN',
            hint: `${MOD_LABEL}⇧C`,
            run: () => copyDn(selected),
          },
        );
      }
      for (const saved of savedSearches) {
        commands.push({
          id: `saved:${saved.id}`,
          group: 'Saved searches',
          label: `Search: ${saved.name}`,
          hint: saved.filter,
          run: () => (search = { preset: saved }),
        });
      }
      for (const dn of current.recentDns) {
        commands.push({
          id: `recent:${dn}`,
          group: 'Recent',
          label: dn,
          run: () => workspace.select(dn),
        });
      }
    }
    return commands;
  }

  function startResize(e: PointerEvent) {
    const startX = e.clientX;
    const startWidth = sidebarWidth;
    const move = (ev: PointerEvent) => {
      sidebarWidth = Math.min(560, Math.max(220, startWidth + ev.clientX - startX));
    };
    const up = () => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up);
  }

  function onGlobalKeydown(e: KeyboardEvent) {
    if (modalOpen || !modKey(e)) return;
    const key = e.key.toLowerCase();
    const selected = tab?.selectedDn ?? null;
    const handled = (): void => e.preventDefault();
    if (key === 'k') {
      handled();
      openPalette();
    } else if (key === 'n' && !e.shiftKey) {
      handled();
      editing = { profile: null };
    } else if (key === 'w' && e.shiftKey && tab) {
      handled();
      void workspace.close(tab.profile.id);
    } else if (/^[1-9]$/.test(e.key)) {
      const target = workspace.tabs[Number(e.key) - 1];
      if (target) {
        handled();
        workspace.activeId = target.profile.id;
      }
    } else if (key === 'l' && tab) {
      handled();
      requestLockToggle(tab.profile);
    } else if (!connected) {
      return;
    } else if (key === 'f' && !e.shiftKey) {
      handled();
      document.getElementById('tree-filter')?.focus();
    } else if (key === 'f' && e.shiftKey) {
      handled();
      search = { preset: null };
    } else if (key === 's' && e.shiftKey) {
      handled();
      schemaOpen = true;
    } else if (key === 'c' && e.shiftKey && selected) {
      handled();
      copyDn(selected);
    } else if (key === 'o' && e.shiftKey) {
      handled();
      includeOperational = !includeOperational;
    } else if (key === 'e' && !e.shiftKey && selected) {
      handled();
      startEdit(selected);
    } else if (key === 'e' && e.shiftKey && selected) {
      handled();
      void exportLdif(selected, true);
    } else if (key === 'i' && !e.shiftKey) {
      handled();
      void startImport();
    } else if (key === 'a' && e.shiftKey) {
      handled();
      auditOpen = true;
    }
  }
</script>

<svelte:window onkeydown={onGlobalKeydown} />

<div class="flex h-full flex-col">
  <header class="flex h-10 shrink-0 items-center gap-1 border-b border-line bg-chrome px-2">
    <button
      type="button"
      class="btn btn-ghost px-1.5 {tab === null ? 'border-line bg-elevated text-fg' : ''}"
      aria-label="All saved connections"
      title="All Connections"
      onclick={() => (workspace.activeId = null)}
    >
      <LayoutGrid size={14} />
    </button>
    <div class="mx-0.5 h-4 w-px bg-line" aria-hidden="true"></div>
    <nav class="flex min-w-0 flex-1 items-center gap-1 overflow-x-auto" aria-label="Connections">
      {#each workspace.tabs as t (t.profile.id)}
        <div
          class="group flex shrink-0 items-center {t.profile.id === workspace.activeId
            ? 'rounded-t-sm border-x border-t-2 border-line border-t-accent bg-surface'
            : 'rounded-sm bg-elevated/50 text-muted hover:text-fg'}"
        >
          <button
            type="button"
            class="flex items-center gap-1.5 px-2 py-1"
            oncontextmenu={(e) => openTabMenu(t.profile.id, t.profile.name, e)}
            onclick={() => (workspace.activeId = t.profile.id)}
          >
            <span
              class="h-2 w-2 rounded-full {t.status === 'connected'
                ? 'bg-ok'
                : t.status === 'connecting'
                  ? 'bg-warn'
                  : 'bg-danger'}"
            ></span>
            <span class="max-w-44 truncate">{t.profile.name}</span>
            {#if t.profile.readOnly}<Lock size={12} class="text-ok" />{/if}
          </button>
          <button
            type="button"
            class="mr-1 rounded p-0.5 opacity-0 hover:bg-elevated group-hover:opacity-100"
            aria-label="Close {t.profile.name}"
            onclick={() => workspace.close(t.profile.id)}
          >
            <X size={12} />
          </button>
        </div>
      {/each}
      <button
        type="button"
        class="btn btn-ghost px-1.5"
        aria-label="Open or switch saved connection"
        aria-expanded={quickSwitchOpen}
        title="Open saved connection or new ({MOD_LABEL}N)"
        onclick={() => {
          if (workspace.profiles.length > 0) quickSwitchOpen = !quickSwitchOpen;
          else editing = { profile: null };
        }}
      >
        <Plus size={14} />
      </button>
    </nav>
    <button type="button" class="btn" title="Command palette ({MOD_LABEL}K)" onclick={openPalette}>
      <Search size={14} /> <span class="kbd">{MOD_LABEL}K</span>
    </button>
    {#if tab}
      <button
        type="button"
        class="btn"
        disabled={!connected}
        title="Search ({MOD_LABEL}⇧F)"
        aria-label="Search"
        onclick={() => (search = { preset: null })}
      >
        <Search size={14} /> <span class="max-[1100px]:hidden">Search</span>
      </button>
      <button
        type="button"
        class="btn"
        disabled={!connected}
        title="Schema ({MOD_LABEL}⇧S)"
        aria-label="Schema"
        onclick={() => (schemaOpen = true)}
      >
        <BookOpen size={14} /> <span class="max-[1100px]:hidden">Schema</span>
      </button>
      <button
        type="button"
        class="btn btn-ghost px-1.5"
        disabled={!connected}
        aria-label="Audit log"
        title="Audit log ({MOD_LABEL}⇧A)"
        onclick={() => (auditOpen = true)}
      >
        <History size={14} />
      </button>
    {/if}
    <button
      type="button"
      class="btn btn-ghost px-1.5"
      title="Theme: {themeMode}"
      aria-label="Theme: {themeMode}. Change theme"
      onclick={cycleTheme}
    >
      <ThemeIcon size={14} />
    </button>
    {#if tab}
      <div class="mx-1 h-4 w-px bg-line" aria-hidden="true"></div>
      <button
        type="button"
        class="btn rounded-full {tab.profile.readOnly
          ? 'border-ok/40 bg-ok/10 text-ok'
          : 'border-warn/40 bg-warn/10 text-warn'}"
        title="Read-Only Lock ({MOD_LABEL}L)"
        aria-pressed={tab.profile.readOnly}
        onclick={() => tab && requestLockToggle(tab.profile)}
      >
        {#if tab.profile.readOnly}<Lock size={14} /> Read-only{:else}<LockOpen size={14} /> Writable{/if}
      </button>
    {/if}
  </header>

  {#if !tab}
    <section class="mx-auto flex w-full max-w-2xl flex-1 flex-col gap-3 overflow-auto p-8">
      <div class="flex items-center justify-between">
        <h1 class="text-lg font-semibold">Connections</h1>
        <button type="button" class="btn btn-primary" onclick={() => (editing = { profile: null })}>
          <Plus size={14} /> New connection
        </button>
      </div>
      {#if workspace.profiles.length === 0}
        <p class="text-muted">
          No saved connections yet. Create one to start browsing a directory.
        </p>
      {/if}
      {#each workspace.profiles as p (p.id)}
        <div class="flex items-center gap-3 rounded-lg border border-line px-3 py-2">
          <div class="min-w-0 flex-1">
            <div class="flex items-center gap-1.5 font-medium">
              {p.name}
              {#if p.readOnly}<Lock size={12} class="text-muted" />{/if}
            </div>
            <div class="truncate text-xs text-muted">
              {p.security} · {p.host}:{p.port}{p.bindDn ? ` · ${p.bindDn}` : ' · anonymous'}
            </div>
          </div>
          <button
            type="button"
            class="btn"
            disabled={workspace.connectingId === p.id}
            onclick={() => void openProfile(p.id)}
          >
            {#if workspace.connectingId === p.id}
              <LoaderCircle size={14} class="animate-spin" /> Connecting…
            {:else}
              <Plug size={14} /> {openStatuses[p.id] ? 'Open' : 'Connect'}
            {/if}
          </button>
          <button
            type="button"
            class="btn btn-ghost"
            aria-label="Edit {p.name}"
            onclick={() => (editing = { profile: p })}
          >
            <Pencil size={14} />
          </button>
          <button
            type="button"
            class="btn btn-ghost"
            aria-label="Delete {p.name}"
            onclick={() => (confirmDeleteProfile = p)}
          >
            <Trash2 size={14} />
          </button>
        </div>
      {/each}
    </section>
  {:else}
    <div class="flex min-h-0 flex-1">
      <aside
        class="flex shrink-0 flex-col border-r border-line bg-sidebar"
        style="width: {sidebarWidth}px"
      >
        <div class="min-h-0 flex-1">
          {#if tab.status === 'connected'}
            {#key tab.profile.id}
              <SidebarTree
                tree={tab.tree}
                selectedDn={tab.selectedDn}
                onselect={(dn) => workspace.select(dn)}
                onopenmenu={openTreeMenu}
                onrename={startRename}
                ondelete={startDelete}
              />
            {/key}
          {:else if tab.status === 'connecting'}
            <p class="p-4 text-muted">Connecting to {tab.profile.host}…</p>
          {:else}
            <div class="flex flex-col gap-2 p-4">
              <p class="selectable text-danger">{tab.error}</p>
              <div class="flex gap-2">
                <button
                  type="button"
                  class="btn"
                  onclick={() => tab && workspace.reconnect(tab.profile.id)}
                >
                  Retry
                </button>
                <button
                  type="button"
                  class="btn"
                  onclick={() => tab && (editing = { profile: tab.profile })}
                >
                  Edit connection
                </button>
              </div>
            </div>
          {/if}
        </div>
        {#if tab.server}
          <div
            class="truncate border-t border-line bg-chrome px-3 py-1.5 font-mono text-[11px] text-subtle"
          >
            {tab.server.vendorName ?? 'LDAP'}{tab.server.supportsPagedResults ? ' · Paged' : ''} · {tab
              .tree.rows.length} rows shown
          </div>
        {/if}
      </aside>
      <button
        type="button"
        class="w-1 shrink-0 cursor-col-resize hover:bg-accent/40"
        aria-label="Resize sidebar"
        onpointerdown={startResize}
      ></button>
      <main class="min-w-0 flex-1 overflow-hidden">
        {#if tab.status === 'connected' && tab.server && tab.server.roots.length === 0}
          <p class="p-4 text-warn">
            No naming contexts advertised — set a Base DN in the connection settings.
          </p>
        {:else if tab.status === 'connected' && editingDn}
          {#key `${tab.profile.id}|${editingDn}`}
            <EntryEditor
              connId={tab.profile.id}
              dn={editingDn}
              readOnly={tab.profile.readOnly}
              onclose={() => (editingDn = null)}
              onsaved={() => {
                editingDn = null;
                refreshKey += 1;
              }}
              onnotify={showToast}
            />
          {/key}
        {:else if tab.status === 'connected' && tab.selectedDn}
          {#key `${tab.profile.id}|${tab.selectedDn}`}
            <EntryView
              connId={tab.profile.id}
              dn={tab.selectedDn}
              node={selectedNode}
              readOnly={tab.profile.readOnly}
              {refreshKey}
              {includeOperational}
              ontoggleoperational={() => (includeOperational = !includeOperational)}
              onnotify={showToast}
              onedit={() => startEdit(tab?.selectedDn ?? null)}
              onopen={(dn) => workspace.select(dn)}
            />
          {/key}
        {:else if tab.server}
          <p class="p-4 text-muted">
            {tab.server.vendorName ?? 'LDAP server'} · {tab.server.namingContexts.length} naming context(s).
            Select an entry in the tree, or press <span class="kbd">{MOD_LABEL}K</span>.
          </p>
        {/if}
      </main>
    </div>
  {/if}
</div>

{#if quickSwitchOpen}
  <QuickSwitch
    profiles={workspace.profiles}
    {openStatuses}
    connectingId={workspace.connectingId}
    onopen={(id) => void openProfile(id)}
    onedit={(p) => (editing = { profile: p })}
    onnew={() => (editing = { profile: null })}
    onclose={() => (quickSwitchOpen = false)}
  />
{/if}
{#if connectError}
  <div class="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-4">
    <div
      class="panel w-[460px] max-w-[calc(100vw-32px)] p-4"
      role="alertdialog"
      aria-modal="true"
      aria-labelledby="conn-err-title"
    >
      <h2 id="conn-err-title" class="mb-2 text-[14px] font-semibold text-danger">
        Could not connect to ‘{connectError.profile.name}’
      </h2>
      <p
        class="selectable mb-4 rounded-[6px] border border-danger/30 bg-danger/10 p-3 font-mono text-[12px] text-danger"
      >
        {connectError.message}
      </p>
      <div class="flex justify-end gap-2">
        <button type="button" class="btn" onclick={() => (connectError = null)}>Close</button>
        <button
          type="button"
          class="btn"
          onclick={() => {
            const profile = connectError?.profile;
            connectError = null;
            if (profile) editing = { profile };
          }}
        >
          Edit connection
        </button>
        <button
          type="button"
          class="btn btn-primary"
          onclick={() => {
            const id = connectError?.profile.id;
            connectError = null;
            if (id) void openProfile(id);
          }}
        >
          Retry
        </button>
      </div>
    </div>
  </div>
{/if}
{#if editing}
  <ConnectModal profile={editing.profile} onclose={() => (editing = null)} onsaved={onSaved} />
{/if}
{#if menu}
  <ContextMenu x={menu.x} y={menu.y} items={menu.items} onclose={() => (menu = null)} />
{/if}
{#if paletteOpen}
  <CommandPalette
    commands={paletteCommands()}
    onclose={() => (paletteOpen = false)}
    ongotodn={tab && connected ? (dn) => workspace.select(dn) : undefined}
  />
{/if}
{#if schemaOpen && tab}
  <SchemaModal connId={tab.profile.id} onclose={() => (schemaOpen = false)} />
{/if}
{#if search && tab && connected}
  {#key tab.profile.id}
    <SearchDrawer
      connId={tab.profile.id}
      defaultBase={tab.selectedDn ?? tab.server?.roots[0] ?? ''}
      preset={search.preset}
      onselect={(dn) => workspace.select(dn)}
      onclose={() => (search = null)}
      onnotify={showToast}
    />
  {/key}
{/if}
{#if auditOpen && tab}
  <AuditDrawer
    connId={tab.profile.id}
    readOnly={tab.profile.readOnly}
    isActiveDirectory={tab.server?.isActiveDirectory ?? false}
    onclose={() => (auditOpen = false)}
    onundone={refreshExpandedTree}
    onnotify={showToast}
  />
{/if}
{#if newEntryParent && tab}
  <NewEntryModal
    connId={tab.profile.id}
    parentDn={newEntryParent}
    onclose={() => (newEntryParent = null)}
    oncreated={onCreated}
  />
{/if}
{#if renameDn && tab}
  <RenameModal
    connId={tab.profile.id}
    dn={renameDn}
    onclose={() => (renameDn = null)}
    ondone={onRenamed}
  />
{/if}
{#if deleteDn && tab}
  <DeleteConfirmModal
    connId={tab.profile.id}
    dn={deleteDn}
    onclose={() => (deleteDn = null)}
    ondone={onDeleted}
  />
{/if}
{#if importPlan && tab}
  <LdifImportModal
    plan={importPlan}
    readOnly={tab.profile.readOnly}
    onclose={() => (importPlan = null)}
    onapplied={onImportApplied}
  />
{/if}
{#if confirmUnlock}
  <ConfirmDialog
    title="Unlock ‘{confirmUnlock.name}’ for writing?"
    message="Add, modify, rename, delete and LDIF import will be allowed on this connection until you lock it again."
    confirmLabel="Unlock"
    danger
    onconfirm={unlockConfirmed}
    oncancel={() => (confirmUnlock = null)}
  />
{/if}
{#if confirmDeleteProfile}
  <ConfirmDialog
    title="Delete connection ‘{confirmDeleteProfile.name}’?"
    message="The saved profile and its stored password are removed. Directory data is not affected."
    confirmLabel="Delete"
    danger
    onconfirm={deleteProfileConfirmed}
    oncancel={() => (confirmDeleteProfile = null)}
  />
{/if}
{#if toast}
  <div
    class="selectable fixed bottom-4 left-1/2 z-50 max-w-[80vw] -translate-x-1/2 rounded-md border border-line bg-elevated px-3 py-2 text-fg shadow-pop"
    role="status"
  >
    {toast}
  </div>
{/if}
