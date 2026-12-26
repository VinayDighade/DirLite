<script lang="ts" module>
  export interface PaletteCommand {
    id: string;
    group: string;
    label: string;
    hint?: string;
    run: () => void;
  }
</script>

<script lang="ts">
  import { onMount } from 'svelte';
  import { fuzzyScore, looksLikeDn } from '../util';

  interface Props {
    commands: PaletteCommand[];
    onclose: () => void;
    ongotodn?: (dn: string) => void;
  }

  let { commands, onclose, ongotodn }: Props = $props();

  let query = $state('');
  let active = $state(0);
  let input = $state<HTMLInputElement | null>(null);
  let listEl = $state<HTMLDivElement | null>(null);

  const results = $derived.by((): PaletteCommand[] => {
    const scored = commands
      .map((c) => ({ c, score: fuzzyScore(query, `${c.label} ${c.hint ?? ''} ${c.group}`) }))
      .filter((r): r is { c: PaletteCommand; score: number } => r.score !== null)
      .sort((a, b) => b.score - a.score)
      .slice(0, 50)
      .map((r) => r.c);
    const goto = ongotodn;
    if (goto && looksLikeDn(query)) {
      const dn = query.trim();
      return [{ id: 'goto-dn', group: 'Go to', label: `Go to DN: ${dn}`, run: () => goto(dn) }, ...scored];
    }
    return scored;
  });

  $effect(() => {
    void query;
    active = 0;
  });

  onMount(() => {
    input?.focus();
  });

  function run(command: PaletteCommand) {
    onclose();
    command.run();
  }

  function onKeydown(e: KeyboardEvent) {
    switch (e.key) {
      case 'ArrowDown':
        active = Math.min(results.length - 1, active + 1);
        break;
      case 'ArrowUp':
        active = Math.max(0, active - 1);
        break;
      case 'Enter': {
        const command = results[active];
        if (command) run(command);
        break;
      }
      case 'Escape':
        onclose();
        break;
      default:
        return;
    }
    e.preventDefault();
    listEl?.querySelector(`[data-index="${active}"]`)?.scrollIntoView({ block: 'nearest' });
  }
</script>

<div class="fixed inset-0 z-50 flex items-start justify-center bg-black/30 pt-[12vh]">
  <button type="button" class="fixed inset-0 cursor-default" aria-label="Close command palette" tabindex="-1" onclick={onclose}></button>
  <div class="panel relative w-[640px] max-w-[90vw] overflow-hidden" role="dialog" aria-modal="true" aria-label="Command palette">
    <input
      bind:this={input}
      bind:value={query}
      onkeydown={onKeydown}
      class="w-full border-b border-zinc-200 bg-transparent px-4 py-3 text-[15px] outline-none dark:border-zinc-800"
      placeholder="Type a command, connection, recent DN or saved search…"
      role="combobox"
      aria-expanded="true"
      aria-controls="palette-list"
      aria-activedescendant={results[active] ? `palette-${active}` : undefined}
    />
    <div bind:this={listEl} id="palette-list" role="listbox" class="max-h-[50vh] overflow-auto py-1">
      {#each results as command, i (command.id)}
        <button
          type="button"
          id="palette-{i}"
          data-index={i}
          role="option"
          tabindex="-1"
          aria-selected={i === active}
          class="flex w-full items-center gap-3 px-4 py-1.5 text-left {i === active ? 'bg-accent/15' : ''}"
          onmouseenter={() => (active = i)}
          onclick={() => run(command)}
        >
          <span class="min-w-0 flex-1 truncate">{command.label}</span>
          {#if command.hint}<span class="kbd shrink-0">{command.hint}</span>{/if}
          <span class="w-24 shrink-0 text-right text-xs text-zinc-400">{command.group}</span>
        </button>
      {/each}
      {#if results.length === 0}
        <p class="px-4 py-3 text-zinc-500">No matches</p>
      {/if}
    </div>
  </div>
</div>
