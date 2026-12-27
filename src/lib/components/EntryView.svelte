<script lang="ts">
  import { createVirtualizer } from '@tanstack/svelte-virtual';
  import { untrack } from 'svelte';
  import { Copy, Lock, Pencil, RefreshCw } from '@lucide/svelte';
  import { api, toCmdError } from '../ipc';
  import type { AttributeValue, LdapAttribute, LdifAttr, TreeNode } from '../types';
  import { MOD_LABEL, bytesToBase64, copyText, rawToCopyText, splitDn } from '../util';

  const DN_LINK_ATTRS = new Set(['member', 'memberof', 'manager', 'uniquemember']);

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
    onopen?: (dn: string) => void;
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
    onopen,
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
  const dnParts = $derived(splitDn(dn).reverse());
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
    return row.value.raw.kind === 'binary'
      ? `data:image/jpeg;base64,${bytesToBase64(row.value.raw.data)}`
      : '';
  }

  function rowHeight(index: number): number {
    const row = rows[index];
    if (!row) return 34;
    if (isImage(row)) return 82;
    return row.value.decodedHint ? 50 : 34;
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
    const seq = ++requestSeq;
    if (isReferral) {
      attrs = [];
      error = null;
      loading = false;
      return;
    }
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
    return () => {
      clearTimeout(timer);
      ldifSeq++;
    };
  });

  function copy(text: string, message: string) {
    copyText(text)
      .then(() => onnotify(message))
      .catch((e) => onnotify(String(e)));
  }
</script>

