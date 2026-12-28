<script lang="ts">
  import { onMount } from 'svelte';
  import { api, formatWriteError, toCmdError } from '../ipc';

  interface Props {
    connId: string;
    dn: string;
    onclose: () => void;
    ondone: (newDn: string) => void;
  }

  let { connId, dn, onclose, ondone }: Props = $props();

  let rdnAttr = $state('');
  let rdnValue = $state('');
  let parent = $state('');
  let originalParent = $state('');
  let deleteOldRdn = $state(true);
  let preview = $state('');
  let busy = $state(false);
  let error = $state<string | null>(null);
  let valueInput = $state<HTMLInputElement | null>(null);

  onMount(() => {
    api
      .describeDn(dn)
      .then((parts) => {
        rdnAttr = parts.rdnAttr;
        rdnValue = parts.rdnValue;
        parent = parts.parentDn ?? '';
        originalParent = parent;
        queueMicrotask(() => valueInput?.select());
      })
      .catch((e) => (error = toCmdError(e).message));
  });

  $effect(() => {
    const attr = rdnAttr.trim();
    const value = rdnValue;
    const p = parent.trim();
    if (!attr || !value) {
      preview = '';
      return;
    }
    const timer = setTimeout(() => {
      api
        .buildChildDn(p, attr, value)
        .then((d) => {
          preview = d;
          error = null;
        })
        .catch((e) => {
          preview = '';
          error = toCmdError(e).message;
        });
    }, 150);
    return () => clearTimeout(timer);
  });

  async function submit() {
    busy = true;
    error = null;
    try {
      const target = parent.trim();
      const newParent = target && target !== originalParent ? target : null;
      ondone(await api.renameEntry(connId, dn, rdnAttr.trim(), rdnValue, deleteOldRdn, newParent));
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
    class="panel max-h-[calc(100vh-32px)] w-[600px] overflow-auto"
    role="dialog"
    aria-modal="true"
    aria-labelledby="rename-title"
  >
    <header class="border-b border-line px-4 py-3">
      <h2 id="rename-title" class="text-sm font-semibold">Rename / Move</h2>
      <p class="selectable truncate font-mono text-xs text-muted">{dn}</p>
    </header>
    <form
      class="grid grid-cols-[140px_1fr] items-center gap-x-3 gap-y-2 px-4 py-3"
      onsubmit={(e) => {
        e.preventDefault();
        void submit();
      }}
    >
      <label for="rn-attr">RDN attribute</label>
      <input id="rn-attr" class="input w-40" bind:value={rdnAttr} />
      <label for="rn-value">New value</label>
      <input id="rn-value" bind:this={valueInput} class="input" bind:value={rdnValue} />
      <label for="rn-parent">Parent DN</label>
      <input id="rn-parent" class="input font-mono" bind:value={parent} />
      <span></span>
      <label class="flex items-center gap-2">
        <input type="checkbox" bind:checked={deleteOldRdn} />
        Remove the old RDN value from the entry
      </label>
      <span class="text-muted">New DN</span>
      <span class="selectable truncate rounded bg-chrome px-2 py-1 font-mono text-xs">
        {preview || '—'}
      </span>
      {#if error}<p class="selectable col-span-2 text-danger">{error}</p>{/if}
      <button type="submit" class="hidden" tabindex="-1" aria-label="Rename"></button>
    </form>
    <footer class="flex justify-end gap-2 border-t border-line bg-chrome px-4 py-3">
      <button type="button" class="btn" onclick={onclose}>Cancel</button>
      <button
        type="button"
        class="btn btn-primary"
        disabled={busy || !preview || preview === dn}
        onclick={submit}
      >
        Apply
      </button>
    </footer>
  </div>
</div>
