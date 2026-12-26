<script lang="ts">
  import { onMount } from 'svelte';
  import { RefreshCw, RotateCcw, X } from '@lucide/svelte';
  import ConfirmDialog from './ConfirmDialog.svelte';
  import { api, toCmdError } from '../ipc';
  import type { AuditLogEntry } from '../types';

  interface Props {
    connId: string;
    readOnly: boolean;
    isActiveDirectory: boolean;
    onclose: () => void;
    onundone: () => void;
    onnotify: (message: string) => void;
  }

  let { connId, readOnly, isActiveDirectory, onclose, onundone, onnotify }: Props = $props();

  let entries = $state<AuditLogEntry[]>([]);
  let expanded = $state<number | null>(null);
  let confirmUndo = $state<AuditLogEntry | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);

  onMount(() => {
    void load();
  });

  async function load() {
    loading = true;
    error = null;
    try {
      entries = await api.listAudit(connId, 200);
    } catch (e) {
      error = toCmdError(e).message;
    } finally {
      loading = false;
    }
  }

  function undoMessage(entry: AuditLogEntry): string {
    const base = `Apply the inverse of ${entry.operation} on\n${entry.targetDn}\n\nThe undo is refused if the entry changed since.`;
    return isActiveDirectory && entry.operation.endsWith('DELETE')
      ? `${base}\n\nActive Directory assigns a new objectSid/objectGUID to re-created entries; use the AD Recycle Bin for a full restore.`
      : base;
  }

  async function undoConfirmed() {
    const entry = confirmUndo;
    confirmUndo = null;
    if (!entry) return;
    try {
      await api.undoAudit(connId, entry.id);
      onnotify('Change undone');
      onundone();
      await load();
    } catch (e) {
      error = toCmdError(e).message;
    }
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && !confirmUndo) {
      e.preventDefault();
      onclose();
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

<aside
  class="fixed inset-y-0 right-0 z-30 flex w-[520px] max-w-full flex-col border-l border-zinc-300 bg-white shadow-2xl dark:border-zinc-700 dark:bg-zinc-950"
  aria-label="Audit log"
>
  <header class="flex items-center gap-2 border-b border-zinc-200 px-3 py-2 dark:border-zinc-800">
    <h2 class="flex-1 text-sm font-semibold">Audit log</h2>
    <button type="button" class="btn btn-ghost px-1.5" aria-label="Reload audit log" onclick={load}>
      <RefreshCw size={14} class={loading ? 'animate-spin' : ''} />
    </button>
    <button type="button" class="btn btn-ghost px-1.5" aria-label="Close audit log" onclick={onclose}><X size={14} /></button>
  </header>
  {#if error}<p class="selectable px-3 py-2 text-red-600">{error}</p>{/if}
  <ul class="min-h-0 flex-1 overflow-auto">
    {#each entries as entry (entry.id)}
      <li class="border-b border-zinc-100 px-3 py-2 dark:border-zinc-800/60">
        <div class="flex items-center gap-2">
          <button type="button" class="min-w-0 flex-1 text-left" onclick={() => (expanded = expanded === entry.id ? null : entry.id)}>
            <span class="badge bg-zinc-100 text-zinc-700 dark:bg-zinc-800 dark:text-zinc-300">{entry.operation}</span>
            <span class="ml-1 text-xs text-zinc-500">{entry.timestampUtc} UTC</span>
            <span class="block truncate font-mono text-xs" title={entry.targetDn}>{entry.targetDn}</span>
          </button>
          {#if entry.undone}
            <span class="text-xs text-zinc-500">undone</span>
          {:else if entry.undoAvailable}
            <button
              type="button"
              class="btn px-2 py-0.5 text-xs"
              disabled={readOnly}
              title={readOnly ? 'Unlock the connection to undo' : 'Undo this change'}
              onclick={() => (confirmUndo = entry)}
            >
              <RotateCcw size={12} /> Undo
            </button>
          {/if}
        </div>
        {#if expanded === entry.id}
          <pre class="selectable mt-2 max-h-60 overflow-auto rounded bg-zinc-50 p-2 font-mono text-[11px] dark:bg-zinc-900">{entry.diffLdif}</pre>
        {/if}
      </li>
    {/each}
    {#if entries.length === 0 && !loading}<li class="px-3 py-4 text-zinc-500">No changes recorded for this connection.</li>{/if}
  </ul>
</aside>

{#if confirmUndo}
  <ConfirmDialog
    title="Undo this change?"
    message={undoMessage(confirmUndo)}
    confirmLabel="Undo"
    danger
    onconfirm={undoConfirmed}
    oncancel={() => (confirmUndo = null)}
  />
{/if}
