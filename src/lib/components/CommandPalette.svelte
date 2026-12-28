<script lang="ts" module>
  export interface PaletteCommand {
    id: string;
    group: string;
    label: string;
    hint?: string;
    disabled?: boolean;
    run: () => void;
  }
</script>

<script lang="ts">
  import { onMount } from 'svelte';
  import { Search } from '@lucide/svelte';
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
      .sort((a, b) => a.c.group.localeCompare(b.c.group) || b.score - a.score)
      .slice(0, 50)
      .map((r) => r.c);
    const goto = ongotodn;
    if (goto && looksLikeDn(query)) {
      const dn = query.trim();
      return [
        { id: 'goto-dn', group: 'Go to', label: `Go to DN: ${dn}`, run: () => goto(dn) },
        ...scored,
      ];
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
    if (command.disabled) return;
    onclose();
    command.run();
  }

  function onKeydown(e: KeyboardEvent) {
    switch (e.key) {
      case 'ArrowDown':
        active = Math.max(0, Math.min(results.length - 1, active + 1));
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

<div class="fixed inset-0 z-50 flex items-start justify-center bg-black/60 pt-[12vh]">
  <button
    type="button"
    class="fixed inset-0 cursor-default"
    aria-label="Close command palette"
    tabindex="-1"
    onclick={onclose}
  ></button>
  <div
    class="panel relative flex max-h-[70vh] w-[672px] max-w-[calc(100vw-32px)] flex-col overflow-hidden"
    role="dialog"
    aria-modal="true"
    aria-label="Command palette"
  >
    <div class="flex shrink-0 items-center gap-2 border-b border-line bg-chrome px-4 py-3">
      <Search size={16} class="shrink-0 text-subtle" />
      <input
        bind:this={input}
        bind:value={query}
        onkeydown={onKeydown}
        class="min-w-0 flex-1 bg-transparent text-[15px] text-fg outline-none placeholder:text-subtle"
        placeholder="Type a command, connection, recent DN or saved search…"
        role="combobox"
        aria-expanded="true"
        aria-controls="palette-list"
        aria-activedescendant={results[active] ? `palette-${active}` : undefined}
      />
      <span class="kbd shrink-0">ESC</span>
    </div>
    <div
      bind:this={listEl}
      id="palette-list"
      role="listbox"
      class="min-h-0 flex-1 overflow-auto py-1"
    >
      {#each results as command, i (command.id)}
        {#if i === 0 || results[i - 1]?.group !== command.group}
          <div
            class="px-4 pb-1 pt-2 text-[11px] font-medium uppercase tracking-wider text-subtle"
            role="presentation"
          >
            {command.group}
          </div>
        {/if}
        <button
          type="button"
          id="palette-{i}"
          data-index={i}
          role="option"
          tabindex="-1"
          aria-selected={i === active}
          aria-disabled={command.disabled || undefined}
          class="flex w-full items-center gap-3 px-4 py-1.5 text-left {command.disabled
            ? 'opacity-50 cursor-not-allowed'
            : ''} {i === active
            ? 'bg-chrome shadow-[inset_2px_0_0_var(--accent)]'
            : 'hover:bg-chrome/50'}"
          onmouseenter={() => (active = i)}
          onclick={() => run(command)}
        >
          <span class="min-w-0 flex-1 truncate">{command.label}</span>
          {#if command.hint}<span class="kbd shrink-0">{command.hint}</span>{/if}
        </button>
      {/each}
      {#if results.length === 0}
        <p class="px-4 py-3 text-muted">No matches</p>
      {/if}
    </div>
    <footer
      class="flex shrink-0 items-center gap-4 border-t border-line bg-chrome px-4 py-2 text-[11px] text-subtle"
    >
      <span><span class="kbd">↑↓</span> Navigate</span>
      <span><span class="kbd">↵</span> Open / Run</span>
      <span><span class="kbd">Esc</span> Close</span>
    </footer>
  </div>
</div>
