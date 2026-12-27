<script lang="ts">
  import { createVirtualizer } from '@tanstack/svelte-virtual';
  import { onMount, untrack } from 'svelte';
  import { RefreshCw, X } from '@lucide/svelte';
  import { api, toCmdError } from '../ipc';
  import { workspace } from '../state.svelte';
  import type {
    AttributeTypeDef,
    ObjectClassDef,
    ResolvedClassSchema,
    SchemaOverview,
  } from '../types';

  interface Props {
    connId: string;
    onclose: () => void;
  }

  let { connId, onclose }: Props = $props();

  type Item =
    | { kind: 'class'; name: string; def: ObjectClassDef }
    | { kind: 'attribute'; name: string; def: AttributeTypeDef };

  const BINARY_SYNTAXES = new Set([
    '1.3.6.1.4.1.1466.115.121.1.4',
    '1.3.6.1.4.1.1466.115.121.1.5',
    '1.3.6.1.4.1.1466.115.121.1.8',
    '1.3.6.1.4.1.1466.115.121.1.9',
    '1.3.6.1.4.1.1466.115.121.1.10',
    '1.3.6.1.4.1.1466.115.121.1.23',
    '1.3.6.1.4.1.1466.115.121.1.28',
    '1.3.6.1.4.1.1466.115.121.1.40',
    '1.3.6.1.4.1.1466.115.121.1.49',
  ]);

  let overview = $state.raw<SchemaOverview | null>(null);
  let loading = $state(true);
  let error = $state<string | null>(null);
  let query = $state('');
  let mode = $state<'class' | 'attribute'>('class');
  let selected = $state.raw<Item | null>(null);
  let resolved = $state.raw<ResolvedClassSchema | null>(null);
  let scrollEl = $state<HTMLDivElement | null>(null);
  let searchInput = $state<HTMLInputElement | null>(null);

  const items = $derived.by((): Item[] => {
    if (!overview) return [];
    const q = query.trim().toLowerCase();
    const matches = (names: string[], oid: string) =>
      !q || oid.includes(q) || names.some((n) => n.toLowerCase().includes(q));
    if (mode === 'class') {
      return overview.objectClasses
        .filter((d) => matches(d.names, d.oid))
        .map((def): Item => ({ kind: 'class', name: def.names[0] ?? def.oid, def }));
    }
    return overview.attributeTypes
      .filter((d) => matches(d.names, d.oid))
      .map((def): Item => ({ kind: 'attribute', name: def.names[0] ?? def.oid, def }));
  });

  const virtualizer = createVirtualizer<HTMLDivElement, HTMLDivElement>({
    count: 0,
    getScrollElement: () => scrollEl,
    estimateSize: () => 28,
    overscan: 12,
  });

  $effect(() => {
    const count = items.length;
    void scrollEl;
    untrack(() => $virtualizer.setOptions({ count }));
  });

  onMount(() => {
    searchInput?.focus();
    void load(false);
  });

  async function load(force: boolean) {
    loading = true;
    error = null;
    try {
      overview = await workspace.loadSchema(connId, force);
    } catch (e) {
      error = toCmdError(e).message;
    } finally {
      loading = false;
    }
  }

  async function choose(item: Item) {
    selected = item;
    resolved = null;
    error = null;
    if (item.kind !== 'class') return;
    try {
      const result = await api.getClassSchema(connId, [item.name]);
      if (selected === item) resolved = result;
    } catch (e) {
      if (selected === item) error = toCmdError(e).message;
    }
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      onclose();
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

<div class="fixed inset-0 z-40 flex items-center justify-center bg-black/40 p-6">
  <div
    class="panel flex h-[640px] max-h-[calc(100vh-32px)] w-[960px] max-w-full flex-col overflow-hidden"
    role="dialog"
    aria-modal="true"
    aria-labelledby="schema-title"
  >
    <header class="flex items-center gap-2 border-b border-line px-4 py-2">
      <h2 id="schema-title" class="flex-1 text-sm font-semibold">Schema</h2>
      <button
        type="button"
        class="btn btn-ghost px-1.5"
        aria-label="Reload schema from server"
        title="Reload from server"
        onclick={() => load(true)}
      >
        <RefreshCw size={14} class={loading ? 'animate-spin' : ''} />
      </button>
      <button type="button" class="btn btn-ghost px-1.5" aria-label="Close" onclick={onclose}>
        <X size={14} />
      </button>
    </header>

    <div class="flex min-h-0 flex-1">
      <div class="flex w-80 shrink-0 flex-col border-r border-line">
        <div class="flex flex-col gap-2 border-b border-line p-2">
          <input
            bind:this={searchInput}
            class="input"
            placeholder="Search by name or OID…"
            aria-label="Search schema"
            bind:value={query}
          />
          <div class="flex gap-1" role="tablist">
            <button
              type="button"
              role="tab"
              aria-selected={mode === 'class'}
              class="btn btn-ghost flex-1 justify-center {mode === 'class' ? 'bg-elevated' : ''}"
              onclick={() => (mode = 'class')}
            >
              Object classes ({overview?.objectClasses.length ?? 0})
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={mode === 'attribute'}
              class="btn btn-ghost flex-1 justify-center {mode === 'attribute'
                ? 'bg-elevated'
                : ''}"
              onclick={() => (mode = 'attribute')}
            >
              Attributes ({overview?.attributeTypes.length ?? 0})
            </button>
          </div>
        </div>
        <div bind:this={scrollEl} class="min-h-0 flex-1 overflow-auto">
          <div class="relative w-full" style="height: {$virtualizer.getTotalSize()}px">
            {#each $virtualizer.getVirtualItems() as row (row.key)}
              {const item = $derived(items[row.index])}
              {#if item}
                <button
                  type="button"
                  class="absolute left-0 top-0 flex w-full items-center gap-2 truncate px-3 text-left {selected
                    ?.def.oid === item.def.oid
                    ? 'bg-elevated shadow-[inset_2px_0_0_var(--accent)]'
                    : 'hover:bg-elevated'}"
                  style="height: {row.size}px; transform: translateY({row.start}px)"
                  onclick={() => choose(item)}
                >
                  <span class="truncate">{item.name}</span>
                  {#if item.def.obsolete}<span class="badge bg-elevated text-muted">
                      obsolete
                    </span>{/if}
                </button>
              {/if}
            {/each}
          </div>
        </div>
      </div>

      <div class="selectable min-w-0 flex-1 overflow-auto p-4">
        {#if error}
          <p class="text-danger">{error}</p>
        {:else if overview && overview.objectClasses.length === 0 && overview.attributeTypes.length === 0}
          <p class="text-muted">
            The server did not advertise a schema (no readable <code>subschemaSubentry</code>).
          </p>
        {:else if !selected}
          <p class="text-muted">Select an object class or attribute type.</p>
        {:else if selected.kind === 'class'}
          {const def = $derived(selected.def)}
          <h3 class="mb-1 text-base font-semibold">{def.names.join(' / ') || def.oid}</h3>
          <p class="mb-3 font-mono text-xs text-muted">
            {def.oid} · {def.kind}{def.superiors.length ? ` · SUP ${def.superiors.join(', ')}` : ''}
          </p>
          {#if def.description}<p class="mb-3">{def.description}</p>{/if}
          <h4 class="mb-1 text-xs font-semibold uppercase text-muted">
            Required (MUST, including inherited)
          </h4>
          <div class="mb-3 flex flex-wrap gap-1">
            {#each resolved?.mustAttributes ?? def.must as name (name)}
              <span class="badge bg-danger/10 text-danger">{name} *</span>
            {/each}
          </div>
          <h4 class="mb-1 text-xs font-semibold uppercase text-muted">
            Optional (MAY, including inherited)
          </h4>
          <div class="flex flex-wrap gap-1">
            {#each resolved?.mayAttributes ?? def.may as name (name)}
              <span class="badge bg-elevated text-fg">{name}</span>
            {/each}
          </div>
        {:else}
          {const def = $derived(selected.def)}
          <h3 class="mb-1 text-base font-semibold">{def.names.join(' / ') || def.oid}</h3>
          <p class="mb-3 font-mono text-xs text-muted">{def.oid}</p>
          {#if def.description}<p class="mb-3">{def.description}</p>{/if}
          <dl class="grid grid-cols-[180px_1fr] gap-y-1">
            <dt class="text-muted">Syntax</dt>
            <dd class="font-mono">
              {def.syntaxOid ?? '(inherited)'}{def.syntaxOid && BINARY_SYNTAXES.has(def.syntaxOid)
                ? ' · binary'
                : ''}
            </dd>
            <dt class="text-muted">Superior</dt>
            <dd>{def.superior ?? '—'}</dd>
            <dt class="text-muted">Single-valued</dt>
            <dd>{def.singleValue ? 'Yes' : 'No'}</dd>
            <dt class="text-muted">User-modifiable</dt>
            <dd>
              {def.noUserModification || def.usage !== 'userApplications'
                ? 'No (read-only 🔒)'
                : 'Yes'}
            </dd>
            <dt class="text-muted">Usage</dt>
            <dd>{def.usage}</dd>
          </dl>
        {/if}
      </div>
    </div>
  </div>
</div>
