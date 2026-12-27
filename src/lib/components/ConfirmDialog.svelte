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
  let cancelButton = $state<HTMLButtonElement | null>(null);
  let dialog = $state<HTMLDivElement | null>(null);
  const allowed = $derived(!busy && (requireText === null || typed.trim() === requireText));

  onMount(() => {
    const previous = document.activeElement;
    (input ?? (danger ? cancelButton : confirmButton))?.focus();
    document.addEventListener('keydown', onKeydown, true);
    return () => {
      document.removeEventListener('keydown', onKeydown, true);
      if (previous instanceof HTMLElement && previous.isConnected) previous.focus();
    };
  });

  function onKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopImmediatePropagation();
      if (!busy) oncancel();
    } else if (e.key === 'Tab' && dialog) {
      const controls = Array.from(
        dialog.querySelectorAll<HTMLElement>('button:not(:disabled), input:not(:disabled)'),
      );
      const first = controls[0];
      const last = controls[controls.length - 1];
      if (!first || !last) {
        e.preventDefault();
      } else if (
        e.shiftKey &&
        (document.activeElement === first || !dialog.contains(document.activeElement))
      ) {
        e.preventDefault();
        last.focus();
      } else if (
        !e.shiftKey &&
        (document.activeElement === last || !dialog.contains(document.activeElement))
      ) {
        e.preventDefault();
        first.focus();
      }
    }
  }
</script>

<div class="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4">
  <div
    bind:this={dialog}
    class="panel w-[440px] p-4"
    role="alertdialog"
    aria-modal="true"
    aria-labelledby="confirm-title"
    aria-describedby="confirm-message"
  >
    <h2 id="confirm-title" class="mb-2 text-sm font-semibold">{title}</h2>
    <p id="confirm-message" class="selectable mb-3 whitespace-pre-line text-muted">
      {message}
    </p>
    {#if requireText !== null}
      <label class="mb-1 block text-xs text-muted" for="confirm-input">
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
      <button type="button" bind:this={cancelButton} class="btn" disabled={busy} onclick={oncancel}>
        Cancel
      </button>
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
