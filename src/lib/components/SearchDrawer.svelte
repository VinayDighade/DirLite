<script lang="ts">
  import { createVirtualizer } from '@tanstack/svelte-virtual';
  import { onMount, untrack } from 'svelte';
  import { Play, Save, Square, Trash2, X } from '@lucide/svelte';
  import { api, toCmdError } from '../ipc';
  import type { SavedSearch, SearchHit, SearchScope, SearchSummary } from '../types';
  import { firstValue, hitsToCsv, newId, resultColumns, uniqueAttributes } from '../util';

  interface Props {
    connId: string;
    defaultBase: string;
    preset: SavedSearch | null;
    onselect: (dn: string) => void;
    onclose: () => void;
    onnotify: (message: string) => void;
  }

  let { connId, defaultBase, preset, onselect, onclose, onnotify }: Props = $props();

  interface Segment {
    text: string;
    cls: string;
  }

  const initial = untrack(() => preset);
  let baseDn = $state(initial?.baseDn ?? untrack(() => defaultBase));
  let scope = $state<SearchScope>(initial?.scope ?? 'subtree');
  let filter = $state(initial?.filter ?? '(objectClass=*)');
  let attributesText = $state(initial ? initial.attributes.join(', ') : 'cn, mail');
  let maxResults = $state(10000);
  let hits = $state.raw<SearchHit[]>([]);
  let summary = $state<SearchSummary | null>(null);
  let error = $state<string | null>(null);
  let running = $state(false);
  let saved = $state<SavedSearch[]>([]);
  let saveName = $state('');
  let scrollEl = $state<HTMLDivElement | null>(null);
  let filterInput = $state<HTMLInputElement | null>(null);
  let activeSearch: string | null = null;

  const attributes = $derived(
    uniqueAttributes(
      attributesText
        .split(/[\s,]+/)
        .map((a) => a.trim())
        .filter(Boolean),
    ),
  );
  const problem = $derived(filterProblem(filter));
  const segments = $derived(highlight(filter));
  const columns = $derived(resultColumns(hits, attributes).slice(0, 3));

  const virtualizer = createVirtualizer<HTMLDivElement, HTMLDivElement>({
    count: 0,
    getScrollElement: () => scrollEl,
    estimateSize: () => 28,
    overscan: 16,
  });

  $effect(() => {
    const count = hits.length;
    void scrollEl;
    untrack(() => $virtualizer.setOptions({ count }));
  });

  onMount(() => {
    filterInput?.focus();
    api
      .listSavedSearches(connId)
      .then((list) => (saved = list))
      .catch(() => (saved = []));
    return () => {
      const id = activeSearch;
      activeSearch = null;
      if (id) void api.cancelSearch(id).catch(() => false);
    };
  });

  function filterProblem(f: string): string | null {
    const t = f.trim();
    if (!t) return 'A filter is required';
    if (!t.startsWith('(') || !t.endsWith(')')) return 'A filter must be enclosed in parentheses';
    let depth = 0;
    for (let i = 0; i < t.length; i++) {
      const c = t[i];
      if (c === '(') {
        depth++;
        if (t[i + 1] === ')') return 'Empty parentheses';
      } else if (c === ')') {
        depth--;
        if (depth < 0) return 'Unbalanced parentheses';
      }
    }
    return depth === 0 ? null : 'Unbalanced parentheses';
  }

  function highlight(f: string): Segment[] {
    const out: Segment[] = [];
    const push = (text: string, cls: string) => {
      if (text) out.push({ text, cls });
    };
    let i = 0;
    while (i < f.length) {
      const c = f[i];
      if (c === '(' || c === ')') {
        push(c, 'text-subtle');
        i++;
        continue;
      }
      if ((c === '&' || c === '|' || c === '!') && f[i - 1] === '(') {
        push(c, 'font-semibold text-ico-group');
        i++;
        continue;
      }
      let j = i;
      while (j < f.length && !'=~<>:()'.includes(f[j])) j++;
      push(f.slice(i, j), 'text-accent');
      let k = j;
      while (k < f.length && '=~<>:'.includes(f[k])) k++;
      push(f.slice(j, k), 'text-muted');
      let m = k;
      while (m < f.length && f[m] !== ')') m++;
      push(f.slice(k, m), 'text-ok');
      i = Math.max(m, i + 1);
    }
    return out;
  }

  async function run() {
    if (problem || running) return;
    const id = newId();
    activeSearch = id;
    hits = [];
    summary = null;
    error = null;
    running = true;
    try {
      const result = await api.searchEntries(
        connId,
        id,
        {
          baseDn: baseDn.trim(),
          scope,
          filter: filter.trim(),
          attributes,
          maxResults: Number(maxResults),
        },
        (event) => {
          if (activeSearch !== id) return;
          if (event.type === 'batch') hits = hits.concat(event.hits);
        },
      );
      if (activeSearch === id) summary = result;
    } catch (e) {
      if (activeSearch === id) error = toCmdError(e).message;
    } finally {
      if (activeSearch === id) running = false;
    }
  }

  async function cancel() {
    if (activeSearch) await api.cancelSearch(activeSearch).catch(() => false);
  }

  async function exportResults(kind: 'csv' | 'json') {
    const content = kind === 'csv' ? hitsToCsv(hits, attributes) : JSON.stringify(hits, null, 2);
    try {
      const path = await api.saveTextFile(`search-results.${kind}`, content, kind);
      if (path) onnotify(`Exported ${hits.length} results to ${path}`);
    } catch (e) {
      onnotify(toCmdError(e).message);
    }
  }

  function load(search: SavedSearch) {
    baseDn = search.baseDn;
    scope = search.scope;
    filter = search.filter;
    attributesText = search.attributes.join(', ');
  }

  async function saveCurrent() {
    try {
      const result = await api.saveSearch({
        id: '',
        connectionId: connId,
        name: saveName,
        baseDn: baseDn.trim(),
        scope,
        filter: filter.trim(),
        attributes,
      });
      saved = [...saved, result].sort((a, b) => a.name.localeCompare(b.name));
      saveName = '';
      onnotify('Search saved');
    } catch (e) {
      onnotify(toCmdError(e).message);
    }
  }

  async function remove(search: SavedSearch) {
    try {
      await api.deleteSavedSearch(search.id);
      saved = saved.filter((s) => s.id !== search.id);
    } catch (e) {
      onnotify(toCmdError(e).message);
    }
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      if (running) void cancel();
      else onclose();
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

<section
  class="fixed inset-x-0 bottom-0 z-30 flex h-[48vh] flex-col border-t border-line bg-surface shadow-pop"
  aria-label="Search"
>
  <div class="flex flex-wrap items-center gap-2 border-b border-line bg-chrome px-3 py-2">
    <label class="sr-only" for="s-base">Base DN</label>
    <input id="s-base" class="input w-72 font-mono" bind:value={baseDn} placeholder="Base DN" />
    <label class="sr-only" for="s-scope">Scope</label>
    <select id="s-scope" class="input" bind:value={scope}>
      <option value="base">Base</option>
      <option value="oneLevel">One level</option>
      <option value="subtree">Subtree</option>
    </select>
    <div class="flex min-w-80 flex-1 flex-col">
      <label class="sr-only" for="s-filter">Filter</label>
      <input
        id="s-filter"
        bind:this={filterInput}
        class="input font-mono {problem ? 'border-danger/40' : ''}"
        bind:value={filter}
        placeholder="(&(objectClass=user)(!(userAccountControl:1.2.840.113556.1.4.803:=2)))"
        onkeydown={(e) => {
          if (e.key === 'Enter') void run();
        }}
      />
    </div>
    <label class="sr-only" for="s-attrs">Attributes</label>
    <input
      id="s-attrs"
      class="input w-48"
      bind:value={attributesText}
      placeholder="Attributes (empty = all)"
    />
    <label class="sr-only" for="s-max">Max results</label>
    <input
      id="s-max"
      class="input w-24"
      type="number"
      min="1"
      max="100000"
      bind:value={maxResults}
      title="Maximum results"
    />
    {#if running}
      <button type="button" class="btn" onclick={cancel}><Square size={14} /> Cancel</button>
    {:else}
      <button type="button" class="btn btn-primary" disabled={problem !== null} onclick={run}>
        <Play size={14} /> Run
      </button>
    {/if}
    <button type="button" class="btn btn-ghost px-1.5" aria-label="Close search" onclick={onclose}>
      <X size={14} />
    </button>
  </div>

  <div class="flex items-center gap-3 border-b border-line bg-chrome px-3 py-1 text-xs">
    <div class="min-w-0 flex-1 truncate font-mono" aria-hidden="true">
      {#each segments as segment, i (i)}<span class={segment.cls}>{segment.text}</span>{/each}
    </div>
    {#if problem}
      <span class="text-danger">{problem}</span>
    {:else if error}
      <span class="selectable text-danger">{error}</span>
    {:else if running}
      <span class="text-muted">Searching… {hits.length} so far</span>
    {:else if summary}
      <span class="text-muted">
        {summary.count} result(s) in {summary.elapsedMs} ms{summary.truncated
          ? ` · showing first ${summary.count}`
          : ''}{summary.cancelled ? ' · cancelled' : ''}
      </span>
    {/if}
    <button
      type="button"
      class="btn btn-ghost px-1.5 py-0.5 text-xs"
      disabled={hits.length === 0}
      onclick={() => exportResults('csv')}
    >
      CSV
    </button>
    <button
      type="button"
      class="btn btn-ghost px-1.5 py-0.5 text-xs"
      disabled={hits.length === 0}
      onclick={() => exportResults('json')}
    >
      JSON
    </button>
  </div>

  <div class="flex min-h-0 flex-1">
    <div class="flex min-w-0 flex-1 flex-col">
      <div
        class="grid gap-2 border-b border-line px-3 py-1 text-xs font-medium text-muted"
        style="grid-template-columns: minmax(240px, 2fr) repeat({columns.length}, minmax(120px, 1fr))"
      >
        <span>DN</span>
        {#each columns as column (column)}<span class="truncate">{column}</span>{/each}
      </div>
      <div bind:this={scrollEl} class="min-h-0 flex-1 overflow-auto">
        <div class="relative w-full" style="height: {$virtualizer.getTotalSize()}px">
          {#each $virtualizer.getVirtualItems() as item (item.key)}
            {const hit = $derived(hits[item.index])}
            {#if hit}
              <button
                type="button"
                class="absolute left-0 top-0 grid w-full items-center gap-2 px-3 text-left hover:bg-elevated"
                style="height: {item.size}px; transform: translateY({item.start}px); grid-template-columns: minmax(240px, 2fr) repeat({columns.length}, minmax(120px, 1fr))"
                onclick={() => onselect(hit.dn)}
              >
                <span class="truncate font-mono text-xs" title={hit.dn}>{hit.dn}</span>
                {#each columns as column (column)}<span class="truncate">
                    {firstValue(hit, column)}
                  </span>{/each}
              </button>
            {/if}
          {/each}
        </div>
      </div>
    </div>

    <aside class="flex w-64 shrink-0 flex-col border-l border-line">
      <div class="flex gap-1 border-b border-line p-2">
        <label class="sr-only" for="s-save-name">Saved search name</label>
        <input
          id="s-save-name"
          class="input min-w-0 flex-1"
          placeholder="Save as…"
          bind:value={saveName}
        />
        <button
          type="button"
          class="btn px-1.5"
          aria-label="Save search"
          disabled={!saveName.trim() || problem !== null}
          onclick={saveCurrent}
        >
          <Save size={14} />
        </button>
      </div>
      <ul class="min-h-0 flex-1 overflow-auto py-1">
        {#each saved as search (search.id)}
          <li class="group flex items-center gap-1 px-2">
            <button
              type="button"
              class="min-w-0 flex-1 truncate rounded px-1 py-1 text-left hover:bg-elevated"
              title={search.filter}
              onclick={() => load(search)}
            >
              {search.name}
            </button>
            <button
              type="button"
              class="rounded p-1 opacity-0 hover:bg-elevated group-hover:opacity-100"
              aria-label="Delete saved search {search.name}"
              onclick={() => remove(search)}
            >
              <Trash2 size={12} />
            </button>
          </li>
        {/each}
        {#if saved.length === 0}<li class="px-3 py-2 text-xs text-muted">No saved searches</li>{/if}
      </ul>
    </aside>
  </div>
</section>
