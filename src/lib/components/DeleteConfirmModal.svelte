<script lang="ts">
  import { onMount } from 'svelte';
  import ConfirmDialog from './ConfirmDialog.svelte';
  import { api, formatWriteError, toCmdError } from '../ipc';

  interface Props {
    connId: string;
    dn: string;
    onclose: () => void;
    ondone: (deleted: number) => void;
  }

  let { connId, dn, onclose, ondone }: Props = $props();

  let count = $state<number | null>(null);
  let busy = $state(false);
  let error = $state<string | null>(null);

  onMount(() => {
    api
      .countSubtree(connId, dn)
      .then((n) => (count = n))
      .catch((e) => (error = toCmdError(e).message));
  });

  async function confirm() {
    if (count === null) return;
    busy = true;
    error = null;
    try {
      ondone(await api.deleteEntry(connId, dn, count));
    } catch (e) {
      error = formatWriteError(e);
      busy = false;
    }
  }

  function onKeydown(e: KeyboardEvent) {
    if (count === null && e.key === 'Escape') {
      e.preventDefault();
      onclose();
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

{#if count === null}
  <div class="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4">
    <div class="panel w-[420px] p-4" role="alertdialog" aria-modal="true" aria-label="Delete entry">
      {#if error}
        <p class="selectable mb-3 text-danger">{error}</p>
        <div class="flex justify-end">
          <button type="button" class="btn" onclick={onclose}>Close</button>
        </div>
      {:else}
        <p class="text-muted">Counting entries in the subtree…</p>
      {/if}
    </div>
  </div>
{:else}
  <ConfirmDialog
    title={count === 1 ? 'Delete this entry?' : `Delete ${count} entries?`}
    message={`${dn}${count > 1 ? `\n\nThe entry and its ${count - 1} descendant(s) will be deleted deepest-first. Each deletion is recorded in the audit log.` : ''}${error ? `\n\n${error}` : ''}`}
    confirmLabel="Delete"
    danger
    requireText={count > 1 ? String(count) : null}
    {busy}
    onconfirm={confirm}
    oncancel={onclose}
  />
{/if}
