<script lang="ts">
  import {
    Database,
    Globe,
    LoaderCircle,
    LockOpen,
    Network,
    Pencil,
    Plus,
    Search,
    Server,
    Shield,
    Trash2,
  } from '@lucide/svelte';
  import type { ConnectionProfile } from '../types';
  import type { TabStatus } from '../state.svelte';
  import {
    MOD_LABEL,
    formatRelativeTime,
    getConnMeta,
    resolveConnEnv,
    type ConnEnv,
  } from '../util';

  interface Props {
    profiles: ConnectionProfile[];
    openStatuses: Record<string, TabStatus>;
    connectingId: string | null;
    modalOpen: boolean;
    metaVersion: number;
    onconnect: (profileId: string) => void;
    onnew: () => void;
    onedit: (profile: ConnectionProfile) => void;
    ondelete: (profile: ConnectionProfile) => void;
  }

  let {
    profiles,
    openStatuses,
    connectingId,
    modalOpen,
    metaVersion,
    onconnect,
    onnew,
    onedit,
    ondelete,
  }: Props = $props();

  const ENV_TABS: { id: 'ALL' | ConnEnv; label: string }[] = [
    { id: 'ALL', label: 'All' },
    { id: 'LAB', label: 'LAB' },
    { id: 'PROD', label: 'PROD' },
    { id: 'LOCAL', label: 'LOCAL' },
  ];

  let query = $state('');
  let envFilter = $state<'ALL' | ConnEnv>('ALL');
  let selectedIndex = $state(0);
  let filterInput = $state<HTMLInputElement | null>(null);

  const metaById = $derived.by(() => {
    void metaVersion;
    const map: Record<string, { env: ConnEnv; rel: string | null }> = {};
    for (const p of profiles) {
      map[p.id] = {
        env: resolveConnEnv(p),
        rel: formatRelativeTime(getConnMeta(p.id).lastUsedAt),
      };
    }
    return map;
  });

  const filtered = $derived.by(() => {
    void metaVersion;
    const q = query.trim().toLowerCase();
    return profiles.filter((p) => {
      const env = resolveConnEnv(p);
      if (envFilter !== 'ALL' && env !== envFilter) return false;
      if (!q) return true;
      const hay =
        `${p.name} ${p.host}:${p.port} ${p.bindDn ?? 'anonymous'} ${p.security} ${env}`.toLowerCase();
      return hay.includes(q);
    });
  });

  const rows = $derived(
    filtered.map((p, idx) => {
      const meta = metaById[p.id] ?? { env: resolveConnEnv(p), rel: null };
      const icon = rowIcon(meta.env);
      const sec = securityBadge(p.security);
      return {
        p,
        idx,
        selected: idx === selectedIndex,
        meta,
        Icon: icon.Icon,
        iconCls: icon.cls,
        sec,
        status: openStatuses[p.id],
        isConnecting: connectingId === p.id,
      };
    }),
  );

  $effect(() => {
    if (filtered.length === 0) selectedIndex = 0;
    else if (selectedIndex >= filtered.length) selectedIndex = filtered.length - 1;
  });

  function rowIcon(env: ConnEnv) {
    if (env === 'PROD') return { Icon: Globe, cls: 'text-ico-domain' };
    if (env === 'LOCAL') return { Icon: Database, cls: 'text-ico-computer' };
    return { Icon: Server, cls: 'text-ico-group' };
  }

  function securityBadge(security: ConnectionProfile['security']) {
    if (security === 'ldaps') return { label: 'LDAPS', cls: 'border-ok/35 bg-ok/10 text-ok' };
    if (security === 'startTls') return { label: 'StartTLS', cls: 'border-ok/35 bg-ok/10 text-ok' };
    return { label: 'Plain', cls: 'border-line bg-elevated text-muted' };
  }

  function envBadgeClass(env: ConnEnv): string {
    return env === 'PROD'
      ? 'border border-danger/40 bg-danger/10 text-danger'
      : 'border border-line bg-elevated text-muted';
  }

  function onKeydown(e: KeyboardEvent) {
    if (modalOpen) return;
    const target = e.target as HTMLElement | null;
    const tag = target?.tagName;
    const isField = tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT';

    if (e.key === '/' && !isField) {
      e.preventDefault();
      filterInput?.focus();
      return;
    }

    if ((e.key === 'ArrowDown' || e.key === 'ArrowUp') && filtered.length > 0) {
      e.preventDefault();
      if (e.key === 'ArrowDown') {
        selectedIndex = Math.min(filtered.length - 1, selectedIndex + 1);
      } else {
        selectedIndex = Math.max(0, selectedIndex - 1);
      }
      return;
    }

    if (e.key === 'Enter' && filtered[selectedIndex]) {
      if (target?.closest('button')) return;
      const isAllowedTarget =
        target === document.body ||
        target === filterInput ||
        Boolean(target?.closest('[data-conn-list]'));
      if (isAllowedTarget) {
        e.preventDefault();
        onconnect(filtered[selectedIndex].id);
      }
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

<div
  class="flex min-h-0 flex-1 flex-col items-center justify-between overflow-y-auto bg-surface px-6 py-8"
>
  <div class="flex w-full max-w-[880px] flex-col gap-4">
    <div class="flex items-center justify-between gap-4">
      <div class="flex min-w-0 items-center gap-3">
        <div
          class="flex h-10 w-10 shrink-0 items-center justify-center rounded-lg border border-line bg-elevated text-accent"
        >
          <Network size={20} />
        </div>
        <div class="min-w-0">
          <h1
            class="flex items-center gap-2 text-[15px] leading-5 font-semibold tracking-[-0.15px] text-fg"
          >
            Connections
            <span
              class="rounded-full border border-line bg-elevated px-2 py-0.5 font-mono text-[12px] font-normal text-muted tabular-nums"
            >
              {profiles.length}
            </span>
          </h1>
          <p class="text-[13px] text-muted">
            Fast, keyboard-first LDAP &amp; Active Directory browser.
          </p>
        </div>
      </div>

      <button type="button" class="btn btn-primary shrink-0 gap-1.5 px-3 py-1.5" onclick={onnew}>
        <Plus size={14} />
        New Connection
        <span class="font-mono text-[11px] opacity-85">{MOD_LABEL}N</span>
      </button>
    </div>

    {#if profiles.length > 0}
      <div class="flex flex-wrap items-center justify-between gap-3">
        <div class="relative max-w-sm flex-1">
          <Search
            size={14}
            class="pointer-events-none absolute top-1/2 left-3 -translate-y-1/2 text-subtle"
          />
          <input
            bind:this={filterInput}
            type="text"
            class="input h-8 w-full pl-9 pr-8 text-[13px]"
            placeholder="Filter connections..."
            aria-label="Filter connections"
            bind:value={query}
          />
          <span class="kbd pointer-events-none absolute top-1/2 right-2 -translate-y-1/2">/</span>
        </div>

        <div
          role="tablist"
          aria-label="Environment filter"
          class="inline-flex items-center rounded-[6px] border border-line bg-chrome p-0.5"
        >
          {#each ENV_TABS as envTab (envTab.id)}
            <button
              type="button"
              role="tab"
              aria-selected={envFilter === envTab.id}
              class="rounded-[4px] px-2.5 py-1 text-[12px] font-medium transition-colors {envFilter ===
              envTab.id
                ? 'bg-elevated text-fg'
                : 'text-muted hover:text-fg'}"
              onclick={() => (envFilter = envTab.id)}
            >
              {envTab.label}
            </button>
          {/each}
        </div>
      </div>
    {/if}

    {#if profiles.length === 0}
      <div
        class="flex flex-col items-center justify-center gap-3 rounded-lg border border-line bg-chrome px-6 py-12 text-center"
      >
        <div
          class="flex h-10 w-10 items-center justify-center rounded-lg border border-line bg-elevated text-muted"
        >
          <Network size={20} />
        </div>
        <p class="text-[13px] text-muted">No saved connections yet.</p>
        <button type="button" class="btn btn-primary gap-1.5 px-3 py-1.5" onclick={onnew}>
          <Plus size={14} /> New Connection
        </button>
      </div>
    {:else if filtered.length === 0}
      <div
        class="flex flex-col items-center justify-center gap-3 rounded-lg border border-line bg-chrome px-6 py-10 text-center"
      >
        <p class="text-[13px] text-muted">No connections match the current filter.</p>
        <button
          type="button"
          class="btn px-3 py-1"
          onclick={() => {
            query = '';
            envFilter = 'ALL';
          }}
        >
          Clear filter
        </button>
      </div>
    {:else}
      <div
        data-conn-list
        class="divide-y divide-line overflow-hidden rounded-lg border border-line bg-chrome"
      >
        {#each rows as { p, idx, selected, meta, Icon, iconCls, sec, status, isConnecting } (p.id)}
          <div
            role="button"
            tabindex="-1"
            class="group flex cursor-pointer items-center gap-3 px-4 py-3 transition-colors {selected
              ? 'border-l-2 border-l-accent bg-accent/10 hover:bg-accent/15'
              : 'border-l-2 border-l-transparent bg-surface hover:bg-elevated'}"
            onclick={() => (selectedIndex = idx)}
            ondblclick={() => onconnect(p.id)}
            onkeydown={(e) => {
              if (e.key === 'Enter' && e.target === e.currentTarget) {
                e.preventDefault();
                onconnect(p.id);
              }
            }}
          >
            <div
              class="flex h-8 w-8 shrink-0 items-center justify-center rounded-md border bg-elevated {selected
                ? 'border-accent/40'
                : 'border-line'}"
            >
              <Icon size={16} class={iconCls} />
            </div>

            <div class="min-w-0 flex-1">
              <div class="flex items-center gap-2">
                <span class="truncate text-[14px] font-semibold text-fg">{p.name}</span>
                <span
                  class="shrink-0 rounded-full px-1.5 py-0.5 font-mono text-[10px] font-medium leading-none {envBadgeClass(
                    meta.env,
                  )}"
                >
                  {meta.env}
                </span>
                <span
                  class="shrink-0 rounded-full border px-1.5 py-0.5 font-mono text-[10px] font-medium leading-none {sec.cls}"
                >
                  {sec.label}
                </span>
                {#if status === 'connected'}
                  <span
                    class="shrink-0 rounded-full border border-ok/40 bg-ok/10 px-1.5 py-0.5 font-mono text-[10px] font-medium leading-none text-ok"
                  >
                    Connected
                  </span>
                {/if}
              </div>
              <div class="truncate font-mono text-[12px] text-muted tabular-nums">
                {p.security === 'ldaps' ? 'ldaps://' : 'ldap://'}{p.host}:{p.port} · {p.bindDn ||
                  'anonymous'}
              </div>
            </div>

            <div class="flex shrink-0 items-center gap-2">
              <span class="shrink-0" title={p.readOnly ? 'Read-only' : 'Writable'}>
                {#if p.readOnly}
                  <Shield size={14} class="text-ok" aria-label="Read-only" />
                {:else}
                  <LockOpen size={14} class="text-warn" aria-label="Writable" />
                {/if}
              </span>

              {#if meta.rel}
                <span class="w-16 text-right font-mono text-[11px] text-subtle tabular-nums">
                  {meta.rel}
                </span>
              {/if}

              <button
                type="button"
                class={selected
                  ? 'btn btn-primary gap-1.5 px-3 py-1'
                  : 'btn gap-1.5 px-3 py-1 hover:border-accent hover:text-accent'}
                disabled={isConnecting}
                onclick={(e) => {
                  e.stopPropagation();
                  onconnect(p.id);
                }}
              >
                {#if isConnecting}
                  <LoaderCircle size={13} class="animate-spin" />
                  Connecting…
                {:else}
                  {status ? 'Open' : 'Connect'}
                  {#if selected}
                    <span class="font-mono text-[11px] opacity-85">↵</span>
                  {/if}
                {/if}
              </button>

              <div
                class="flex items-center gap-0.5 opacity-0 transition-opacity group-focus-within:opacity-100 group-hover:opacity-100"
              >
                <button
                  type="button"
                  class="btn btn-ghost p-1"
                  aria-label="Edit {p.name}"
                  onclick={(e) => {
                    e.stopPropagation();
                    onedit(p);
                  }}
                >
                  <Pencil size={13} />
                </button>
                <button
                  type="button"
                  class="btn btn-ghost p-1 hover:text-danger"
                  aria-label="Delete {p.name}"
                  onclick={(e) => {
                    e.stopPropagation();
                    ondelete(p);
                  }}
                >
                  <Trash2 size={13} />
                </button>
              </div>
            </div>
          </div>
        {/each}
      </div>
    {/if}
  </div>

  <footer
    class="mt-6 flex w-full max-w-[880px] items-center justify-between border-t border-line pt-4 font-mono text-[12px] text-muted"
  >
    <div class="flex flex-wrap items-center gap-3">
      <span><span class="kbd">↑↓</span> Navigate</span>
      <span>·</span>
      <span><span class="kbd">↵</span> Connect</span>
      <span>·</span>
      <span><span class="kbd">{MOD_LABEL}N</span> New</span>
      <span>·</span>
      <span><span class="kbd">/</span> Filter</span>
    </div>
    <span>DirLite</span>
  </footer>
</div>
