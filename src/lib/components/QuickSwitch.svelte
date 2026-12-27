<script lang="ts">
  import { onMount } from 'svelte';
  import { Pencil, Plus, Search } from '@lucide/svelte';
  import type { ConnectionProfile } from '../types';
  import type { TabStatus } from '../state.svelte';
  import { MOD_LABEL } from '../util';

  interface Props {
    profiles: ConnectionProfile[];
    openStatuses: Record<string, TabStatus>;
    connectingId: string | null;
    onopen: (profileId: string) => void;
    onedit: (profile: ConnectionProfile) => void;
    onnew: () => void;
    onclose: () => void;
  }

  let { profiles, openStatuses, connectingId, onopen, onedit, onnew, onclose }: Props = $props();

  let query = $state('');
  let input = $state<HTMLInputElement | null>(null);

  const filtered = $derived.by(() => {
    const q = query.trim().toLowerCase();
    if (!q) return profiles;
    return profiles.filter(
      (p) =>
        p.name.toLowerCase().includes(q) ||
        p.host.toLowerCase().includes(q) ||
        String(p.port).includes(q),
    );
  });

  onMount(() => {
    input?.focus();
  });

  function onKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      onclose();
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

<button
  type="button"
  class="fixed inset-0 z-40 cursor-default"
  aria-label="Close connection switcher"
  tabindex="-1"
  onclick={onclose}
></button>

<div
  role="dialog"
  aria-label="Switch or open saved connection"
  class="panel fixed left-2 top-11 z-50 w-80 overflow-hidden"
>
  <div class="border-b border-line p-2">
    <div
      class="flex items-center gap-2 rounded-[6px] border border-line bg-chrome px-2 py-1 focus-within:border-accent"
    >
      <Search size={13} class="shrink-0 text-subtle" />
      <input
        bind:this={input}
        class="w-full bg-transparent text-[12px] text-fg outline-none placeholder:text-subtle"
        placeholder="Switch or open saved connection…"
        aria-label="Filter saved connections"
        bind:value={query}
      />
    </div>
  </div>

  <div class="max-h-72 overflow-auto py-1">
    <div class="px-3 py-1 text-[11px] font-medium uppercase tracking-wider text-subtle">
      Saved Connections
    </div>
    {#if filtered.length === 0}
      <p class="px-3 py-2 text-[12px] text-muted">No matching connections</p>
    {/if}
    {#each filtered as p (p.id)}
      {const status = $derived(openStatuses[p.id])}
      {const isConnecting = $derived(connectingId === p.id)}
      <div class="group flex items-center justify-between gap-2 px-3 py-1.5 hover:bg-accent/10">
        <button
          type="button"
          class="flex min-w-0 flex-1 items-center gap-2 text-left"
          disabled={isConnecting}
          onclick={() => {
            onclose();
            onopen(p.id);
          }}
        >
          <span
            class="h-2 w-2 shrink-0 rounded-full {isConnecting
              ? 'animate-pulse bg-warn'
              : status === 'connected'
                ? 'bg-ok'
                : status === 'error'
                  ? 'bg-danger'
                  : 'bg-subtle/40'}"
          ></span>
          <div class="min-w-0 flex-1">
            <div class="truncate text-[12px] font-medium text-fg">{p.name}</div>
            <div class="truncate font-mono text-[11px] text-muted tabular-nums">
              {isConnecting ? 'Connecting…' : `${p.host}:${p.port}`}
            </div>
          </div>
        </button>
        <button
          type="button"
          class="btn btn-ghost px-1 py-1 opacity-60 group-hover:opacity-100"
          aria-label="Edit {p.name}"
          title="Edit {p.name}"
          onclick={() => {
            onclose();
            onedit(p);
          }}
        >
          <Pencil size={12} />
        </button>
      </div>
    {/each}
  </div>

  <div class="border-t border-line bg-chrome p-1.5">
    <button
      type="button"
      class="flex w-full items-center gap-2 rounded-[6px] px-2 py-1.5 text-[12px] font-medium text-accent hover:bg-accent/10"
      onclick={() => {
        onclose();
        onnew();
      }}
    >
      <Plus size={14} />
      <span class="flex-1 text-left">New Connection…</span>
      <span class="kbd">{MOD_LABEL}N</span>
    </button>
  </div>
</div>
