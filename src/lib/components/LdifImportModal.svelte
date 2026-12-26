<script lang="ts">
  import { createVirtualizer } from '@tanstack/svelte-virtual';
  import { untrack } from 'svelte';
  import { api, toCmdError } from '../ipc';
  import type { ApplyReport, ChangeKind, ImportPlanView } from '../types';

  interface Props {
    plan: ImportPlanView;
    readOnly: boolean;
    onclose: () => void;
    onapplied: (report: ApplyReport) => void;
  }

  let { plan, readOnly, onclose, onapplied }: Props = $props();

  const KIND_CLASS: Record<ChangeKind, string> = {
    add: 'bg-emerald-100 text-emerald-800 dark:bg-emerald-950 dark:text-emerald-300',
    delete: 'bg-red-100 text-red-800 dark:bg-red-950 dark:text-red-300',
    modify: 'bg-sky-100 text-sky-800 dark:bg-sky-950 dark:text-sky-300',
    modDn: 'bg-violet-100 text-violet-800 dark:bg-violet-950 dark:text-violet-300',
  };

  let skipConflicts = $state(false);
  let selectedIndex = $state(0);
  let applying = $state(false);
  let error = $state<string | null>(null);
  let scrollEl = $state<HTMLDivElement | null>(null);

  const selected = $derived(plan.records[selectedIndex] ?? null);
  const applicable = $derived(plan.records.length - (skipConflicts ? plan.conflictCount : 0));
  const canApply = $derived(
    !readOnly && !applying && applicable > 0 && (plan.conflictCount === 0 || skipConflicts),
  );

  const virtualizer = createVirtualizer<HTMLDivElement, HTMLDivElement>({
    count: 0,
    getScrollElement: () => scrollEl,
    estimateSize: () => 44,
    overscan: 10,
  });

  $effect(() => {
    const count = plan.records.length;
    void scrollEl;
    untrack(() => $virtualizer.setOptions({ count }));
  });

  async function apply() {
    applying = true;
    error = null;
    try {
      onapplied(await api.importLdifApply(plan.planId, skipConflicts));
    } catch (e) {
      error = toCmdError(e).message;
    } finally {
      applying = false;
    }
  }

  function discard() {
    void api.discardImportPlan(plan.planId).catch(() => undefined);
    onclose();
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && !applying) {
      e.preventDefault();
      discard();
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

<div class="fixed inset-0 z-40 flex items-center justify-center bg-black/40 p-6">
  <div class="panel flex h-[680px] max-h-full w-[1080px] max-w-full flex-col" role="dialog" aria-modal="true" aria-labelledby="import-title">
    <header class="flex items-center gap-3 border-b border-zinc-200 px-4 py-2 dark:border-zinc-800">
      <h2 id="import-title" class="flex-1 text-sm font-semibold">Import LDIF — {plan.fileName} (dry run)</h2>
      <span class="text-xs text-zinc-500">{plan.records.length} change(s) · {plan.conflictCount} conflict(s)</span>
      <label class="flex items-center gap-1.5 text-xs">
        <input type="checkbox" bind:checked={skipConflicts} disabled={plan.conflictCount === 0} />
        Skip conflicting records
      </label>
    </header>
    <div class="flex min-h-0 flex-1">
      <div bind:this={scrollEl} class="w-96 shrink-0 overflow-auto border-r border-zinc-200 dark:border-zinc-800">
        <div class="relative w-full" style="height: {$virtualizer.getTotalSize()}px">
          {#each $virtualizer.getVirtualItems() as item (item.key)}
            {@const record = plan.records[item.index]}
            {#if record}
              <button
                type="button"
                class="absolute left-0 top-0 flex w-full flex-col justify-center px-3 text-left hover:bg-zinc-100 dark:hover:bg-zinc-800 {selectedIndex ===
                item.index
                  ? 'bg-accent/15'
                  : ''}"
                style="height: {item.size}px; transform: translateY({item.start}px)"
                onclick={() => (selectedIndex = item.index)}
              >
                <span class="flex items-center gap-2">
                  <span class="badge {KIND_CLASS[record.kind]}">{record.kind}</span>
                  <span class="truncate font-mono text-xs" title={record.dn}>{record.dn}</span>
                </span>
                {#if record.conflict}<span class="truncate text-xs text-amber-600">⚠ {record.conflict}</span>{/if}
              </button>
            {/if}
          {/each}
        </div>
      </div>
      <div class="selectable flex min-w-0 flex-1 flex-col gap-2 overflow-auto p-3">
        {#if selected}
          {#if selected.conflict}<p class="text-amber-600">Conflict: {selected.conflict}</p>{/if}
          <div class="grid min-h-0 grid-cols-2 gap-2">
            <div>
              <h3 class="mb-1 text-xs font-semibold uppercase text-zinc-500">Before</h3>
              <pre class="max-h-64 overflow-auto rounded bg-zinc-50 p-2 font-mono text-[11px] dark:bg-zinc-900">{selected.beforeLdif ?? '(does not exist)'}</pre>
            </div>
            <div>
              <h3 class="mb-1 text-xs font-semibold uppercase text-zinc-500">After</h3>
              <pre class="max-h-64 overflow-auto rounded bg-zinc-50 p-2 font-mono text-[11px] dark:bg-zinc-900">{selected.afterLdif ?? '(deleted)'}</pre>
            </div>
          </div>
          <h3 class="text-xs font-semibold uppercase text-zinc-500">Change (LDIF)</h3>
          <pre class="overflow-auto rounded bg-zinc-50 p-2 font-mono text-[11px] dark:bg-zinc-900">{selected.changeLdif}</pre>
        {/if}
      </div>
    </div>
    <footer class="flex items-center gap-2 border-t border-zinc-200 px-4 py-3 dark:border-zinc-800">
      {#if readOnly}<span class="text-xs text-amber-600">The connection is read-only — unlock it to apply.</span>{/if}
      {#if error}<span class="selectable text-xs text-red-600">{error}</span>{/if}
      <span class="flex-1"></span>
      <button type="button" class="btn" disabled={applying} onclick={discard}>Discard</button>
      <button type="button" class="btn btn-primary" disabled={!canApply} onclick={apply}>
        {applying ? 'Applying…' : `Apply ${applicable} change(s)`}
      </button>
    </footer>
  </div>
</div>
