<script lang="ts">
  import { createVirtualizer } from '@tanstack/svelte-virtual';
  import { untrack } from 'svelte';
  import { Copy, Lock, Pencil, RefreshCw } from '@lucide/svelte';
  import { api, toCmdError } from '../ipc';
  import type { AttributeValue, LdapAttribute, LdifAttr, TreeNode } from '../types';
  import { MOD_LABEL, bytesToBase64, copyText, rawToCopyText } from '../util';

  interface Props {
    connId: string;
    dn: string;
    node: TreeNode | null;
    readOnly: boolean;
    refreshKey: number;
    includeOperational: boolean;
    ontoggleoperational: () => void;
    onnotify: (message: string) => void;
    onedit?: () => void;
  }

  let {
    connId,
    dn,
    node,
    readOnly,
    refreshKey,
    includeOperational,
    ontoggleoperational,
    onnotify,
    onedit,
  }: Props = $props();

  interface Row {
    attr: LdapAttribute;
    value: AttributeValue;
    first: boolean;
    count: number;
  }

  const IMAGE_ATTRS = ['jpegphoto', 'thumbnailphoto'];
  const MAX_IMAGE_BYTES = 512 * 1024;

  let tab = $state<'attributes' | 'ldif'>('attributes');
  let attrs = $state.raw<LdapAttribute[]>([]);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let ldifText = $state('');
  let ldifError = $state<string | null>(null);
  let localRefresh = $state(0);
  let scrollEl = $state<HTMLDivElement | null>(null);
  let requestSeq = 0;
  let ldifSeq = 0;

  const isReferral = $derived(node?.isReferral ?? false);
  const rows = $derived<Row[]>(
    attrs.flatMap((attr) =>
      attr.values.map((value, i) => ({ attr, value, first: i === 0, count: attr.values.length })),
    ),
  );

  function isImage(row: Row): boolean {
    return (
      IMAGE_ATTRS.includes(row.attr.name.toLowerCase()) &&
      row.value.raw.kind === 'binary' &&
      row.value.raw.data.length <= MAX_IMAGE_BYTES
    );
  }

  function imageSrc(row: Row): string {
    return row.value.raw.kind === 'binary' ? `data:image/jpeg;base64,${bytesToBase64(row.value.raw.data)}` : '';
  }

  function rowHeight(index: number): number {
    const row = rows[index];
    if (!row) return 28;
    if (isImage(row)) return 76;
    return row.value.decodedHint ? 44 : 28;
  }

  const virtualizer = createVirtualizer<HTMLDivElement, HTMLDivElement>({
    count: 0,
    getScrollElement: () => scrollEl,
    estimateSize: (index) => rowHeight(index),
    overscan: 12,
  });

  $effect(() => {
    const count = rows.length;
    void scrollEl;
    untrack(() => {
      $virtualizer.setOptions({ count });
      $virtualizer.measure();
    });
  });

  $effect(() => {
    const target = dn;
    const conn = connId;
    const operational = includeOperational;
    void refreshKey;
    void localRefresh;
    if (isReferral) {
      attrs = [];
      error = null;
      return;
    }
    const seq = ++requestSeq;
    loading = true;
    error = null;
    api
      .getEntry(conn, target, operational)
      .then((result) => {
        if (seq === requestSeq) attrs = result;
      })
      .catch((e) => {
        if (seq === requestSeq) {
          attrs = [];
          error = toCmdError(e).message;
        }
      })
      .finally(() => {
        if (seq === requestSeq) loading = false;
      });
  });

  $effect(() => {
    if (tab !== 'ldif') return;
    const target = dn;
    const payload: LdifAttr[] = attrs
      .filter((a) => includeOperational || !a.isOperational)
      .map((a) => ({ name: a.name, values: a.values.map((v) => v.raw) }));
    const seq = ++ldifSeq;
    const timer = setTimeout(() => {
      api
        .previewEntryLdif(target, payload)
        .then((text) => {
          if (seq === ldifSeq) {
            ldifText = text;
            ldifError = null;
          }
        })
        .catch((e) => {
          if (seq === ldifSeq) ldifError = toCmdError(e).message;
        });
    }, 150);
    return () => clearTimeout(timer);
  });

  function copy(text: string, message: string) {
    copyText(text)
      .then(() => onnotify(message))
      .catch((e) => onnotify(String(e)));
  }
</script>

