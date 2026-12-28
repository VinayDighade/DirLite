<script lang="ts">
  import { onMount } from 'svelte';
  import { Lock, Plus, Trash2 } from '@lucide/svelte';
  import ConfirmDialog from './ConfirmDialog.svelte';
  import { api, toCmdError } from '../ipc';
  import { workspace } from '../state.svelte';
  import type { AttrMod, LdifAttr, SchemaOverview } from '../types';
  import { MOD_LABEL, modKey, sameValues, textValue } from '../util';

  interface Props {
    connId: string;
    dn: string;
    onclose: () => void;
    onsaved: () => void;
    onnotify: (message: string) => void;
  }

  let { connId, dn, onclose, onsaved, onnotify }: Props = $props();

  interface DraftAttr {
    name: string;
    original: string[];
    values: string[];
    editable: boolean;
    display: string[];
    shown?: number;
  }

  let drafts = $state<DraftAttr[]>([]);
  let overview = $state.raw<SchemaOverview | null>(null);
  let must = $state<string[]>([]);
  let may = $state<string[]>([]);
  let loading = $state(true);
  let saving = $state(false);
  let error = $state<string | null>(null);
  let ldif = $state('');
  let tab = $state<'edit' | 'ldif'>('edit');
  let newAttrName = $state('');
  let confirmDiscard = $state(false);
  let ldifSeq = 0;

  const singleValued = $derived.by(() => {
    const set = new Set<string>();
    for (const attr of overview?.attributeTypes ?? []) {
      if (attr.singleValue) for (const n of attr.names) set.add(n.toLowerCase());
    }
    return set;
  });

  const mods = $derived.by((): AttrMod[] => {
    const out: AttrMod[] = [];
    for (const d of drafts) {
      if (!d.editable) continue;
      const next = d.values.filter((v) => v !== '');
      if (sameValues(next, d.original)) continue;
      out.push({ op: 'replace', name: d.name, values: next.map(textValue) });
    }
    return out;
  });

  const dirty = $derived(mods.length > 0);
  const mustLower = $derived(new Set(must.map((m) => m.toLowerCase())));
  const objectClasses = $derived(
    drafts.find((d) => d.name.toLowerCase() === 'objectclass')?.values.filter((v) => v !== '') ??
      [],
  );
  const emptiedMust = $derived(
    drafts
      .filter((d) => d.editable && mustLower.has(d.name.toLowerCase()) && d.original.length > 0)
      .filter((d) => d.values.every((v) => v === ''))
      .map((d) => d.name),
  );
  const addable = $derived(
    [...must, ...may].filter((n) => !drafts.some((d) => d.name.toLowerCase() === n.toLowerCase())),
  );

  onMount(() => {
    void load();
  });

  async function load() {
    loading = true;
    error = null;
    try {
      const [attrs, schema] = await Promise.all([
        api.getEntry(connId, dn, false),
        workspace.loadSchema(connId).catch(() => null),
      ]);
      overview = schema;
      drafts = attrs.map((a) => {
        const editable = !a.isReadonly && !a.isBinary;
        const texts = a.values.map((v) => (v.raw.kind === 'text' ? v.raw.data : ''));
        return {
          name: a.name,
          original: editable ? texts : [],
          values: editable ? [...texts] : [],
          editable,
          display: a.values.map((v) => v.displayText),
        };
      });
    } catch (e) {
      error = toCmdError(e).message;
    } finally {
      loading = false;
    }
  }

  $effect(() => {
    const classes = objectClasses;
    if (classes.length === 0) return;
    const key = classes.join('|');
    api
      .getClassSchema(connId, classes)
      .then((resolved) => {
        if (key === objectClasses.join('|')) {
          must = resolved.mustAttributes;
          may = resolved.mayAttributes;
        }
      })
      .catch(() => undefined);
  });

  $effect(() => {
    if (tab !== 'ldif') return;
    const pending = mods;
    const seq = ++ldifSeq;
    const timer = setTimeout(() => {
      api
        .previewModifyLdif(dn, pending)
        .then((text) => {
          if (seq === ldifSeq) ldif = text;
        })
        .catch((e) => {
          if (seq === ldifSeq) ldif = toCmdError(e).message;
        });
    }, 150);
    return () => clearTimeout(timer);
  });

  function canAddValue(d: DraftAttr): boolean {
    return d.editable && !(singleValued.has(d.name.toLowerCase()) && d.values.length >= 1);
  }

  function addValue(d: DraftAttr) {
    const index = Math.min(d.shown ?? 100, d.values.length);
    d.values.splice(index, 0, '');
    d.shown = index + 1;
  }

  function addAttribute() {
    const name = newAttrName.trim();
    if (!name) return;
    const existing = drafts.find((d) => d.name.toLowerCase() === name.toLowerCase());
    if (existing) {
      if (canAddValue(existing)) {
        addValue(existing);
      }
    } else {
      drafts.push({ name, original: [], values: [''], editable: true, display: [], shown: 1 });
    }
    newAttrName = '';
  }

  async function save() {
    if (!dirty || saving || emptiedMust.length > 0) return;
    saving = true;
    error = null;
    try {
      const expected: LdifAttr[] = mods.map((m) => {
        const draft = drafts.find((d) => d.name.toLowerCase() === m.name.toLowerCase());
        return { name: m.name, values: (draft?.original ?? []).map(textValue) };
      });
      await api.modifyEntry(connId, dn, mods, expected);
      onnotify('Changes saved');
      onsaved();
    } catch (e) {
      const err = toCmdError(e);
      error =
        err.kind === 'writeOutcomeUnknown'
          ? 'The connection dropped while saving; the outcome is unknown. Close the editor and refresh the entry before retrying.'
          : err.message;
    } finally {
      saving = false;
    }
  }

  function requestClose() {
    if (dirty) confirmDiscard = true;
    else onclose();
  }

  function onKeydown(e: KeyboardEvent) {
    if (confirmDiscard) return;
    if (e.key === 'Escape') {
      e.preventDefault();
      requestClose();
    } else if (modKey(e) && e.key.toLowerCase() === 's') {
      e.preventDefault();
      void save();
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

<section class="flex h-full min-h-0 flex-col">
  <header class="flex items-center gap-2 border-b border-line px-3 py-2">
    <span class="badge bg-warn/10 text-warn">Editing</span>
    <h2 class="selectable min-w-0 flex-1 truncate font-mono text-[13px]" title={dn}>{dn}</h2>
    <button type="button" class="btn" onclick={requestClose}>Cancel</button>
    <button
      type="button"
      class="btn btn-primary"
      disabled={!dirty || saving || emptiedMust.length > 0}
      title="Save ({MOD_LABEL}S)"
      onclick={save}
    >
      {saving ? 'Saving…' : `Save (${mods.length})`}
    </button>
  </header>

  <div class="flex items-center gap-1 border-b border-line px-3 py-1.5" role="tablist">
    <button
      type="button"
      role="tab"
      aria-selected={tab === 'edit'}
      class="btn btn-ghost {tab === 'edit' ? 'bg-elevated' : ''}"
      onclick={() => (tab = 'edit')}
    >
      Attributes
    </button>
    <button
      type="button"
      role="tab"
      aria-selected={tab === 'ldif'}
      class="btn btn-ghost {tab === 'ldif' ? 'bg-elevated' : ''}"
      onclick={() => (tab = 'ldif')}
    >
      Pending changes (LDIF)
    </button>
  </div>

  {#if error}<p class="selectable border-b border-danger/40 bg-danger/10 px-3 py-2 text-danger">
      {error}
    </p>{/if}
  {#if emptiedMust.length > 0}
    <p class="border-b border-warn/40 bg-warn/10 px-3 py-2 text-warn">
      Required attributes cannot be emptied: {emptiedMust.join(', ')}
    </p>
  {/if}

  {#if loading}
    <p class="p-4 text-muted">Loading…</p>
  {:else if tab === 'edit'}
    <div class="min-h-0 flex-1 overflow-auto px-4 py-2">
      {#each drafts as d (d.name)}
        <div class="grid grid-cols-[minmax(160px,240px)_1fr] gap-2 border-b border-line py-2">
          <div class="flex items-center gap-1 pt-1 font-mono text-[12px]">
            <span class="truncate font-medium">{d.name}</span>
            {#if mustLower.has(d.name.toLowerCase())}<span
                class="text-danger"
                title="Required (MUST)"
              >
                *
              </span>{/if}
            {#if !d.editable}<Lock size={11} class="text-subtle" aria-label="Read-only" />{/if}
          </div>
          <div class="flex flex-col gap-1">
            {#if d.editable}
              {#each d.values.slice(0, d.shown ?? 100) as value, i (i)}
                <div class="flex items-center gap-1">
                  <textarea
                    rows={value.includes('\n') ? Math.min(6, value.split('\n').length) : 1}
                    class="input min-w-0 flex-1 resize-y font-mono text-[12px]"
                    aria-label="{d.name} value {i + 1}"
                    bind:value={d.values[i]}></textarea>
                  <button
                    type="button"
                    class="btn btn-ghost px-1"
                    aria-label="Remove value"
                    onclick={() => d.values.splice(i, 1)}
                  >
                    <Trash2 size={13} />
                  </button>
                </div>
              {/each}
              {#if d.values.length > (d.shown ?? 100)}
                <button
                  type="button"
                  class="btn btn-ghost self-start"
                  onclick={() => (d.shown = (d.shown ?? 100) + 500)}
                >
                  Show more ({d.values.length - (d.shown ?? 100)} hidden)
                </button>
              {/if}
              {#if canAddValue(d)}
                <button
                  type="button"
                  class="btn btn-ghost self-start px-1 py-0.5 text-xs"
                  onclick={() => addValue(d)}
                >
                  <Plus size={12} /> value
                </button>
              {/if}
            {:else}
              {#each d.display.slice(0, d.shown ?? 100) as text, i (i)}
                <span
                  class="selectable truncate pt-1 font-mono text-[12px] text-muted"
                  title={text}
                >
                  {text}
                </span>
              {/each}
              {#if d.display.length > (d.shown ?? 100)}
                <button
                  type="button"
                  class="btn btn-ghost self-start"
                  onclick={() => (d.shown = (d.shown ?? 100) + 500)}
                >
                  Show more ({d.display.length - (d.shown ?? 100)} hidden)
                </button>
              {/if}
            {/if}
          </div>
        </div>
      {/each}
    </div>
    <div class="flex items-center gap-2 border-t border-line px-3 py-2">
      <label class="sr-only" for="ee-new-attr">Add attribute</label>
      <input
        id="ee-new-attr"
        class="input w-72"
        list="ee-addable"
        placeholder="Add attribute (schema MUST/MAY suggested)"
        bind:value={newAttrName}
        onkeydown={(e) => {
          if (e.key === 'Enter') addAttribute();
        }}
      />
      <datalist id="ee-addable">
        {#each addable as name (name)}<option value={name}></option>{/each}
      </datalist>
      <button type="button" class="btn" disabled={!newAttrName.trim()} onclick={addAttribute}>
        <Plus size={14} /> Add
      </button>
    </div>
  {:else}
    <pre class="selectable min-h-0 flex-1 overflow-auto p-3 font-mono text-xs">{dirty
        ? ldif
        : 'No pending changes.'}</pre>
  {/if}
</section>

{#if confirmDiscard}
  <ConfirmDialog
    title="Discard unsaved changes?"
    message={`${mods.length} attribute change(s) will be lost.`}
    confirmLabel="Discard"
    danger
    onconfirm={() => {
      confirmDiscard = false;
      onclose();
    }}
    oncancel={() => (confirmDiscard = false)}
  />
{/if}
