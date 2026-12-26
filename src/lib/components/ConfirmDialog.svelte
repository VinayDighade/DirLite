<script lang="ts">
  import { onMount } from 'svelte';

  interface Props {
    title: string;
    message: string;
    confirmLabel?: string;
    danger?: boolean;
    requireText?: string | null;
    busy?: boolean;
    onconfirm: () => void;
    oncancel: () => void;
  }

  let {
    title,
    message,
    confirmLabel = 'Confirm',
    danger = false,
    requireText = null,
    busy = false,
    onconfirm,
    oncancel,
  }: Props = $props();

  let typed = $state('');
  let input = $state<HTMLInputElement | null>(null);
  let confirmButton = $state<HTMLButtonElement | null>(null);
  const allowed = $derived(!busy && (requireText === null || typed.trim() === requireText));

  onMount(() => {
    (input ?? confirmButton)?.focus();
  });

  function onKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      oncancel();
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

<div class="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4">
  <div
    class="panel w-[440px] p-4"
    role="alertdialog"
    aria-modal="true"
    aria-labelledby="confirm-title"
    aria-describedby="confirm-message"
  >
    <h2 id="confirm-title" class="mb-2 text-sm font-semibold">{title}</h2>
    <p id="confirm-message" class="selectable mb-3 whitespace-pre-line text-zinc-600 dark:text-zinc-300">
      {message}
    </p>
    {#if requireText !== null}
      <label class="mb-1 block text-xs text-zinc-500" for="confirm-input">
        Type <span class="font-mono font-semibold">{requireText}</span> to confirm
      </label>
      <input
        id="confirm-input"
        bind:this={input}
        class="input mb-3 w-full"
        bind:value={typed}
        onkeydown={(e) => {
          if (e.key === 'Enter' && allowed) onconfirm();
        }}
      />
    {/if}
    <div class="flex justify-end gap-2">
      <button type="button" class="btn" onclick={oncancel}>Cancel</button>
      <button
        type="button"
        bind:this={confirmButton}
        class="btn {danger ? 'btn-danger' : 'btn-primary'}"
        disabled={!allowed}
        onclick={onconfirm}
      >
        {confirmLabel}
      </button>
    </div>
  </div>
</div>