<section class="flex h-full min-h-0 flex-col">
  <header class="flex items-center gap-2 border-b border-zinc-200 px-3 py-2 dark:border-zinc-800">
    <h2 class="selectable min-w-0 flex-1 truncate font-mono text-[13px]" title={dn}>{dn}</h2>
    <button type="button" class="btn btn-ghost px-1.5" title="Copy DN ({MOD_LABEL}⇧C)" aria-label="Copy DN" onclick={() => copy(dn, 'DN copied')}>
      <Copy size={14} />
    </button>
  </header>

  <div class="flex items-center gap-1 border-b border-zinc-200 px-3 py-1.5 dark:border-zinc-800" role="tablist">
    <button
      type="button"
      role="tab"
      aria-selected={tab === 'attributes'}
      class="btn btn-ghost {tab === 'attributes' ? 'bg-zinc-100 dark:bg-zinc-800' : ''}"
      onclick={() => (tab = 'attributes')}
    >
      Attributes ({attrs.length})
    </button>
    <button
      type="button"
      role="tab"
      aria-selected={tab === 'ldif'}
      class="btn btn-ghost {tab === 'ldif' ? 'bg-zinc-100 dark:bg-zinc-800' : ''}"
      onclick={() => (tab = 'ldif')}
    >
      Live LDIF
    </button>
    <span class="flex-1"></span>
    <label class="flex items-center gap-1.5 text-xs" title="Show operational attributes ({MOD_LABEL}⇧O)">
      <input type="checkbox" checked={includeOperational} onchange={ontoggleoperational} />
      Show operational (+)
    </label>
    <button type="button" class="btn btn-ghost px-1.5" aria-label="Refresh entry" title="Refresh entry" onclick={() => (localRefresh += 1)}>
      <RefreshCw size={14} class={loading ? 'animate-spin' : ''} />
    </button>
    {#if onedit}
      <button
        type="button"
        class="btn"
        disabled={readOnly || isReferral || loading}
        title={readOnly ? 'Unlock the connection to edit' : `Edit (${MOD_LABEL}E)`}
        onclick={onedit}
      >
        <Pencil size={14} /> Edit
      </button>
    {/if}
  </div>

  {#if isReferral}
    <p class="p-4 text-zinc-600 dark:text-zinc-300">
      Referral to <span class="selectable font-mono">{dn}</span>. DirLite does not chase referrals automatically; open a
      connection to the referenced server to browse it.
    </p>
  {:else if error}
    <p class="selectable p-4 text-red-600">{error}</p>
  {:else if tab === 'attributes'}
    <div
      class="grid grid-cols-[minmax(160px,30%)_1fr] gap-2 border-b border-zinc-200 px-3 py-1 text-xs font-medium text-zinc-500 dark:border-zinc-800"
    >
      <span>Attribute</span><span>Value</span>
    </div>
    <div bind:this={scrollEl} class="min-h-0 flex-1 overflow-auto" aria-busy={loading}>
      <div class="relative w-full" style="height: {$virtualizer.getTotalSize()}px">
        {#each $virtualizer.getVirtualItems() as item (item.key)}
          {@const row = rows[item.index]}
          {#if row}
            <div
              class="group absolute left-0 top-0 grid w-full grid-cols-[minmax(160px,30%)_1fr] items-start gap-2 border-b border-zinc-100 px-3 py-1 dark:border-zinc-800/60"
              style="height: {item.size}px; transform: translateY({item.start}px)"
            >
              <div class="flex min-w-0 items-center gap-1 pt-0.5">
                {#if row.first}
                  <span class="truncate font-medium {row.attr.isOperational ? 'text-zinc-500' : ''}" title={row.attr.name}>
                    {row.attr.name}
                  </span>
                  {#if row.attr.mustContain}<span class="text-red-500" title="Required by schema (MUST)">*</span>{/if}
                  {#if row.attr.isReadonly}<Lock size={11} class="shrink-0 text-zinc-400" aria-label="Read-only" />{/if}
                  {#if row.count > 1}
                    <span class="badge bg-zinc-100 text-zinc-500 dark:bg-zinc-800">{row.count}</span>
                  {/if}
                {/if}
              </div>
              <div class="flex min-w-0 items-start gap-2">
                {#if isImage(row)}
                  <img src={imageSrc(row)} alt="{row.attr.name} thumbnail" class="h-16 w-16 shrink-0 rounded object-cover" />
                {/if}
                <div class="min-w-0 flex-1">
                  <div
                    class="selectable truncate {row.value.raw.kind === 'binary' ? 'font-mono' : ''}"
                    title={row.value.displayText}
                  >
                    {row.value.displayText}
                  </div>
                  {#if row.value.decodedHint}
                    <div class="truncate text-xs text-zinc-500" title={row.value.decodedHint}>{row.value.decodedHint}</div>
                  {/if}
                </div>
                <div class="flex shrink-0 gap-0.5 opacity-0 group-hover:opacity-100">
                  <button
                    type="button"
                    class="btn btn-ghost px-1 py-0.5 text-[11px]"
                    onclick={() => copy(row.value.displayText, 'Value copied')}
                  >
                    Copy
                  </button>
                  {#if row.value.raw.kind === 'binary' || row.value.decodedHint}
                    <button
                      type="button"
                      class="btn btn-ghost px-1 py-0.5 text-[11px]"
                      title="Copy the raw value (Base64 for binary)"
                      onclick={() => copy(rawToCopyText(row.value.raw), 'Raw value copied')}
                    >
                      Raw
                    </button>
                  {/if}
                </div>
              </div>
            </div>
          {/if}
        {/each}
      </div>
    </div>
  {:else}
    <pre class="selectable min-h-0 flex-1 overflow-auto p-3 font-mono text-xs">{ldifError ?? ldifText}</pre>
  {/if}
</section>
