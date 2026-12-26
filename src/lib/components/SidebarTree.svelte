<script lang="ts">
  import { createVirtualizer } from '@tanstack/svelte-virtual';
  import { untrack } from 'svelte';
  import {
    ChevronDown,
    ChevronRight,
    FileText,
    Folder,
    Globe,
    Link,
    LoaderCircle,
    Monitor,
    User,
    Users,
  } from '@lucide/svelte';
  import type { TreeModel, TreeRow } from '../state.svelte';

  interface Props {
    tree: TreeModel;
    selectedDn: string | null;
    onselect: (dn: string) => void;
    onopenmenu: (dn: string, x: number, y: number) => void;
    onrename?: (dn: string) => void;
    ondelete?: (dn: string) => void;
  }

  let { tree, selectedDn, onselect, onopenmenu, onrename, ondelete }: Props = $props();

  const ROW_HEIGHT = 26;
  let scrollEl = $state<HTMLDivElement | null>(null);
  let focusIndex = $state(0);
  const rows = $derived(tree.rows);

  const virtualizer = createVirtualizer<HTMLDivElement, HTMLDivElement>({
    count: 0,
    getScrollElement: () => scrollEl,
    estimateSize: () => ROW_HEIGHT,
    overscan: 16,
  });

  $effect(() => {
    const count = rows.length;
    untrack(() => {
      $virtualizer.setOptions({ count });
      if (focusIndex >= count) focusIndex = Math.max(0, count - 1);
    });
  });

  const icons = {
    domain: Globe,
    ou: Folder,
    user: User,
    group: Users,
    computer: Monitor,
    referral: Link,
    generic: FileText,
  };

  function iconFor(type: string) {
    return icons[type as keyof typeof icons] ?? FileText;
  }

  function rowId(index: number): string {
    return `tree-row-${index}`;
  }

  function indexOfDn(dn: string): number {
    return rows.findIndex((r) => r.kind === 'node' && r.dn === dn);
  }

  function moveFocus(next: number) {
    focusIndex = next;
    $virtualizer.scrollToIndex(next, { align: 'auto' });
  }

  function activate(index: number) {
    const row = rows[index];
    if (!row) return;
    focusIndex = index;
    if (row.kind === 'node') onselect(row.dn);
    else if (row.kind === 'more') void tree.loadMore(row.parent);
    else if (row.kind === 'error') void tree.refresh(row.parent);
  }

  function toggleAt(index: number) {
    const row = rows[index];
    if (row?.kind === 'node') void tree.toggle(row.dn);
  }

  function openMenuAt(index: number) {
    const row = rows[index];
    if (row?.kind !== 'node') return;
    const rect = document.getElementById(rowId(index))?.getBoundingClientRect();
    onopenmenu(row.dn, rect ? rect.left + 24 : 40, rect ? rect.bottom : 40);
  }

  function parentRowIndex(row: TreeRow): number {
    const parent = row.kind === 'node' ? tree.parentOf(row.dn) : row.parent;
    return parent ? indexOfDn(parent) : -1;
  }

  function onKeyDown(e: KeyboardEvent) {
    const count = rows.length;
    if (count === 0) return;
    const row = rows[focusIndex];
    const pageRows = Math.max(1, Math.floor((scrollEl?.clientHeight ?? ROW_HEIGHT * 10) / ROW_HEIGHT) - 1);
    switch (e.key) {
      case 'ArrowDown':
        moveFocus(Math.min(count - 1, focusIndex + 1));
        break;
      case 'ArrowUp':
        moveFocus(Math.max(0, focusIndex - 1));
        break;
      case 'Home':
        moveFocus(0);
        break;
      case 'End':
        moveFocus(count - 1);
        break;
      case 'PageDown':
        moveFocus(Math.min(count - 1, focusIndex + pageRows));
        break;
      case 'PageUp':
        moveFocus(Math.max(0, focusIndex - pageRows));
        break;
      case 'ArrowRight': {
        if (row?.kind !== 'node') break;
        const entry = tree.nodes[row.dn];
        if (entry && entry.node.hasChildren && !entry.expanded) void tree.expand(row.dn);
        else if (entry?.expanded) moveFocus(Math.min(count - 1, focusIndex + 1));
        break;
      }
      case 'ArrowLeft': {
        if (!row) break;
        const entry = row.kind === 'node' ? tree.nodes[row.dn] : undefined;
        if (entry?.expanded) {
          tree.collapse(entry.node.dn);
        } else {
          const idx = parentRowIndex(row);
          if (idx >= 0) moveFocus(idx);
        }
        break;
      }
      case 'Enter':
      case ' ':
        activate(focusIndex);
        break;
      case 'F5':
        if (row?.kind === 'node') void tree.refresh(row.dn);
        break;
      case 'F2':
        if (row?.kind === 'node' && onrename) onrename(row.dn);
        break;
      case 'Delete':
        if (row?.kind === 'node' && ondelete) ondelete(row.dn);
        break;
      case 'ContextMenu':
        openMenuAt(focusIndex);
        break;
      case 'F10':
        if (!e.shiftKey) return;
        openMenuAt(focusIndex);
        break;
      default:
        return;
    }
    e.preventDefault();
  }
