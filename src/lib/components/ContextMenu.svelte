<script lang="ts">
  import { onMount } from 'svelte';
  import type { MenuItem } from '../types';

  interface Props {
    x: number;
    y: number;
    items: MenuItem[];
    onclose: () => void;
  }

  let { x, y, items, onclose }: Props = $props();

  let menuEl = $state<HTMLDivElement | null>(null);
  let active = $state(0);
  const position = $derived({
    left: Math.max(8, Math.min(x, window.innerWidth - 248)),
    top: Math.max(8, Math.min(y, window.innerHeight - (items.length * 30 + 16))),
  });

  onMount(() => {
    menuEl?.focus();
  });

  function run(item: MenuItem) {
    if (item.disabled) return;
    onclose();
    item.action();
  }

  function onKeydown(e: KeyboardEvent) {
    if (items.length === 0) return;
    switch (e.key) {
      case 'ArrowDown':
        active = (active + 1) % items.length;
        break;
      case 'ArrowUp':
        active = (active - 1 + items.length) % items.length;
        break;
      case 'Enter':
      case ' ': {
        const item = items[active];
        if (item) run(item);
        break;
      }
      case 'Escape':
        onclose();
        break;
      default:
        return;
    }
    e.preventDefault();
  }
</script>

<button
  type="button"
  class="fixed inset-0 z-40 cursor-default"
  aria-label="Close menu"
  tabindex="-1"
  onclick={onclose}
  oncontextmenu={(e) => {
    e.preventDefault();
    onclose();
  }}
></button>
<div
  bind:this={menuEl}
  role="menu"
  tabindex="-1"
  class="panel fixed z-50 w-60 py-1 outline-none"
  style="left: {position.left}px; top: {position.top}px"
  onkeydown={onKeydown}
>
  {#each items as item, i (item.label)}
    <button
      type="button"
      role="menuitem"
      class="flex w-full items-center justify-between px-3 py-1.5 text-left disabled:opacity-40 {i === active
        ? 'bg-zinc-100 dark:bg-zinc-800'
        : ''} {item.danger ? 'text-red-600 dark:text-red-400' : ''}"
      disabled={item.disabled}
      onmouseenter={() => (active = i)}
      onclick={() => run(item)}
    >
      <span>{item.label}</span>
      {#if item.shortcut}<span class="kbd">{item.shortcut}</span>{/if}
    </button>
  {/each}
</div>
