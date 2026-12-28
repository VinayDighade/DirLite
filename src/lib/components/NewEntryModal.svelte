<script lang="ts">
  import { onMount } from 'svelte';
  import { Plus, Trash2 } from '@lucide/svelte';
  import { api, formatWriteError, toCmdError } from '../ipc';
  import { workspace } from '../state.svelte';
  import type { LdifAttr, SchemaOverview } from '../types';
  import { textValue } from '../util';

  interface Props {
    connId: string;
    parentDn: string;
    onclose: () => void;
    oncreated: (dn: string) => void;
  }

  let { connId, parentDn, onclose, oncreated }: Props = $props();

  let rdnAttr = $state('cn');
  let rdnValue = $state('');
  let classesText = $state('top, inetOrgPerson');
  let must = $state<string[]>([]);
  let values = $state<Record<string, string>>({});
  let extras = $state<{ name: string; value: string }[]>([]);
  let overview = $state.raw<SchemaOverview | null>(null);
  let previewDn = $state('');
  let previewLdif = $state('');
  let busy = $state(false);
  let error = $state<string | null>(null);
  let rdnInput = $state<HTMLInputElement | null>(null);

  const classes = $derived(
    classesText
      .split(/[\s,]+/)
      .map((c) => c.trim())
      .filter(Boolean),
  );
  const structural = $derived(
    (overview?.objectClasses ?? []).filter((c) => c.kind !== 'abstract').flatMap((c) => c.names),
  );
  const allAttributes = $derived((overview?.attributeTypes ?? []).flatMap((a) => a.names));
  const requiredInputs = $derived(
    must.filter((m) => !['objectclass', rdnAttr.trim().toLowerCase()].includes(m.toLowerCase())),
  );
  const attributes = $derived.by((): LdifAttr[] => {
    const out: LdifAttr[] = [{ name: 'objectClass', values: classes.map(textValue) }];
    for (const name of requiredInputs) {
      const v = (values[name] ?? '').trim();
      if (v) out.push({ name, values: [textValue(v)] });
    }
    for (const extra of extras) {
      const n = extra.name.trim();
      const v = extra.value.trim();
      if (!n || !v) continue;
      const existing = out.find((a) => a.name.toLowerCase() === n.toLowerCase());
      if (existing) existing.values.push(textValue(v));
      else out.push({ name: n, values: [textValue(v)] });
    }
    return out;
  });

  onMount(() => {
    rdnInput?.focus();
    workspace
      .loadSchema(connId)
      .then((o) => (overview = o))
      .catch(() => undefined);
  });

  $effect(() => {
    const list = classes;
    if (list.length === 0) {
      must = [];
      return;
    }
    const key = list.join('|');
    const timer = setTimeout(() => {
      api
        .getClassSchema(connId, list)
        .then((resolved) => {
          if (key === classes.join('|')) must = resolved.mustAttributes;
        })
        .catch(() => undefined);
    }, 250);
    return () => clearTimeout(timer);
  });

  $effect(() => {
    const attr = rdnAttr.trim();
    const value = rdnValue;
    const attrs = attributes;
    const parent = parentDn;
    if (!attr || !value) {
      previewDn = '';
      previewLdif = '';
      return;
    }
    const timer = setTimeout(async () => {
      try {
        const dn = await api.buildChildDn(parent, attr, value);
        previewDn = dn;
        previewLdif = await api.previewEntryLdif(dn, [
          ...attrs,
          { name: attr, values: [textValue(value)] },
        ]);
        error = null;
      } catch (e) {
        previewDn = '';
        previewLdif = '';
        error = toCmdError(e).message;
      }
    }, 200);
    return () => clearTimeout(timer);
  });

  async function create() {
    if (!rdnAttr.trim() || !rdnValue || classes.length === 0) {
      error = 'RDN attribute, RDN value and at least one object class are required';
      return;
    }
    busy = true;
    error = null;
    try {
      oncreated(await api.createEntry(connId, parentDn, rdnAttr.trim(), rdnValue, attributes));
    } catch (e) {
      error = formatWriteError(e);
    } finally {
      busy = false;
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

<div class="fixed inset-0 z-40 flex items-center justify-center bg-black/40 p-4">
  <div
    class="panel flex max-h-[calc(100vh-32px)] w-[720px] flex-col overflow-hidden"
    role="dialog"
    aria-modal="true"
    aria-labelledby="new-entry-title"
  >
    <header class="border-b border-line px-4 py-3">
      <h2 id="new-entry-title" class="text-sm font-semibold">New entry</h2>
      <p class="selectable truncate font-mono text-xs text-muted">under {parentDn}</p>
    </header>
    <div class="grid grid-cols-[140px_1fr] items-center gap-x-3 gap-y-2 overflow-auto px-4 py-3">
      <label for="ne-rdn-attr">RDN attribute</label>
      <div class="flex gap-2">
        <input id="ne-rdn-attr" class="input w-32" list="ne-attributes" bind:value={rdnAttr} />
        <label for="ne-rdn-value" class="sr-only">RDN value</label>
        <input
          id="ne-rdn-value"
          bind:this={rdnInput}
          class="input flex-1"
          placeholder="Value (escaped automatically)"
          bind:value={rdnValue}
        />
      </div>

      <label for="ne-classes">Object classes</label>
      <input
        id="ne-classes"
        class="input"
        list="ne-classes-list"
        bind:value={classesText}
        placeholder="top, inetOrgPerson"
      />
      <datalist id="ne-classes-list">
        {#each structural as name (name)}<option value={name}></option>{/each}
      </datalist>
      <datalist id="ne-attributes">
        {#each allAttributes as name (name)}<option value={name}></option>{/each}
      </datalist>

      {#each requiredInputs as name (name)}
        <label for="ne-req-{name}">{name} <span class="text-danger">*</span></label>
        <input
          id="ne-req-{name}"
          class="input"
          bind:value={values[name]}
          placeholder="Leave empty for server-managed attributes"
        />
      {/each}

      {#each extras as extra, i (i)}
        <label class="sr-only" for="ne-extra-name-{i}">Attribute name</label>
        <input
          id="ne-extra-name-{i}"
          class="input"
          list="ne-attributes"
          placeholder="attribute"
          bind:value={extra.name}
        />
        <div class="flex gap-2">
          <label class="sr-only" for="ne-extra-value-{i}">Attribute value</label>
          <input
            id="ne-extra-value-{i}"
            class="input flex-1"
            placeholder="value"
            bind:value={extra.value}
          />
          <button
            type="button"
            class="btn btn-ghost px-1.5"
            aria-label="Remove attribute"
            onclick={() => extras.splice(i, 1)}
          >
            <Trash2 size={14} />
          </button>
        </div>
      {/each}
      <span></span>
      <button
        type="button"
        class="btn self-start"
        onclick={() => extras.push({ name: '', value: '' })}
      >
        <Plus size={14} /> Attribute
      </button>

      <span class="self-start pt-1 text-muted">DN</span>
      <span class="selectable truncate rounded bg-chrome px-2 py-1 font-mono text-xs">
        {previewDn || '—'}
      </span>
      <span class="self-start pt-1 text-muted">LDIF</span>
      <pre
        class="selectable max-h-40 overflow-auto rounded bg-chrome p-2 font-mono text-[11px]">{previewLdif ||
          '—'}</pre>

      {#if error}<p class="selectable col-span-2 text-danger">{error}</p>{/if}
    </div>
    <footer class="flex justify-end gap-2 border-t border-line bg-chrome px-4 py-3">
      <button type="button" class="btn" onclick={onclose}>Cancel</button>
      <button type="button" class="btn btn-primary" disabled={busy || !previewDn} onclick={create}>
        Create
      </button>
    </footer>
  </div>
</div>