</script>

<div class="flex h-full min-h-0 flex-col">
  <div class="border-b border-zinc-200 p-2 dark:border-zinc-800">
    <input
      id="tree-filter"
      class="input w-full"
      placeholder="Filter loaded entries…"
      aria-label="Filter tree"
      bind:value={tree.filter}
    />
  </div>
  <div
    bind:this={scrollEl}
    class="min-h-0 flex-1 overflow-auto outline-none focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-accent"
    role="tree"
    aria-label="Directory tree"
    tabindex="0"
    aria-activedescendant={rows.length > 0 ? rowId(focusIndex) : undefined}
    onkeydown={onKeyDown}
  >
    <div class="relative w-full" style="height: {$virtualizer.getTotalSize()}px">
      {#each $virtualizer.getVirtualItems() as item (item.key)}
        {@const row = rows[item.index]}
        {#if row}
          {@const entry = row.kind === 'node' ? tree.nodes[row.dn] : undefined}
          <!-- svelte-ignore a11y_click_events_have_key_events -->
          <div
            id={rowId(item.index)}
            role="treeitem"
            tabindex="-1"
            aria-level={row.depth + 1}
            aria-selected={row.kind === 'node' && row.dn === selectedDn}
            aria-expanded={entry && entry.node.hasChildren && !entry.node.isReferral ? entry.expanded : undefined}
            class="absolute left-0 top-0 flex w-full cursor-default items-center gap-1 whitespace-nowrap pr-2 {item.index ===
            focusIndex
              ? 'ring-1 ring-inset ring-accent/60'
              : ''} {row.kind === 'node' && row.dn === selectedDn
              ? 'bg-accent/15'
              : 'hover:bg-zinc-100 dark:hover:bg-zinc-800/60'}"
            style="height: {item.size}px; transform: translateY({item.start}px); padding-left: {6 + row.depth * 16}px"
            onclick={() => {
              scrollEl?.focus();
              activate(item.index);
            }}
            ondblclick={() => toggleAt(item.index)}
            oncontextmenu={(e) => {
              e.preventDefault();
              if (row.kind !== 'node') return;
              focusIndex = item.index;
              onselect(row.dn);
              onopenmenu(row.dn, e.clientX, e.clientY);
            }}
          >
            {#if row.kind === 'node' && entry}
              {@const Icon = iconFor(entry.node.iconType)}
              <button
                type="button"
                tabindex="-1"
                class="flex h-4 w-4 shrink-0 items-center justify-center text-zinc-400 {entry.node.hasChildren &&
                !entry.node.isReferral
                  ? ''
                  : 'invisible'}"
                aria-label={entry.expanded ? 'Collapse' : 'Expand'}
                onclick={(e) => {
                  e.stopPropagation();
                  void tree.toggle(row.dn);
                }}
              >
                {#if entry.expanded}<ChevronDown size={14} />{:else}<ChevronRight size={14} />{/if}
              </button>
              <Icon size={14} class="shrink-0 text-zinc-500" />
              <span class="truncate" title={entry.node.dn}>{entry.node.rdn}</span>
            {:else if row.kind === 'more'}
              <span class="pl-5 text-accent">Load more…</span>
            {:else if row.kind === 'loading'}
              <LoaderCircle size={14} class="ml-5 shrink-0 animate-spin text-zinc-400" />
              <span class="text-zinc-400">Loading…</span>
            {:else if row.kind === 'truncated'}
              <span class="pl-5 text-amber-600">Size limit reached — narrow the view with Search</span>
            {:else if row.kind === 'error'}
              <span class="truncate pl-5 text-red-600" title={row.message}>Failed: {row.message} — click to retry</span>
            {/if}
          </div>
        {/if}
      {/each}
    </div>
  </div>
</div>