<section class="flex h-full min-h-0 flex-col bg-surface">
  <header class="flex items-center gap-2 border-b border-line bg-surface px-4 py-2.5">
    <h2
      class="selectable flex min-w-0 flex-1 flex-wrap items-center gap-1 font-mono text-[12px] text-subtle"
      title={dn}
    >
      {#each dnParts as part, i (i)}
        {#if i > 0}<span aria-hidden="true">/</span>{/if}
        <span class={i === dnParts.length - 1 ? 'rounded-sm bg-accent/15 px-2 text-accent' : ''}>
          {part}
        </span>
      {/each}
    </h2>
    <button
      type="button"
      class="btn btn-ghost px-1.5"
      title="Copy DN ({MOD_LABEL}⇧C)"
      aria-label="Copy DN"
      onclick={() => copy(dn, 'DN copied')}
    >
      <Copy size={14} />
    </button>
  </header>

  <div class="flex items-center gap-2 border-b border-line bg-surface px-4 py-1.5">
    <div class="inline-flex gap-1 rounded-[6px] border border-line bg-chrome p-1" role="tablist">
      <button
        type="button"
        role="tab"
        aria-selected={tab === 'attributes'}
        class="btn {tab === 'attributes'
          ? 'border-line bg-elevated text-fg'
          : 'border-transparent bg-transparent text-muted hover:text-fg'}"
        onclick={() => (tab = 'attributes')}
      >
        Attributes ({attrs.length})
      </button>
      <button
        type="button"
        role="tab"
        aria-selected={tab === 'ldif'}
        class="btn {tab === 'ldif'
          ? 'border-line bg-elevated text-fg'
          : 'border-transparent bg-transparent text-muted hover:text-fg'}"
        onclick={() => (tab = 'ldif')}
      >
        Live LDIF
      </button>
    </div>
    <span class="flex-1"></span>
    <button
      type="button"
      class="btn rounded-full {includeOperational
        ? 'border-accent/40 bg-accent/10 text-accent'
        : 'text-muted'}"
      aria-pressed={includeOperational}
      title="Show operational attributes ({MOD_LABEL}⇧O)"
      onclick={ontoggleoperational}
    >
      Show operational (+)
    </button>
    <button
      type="button"
      class="btn btn-ghost px-1.5"
      aria-label="Refresh entry"
      title="Refresh entry"
      onclick={() => (localRefresh += 1)}
    >
      <RefreshCw size={14} class={loading ? 'animate-spin' : ''} />
    </button>
    {#if onedit}
      <button
        type="button"
        class="btn btn-primary"
        disabled={readOnly || isReferral || loading}
        title={readOnly ? 'Unlock the connection to edit' : `Edit (${MOD_LABEL}E)`}
        onclick={onedit}
      >
        <Pencil size={14} /> Edit
      </button>
    {/if}
  </div>

  {#if isReferral}
    <p class="p-4 text-muted">
      Referral to <span class="selectable font-mono">{dn}</span>. DirLite does not chase referrals
      automatically; open a connection to the referenced server to browse it.
    </p>
  {:else if error}
    <p class="selectable p-4 text-danger">{error}</p>
  {:else if tab === 'attributes'}
    <div
      class="grid grid-cols-[minmax(160px,240px)_1fr] gap-2 border-b border-line bg-chrome px-4 py-1.5 text-xs font-medium text-muted"
    >
      <span>Attribute</span><span>Value</span>
    </div>
    <div bind:this={scrollEl} class="min-h-0 flex-1 overflow-auto" aria-busy={loading}>
      <div class="relative w-full" style="height: {$virtualizer.getTotalSize()}px">
        {#each $virtualizer.getVirtualItems() as item (item.key)}
          {const row = $derived(rows[item.index])}
          {#if row}
            <div
              class="group absolute left-0 top-0 grid w-full grid-cols-[minmax(160px,240px)_1fr] items-start gap-2 border-b border-line px-4 py-2 hover:bg-elevated/70"
              style="height: {item.size}px; transform: translateY({item.start}px)"
            >
              <div
                class="flex min-w-0 items-center gap-1 border-r border-line pr-2 font-mono text-[12px]"
              >
                {#if row.first}
                  <span
                    class="truncate font-medium {row.attr.isOperational ? 'text-muted' : 'text-fg'}"
                    title={row.attr.name}
                  >
                    {row.attr.name}
                  </span>
                  {#if row.attr.mustContain}<span
                      class="text-danger"
                      title="Required by schema (MUST)"
                    >
                      *
                    </span>{/if}
                  {#if row.attr.isReadonly}<Lock
                      size={11}
                      class="shrink-0 text-subtle"
                      aria-label="Read-only"
                    />{/if}
                  {#if row.count > 1}
                    <span class="badge ml-auto bg-elevated text-muted tabular-nums">
                      {row.count}
                    </span>
                  {/if}
                {/if}
              </div>
              <div class="flex min-w-0 items-start gap-2">
                {#if isImage(row)}
                  <img
                    src={imageSrc(row)}
                    alt="{row.attr.name} thumbnail"
                    class="h-16 w-16 shrink-0 rounded object-cover"
                  />
                {/if}
                <div class="min-w-0 flex-1">
                  {#if onopen && row.value.raw.kind === 'text' && DN_LINK_ATTRS.has(row.attr.name.toLowerCase())}
                    <button
                      type="button"
                      class="max-w-full truncate rounded-sm border border-accent/30 bg-accent/10 px-2 font-mono text-[12px] text-accent hover:bg-accent/20"
                      title={row.value.displayText}
                      onclick={() => onopen(row.value.displayText)}
                    >
                      {row.value.displayText}
                    </button>
                  {:else}
                    <div
                      class="selectable truncate {row.value.raw.kind === 'binary' ||
                      row.value.decodedHint
                        ? 'font-mono text-[12px]'
                        : ''}"
                      title={row.value.displayText}
                    >
                      {row.value.displayText}
                    </div>
                  {/if}
                  {#if row.value.decodedHint}
                    <div class="truncate text-xs text-muted" title={row.value.decodedHint}>
                      {row.value.decodedHint}
                    </div>
                  {/if}
                </div>
                <div
                  class="flex shrink-0 gap-0.5 opacity-0 group-focus-within:opacity-100 group-hover:opacity-100"
                >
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
    <pre
      class="selectable m-4 min-h-0 flex-1 overflow-auto rounded-[6px] border border-line bg-chrome p-4 font-mono text-[12px] leading-relaxed">{ldifError ??
        ldifText}</pre>
  {/if}
</section>
