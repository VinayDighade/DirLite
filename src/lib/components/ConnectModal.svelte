<script lang="ts">
  import { untrack } from 'svelte';
  import { ChevronRight, Eye, EyeOff, Plug, Shield, X, Zap } from '@lucide/svelte';
  import { api, toCmdError } from '../ipc';
  import type { ConnectionProfile, SecurityMode, ServerInfo } from '../types';
  import {
    MOD_LABEL,
    inferConnEnv,
    modKey,
    resolveConnEnv,
    setConnEnv,
    type ConnEnv,
  } from '../util';

  interface Props {
    profile: ConnectionProfile | null;
    onclose: () => void;
    onsaved: (profile: ConnectionProfile, connectNow: boolean) => Promise<string | null> | void;
  }

  let { profile, onclose, onsaved }: Props = $props();

  interface Form {
    id: string;
    name: string;
    host: string;
    port: number;
    security: SecurityMode;
    trustSelfSigned: boolean;
    customCaPem: string;
    bindDn: string;
    baseDn: string;
    pageSize: number;
    readOnly: boolean;
  }

  const DEFAULT_PORTS: Record<SecurityMode, number> = { plain: 389, startTls: 389, ldaps: 636 };
  const ENV_TAGS: ConnEnv[] = ['LAB', 'PROD', 'LOCAL'];
  const SECURITY_MODES: { mode: SecurityMode; label: string }[] = [
    { mode: 'plain', label: 'Plain (no TLS)' },
    { mode: 'startTls', label: 'StartTLS' },
    { mode: 'ldaps', label: 'LDAPS (TLS)' },
  ];

  function toForm(p: ConnectionProfile | null): Form {
    if (!p) {
      return {
        id: '',
        name: '',
        host: '',
        port: 389,
        security: 'plain',
        trustSelfSigned: false,
        customCaPem: '',
        bindDn: '',
        baseDn: '',
        pageSize: 500,
        readOnly: true,
      };
    }
    return {
      id: p.id,
      name: p.name,
      host: p.host,
      port: p.port,
      security: p.security,
      trustSelfSigned: p.trustSelfSigned,
      customCaPem: p.customCaPem ?? '',
      bindDn: p.bindDn ?? '',
      baseDn: p.baseDn ?? '',
      pageSize: p.pageSize,
      readOnly: p.readOnly,
    };
  }

  let form = $state<Form>(toForm(untrack(() => profile)));
  let password = $state('');
  let clearPassword = $state(false);
  let showPassword = $state(false);
  let busy = $state(false);
  let error = $state<string | null>(null);
  let tested = $state<ServerInfo | null>(null);
  let testMs = $state<number | null>(null);
  let nameInput = $state<HTMLInputElement | null>(null);

  let envTag = $state<ConnEnv>(untrack(() => (profile ? resolveConnEnv(profile) : 'LAB')));
  let envTouched = $state(untrack(() => Boolean(profile)));
  let tlsOpen = $state(
    untrack(() =>
      Boolean(
        profile && (profile.security !== 'plain' || profile.trustSelfSigned || profile.customCaPem),
      ),
    ),
  );
  let dirOpen = $state(
    untrack(() => Boolean(profile && (profile.baseDn || profile.pageSize !== 500))),
  );

  const isNew = $derived(form.id === '');
  const canSubmit = $derived(Boolean(form.name.trim() && form.host.trim()));

  $effect(() => {
    nameInput?.focus();
  });

  $effect(() => {
    if (!envTouched) {
      envTag = inferConnEnv({ name: form.name, host: form.host });
    }
  });

  function toProfile(): ConnectionProfile {
    return {
      id: form.id,
      name: form.name.trim(),
      host: form.host.trim(),
      port: Number(form.port),
      security: form.security,
      trustSelfSigned: form.trustSelfSigned,
      customCaPem: form.customCaPem.trim() || null,
      bindDn: form.bindDn.trim() || null,
      baseDn: form.baseDn.trim() || null,
      pageSize: Number(form.pageSize),
      readOnly: form.readOnly,
    };
  }

  function passwordArg(): string | null {
    if (clearPassword) return '';
    return password ? password : null;
  }

  function setSecurity(mode: SecurityMode) {
    if (form.port === DEFAULT_PORTS[form.security]) form.port = DEFAULT_PORTS[mode];
    form.security = mode;
    if (mode !== 'plain') tlsOpen = true;
  }

  async function test() {
    busy = true;
    error = null;
    tested = null;
    testMs = null;
    const t0 = performance.now();
    try {
      tested = await api.testConnection(toProfile(), password || null);
      testMs = Math.round(performance.now() - t0);
    } catch (e) {
      error = toCmdError(e).message;
    } finally {
      busy = false;
    }
  }

  async function save(connectNow: boolean) {
    busy = true;
    error = null;
    try {
      const saved = await api.saveProfile(toProfile(), passwordArg());
      setConnEnv(saved.id, envTag);
      const connectError = await onsaved(saved, connectNow);
      if (connectError) {
        form.id = saved.id;
        error = `Saved, but failed to connect: ${connectError}`;
      }
    } catch (e) {
      error = toCmdError(e).message;
    } finally {
      busy = false;
    }
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape') {
      e.preventDefault();
      if (!busy) onclose();
    } else if (modKey(e) && e.key === 'Enter') {
      e.preventDefault();
      if (!busy && canSubmit) void save(true);
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

<div
  class="fixed inset-0 top-[40px] z-40 flex items-center justify-center bg-black/60 p-4 backdrop-blur-xs"
  role="presentation"
  onclick={(e) => {
    if (e.target === e.currentTarget && !busy) onclose();
  }}
>
  <div
    role="dialog"
    aria-modal="true"
    aria-labelledby="connect-modal-title"
    class="panel flex max-h-[calc(100vh-72px)] w-full max-w-[580px] flex-col overflow-hidden rounded-lg border border-line bg-surface shadow-pop"
  >
    <header
      class="flex shrink-0 items-center justify-between border-b border-line bg-chrome px-4 py-3"
    >
      <div class="flex items-center gap-2.5">
        <div
          class="flex h-7 w-7 items-center justify-center rounded-[6px] border border-accent/35 bg-accent/15 text-accent"
        >
          <Plug size={15} />
        </div>
        <h2
          id="connect-modal-title"
          class="text-[15px] leading-5 font-semibold tracking-[-0.15px] text-fg"
        >
          {isNew ? 'New Connection' : 'Edit Connection'}
        </h2>
      </div>
      <button
        type="button"
        class="btn btn-ghost px-2 py-1"
        disabled={busy}
        onclick={onclose}
        aria-label="Close"
      >
        <span class="font-mono text-[11px]">Esc</span>
        <X size={14} />
      </button>
    </header>

    <form
      class="flex min-h-0 flex-1 flex-col"
      onsubmit={(e) => {
        e.preventDefault();
        void save(true);
      }}
    >
      <div class="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-4 py-4">
        <div class="grid grid-cols-[104px_1fr] items-center gap-3">
          <label for="c-name" class="text-[13px] font-medium text-muted">Name</label>
          <div class="flex min-w-0 items-center gap-2">
            <input
              id="c-name"
              bind:this={nameInput}
              class="input h-8 flex-1"
              bind:value={form.name}
              placeholder="Prod Active Directory"
              required
            />
            <div
              class="inline-flex shrink-0 items-center rounded-[6px] border border-line bg-chrome p-0.5"
              role="group"
              aria-label="Environment tag"
            >
              {#each ENV_TAGS as tag (tag)}
                <button
                  type="button"
                  aria-pressed={envTag === tag}
                  class="rounded-sm px-2 py-1 font-mono text-[11px] font-medium transition-colors {envTag ===
                  tag
                    ? tag === 'PROD'
                      ? 'border border-danger/30 bg-danger/15 text-danger'
                      : 'border border-transparent bg-elevated text-fg'
                    : 'border border-transparent text-muted hover:text-fg'}"
                  onclick={() => {
                    envTag = tag;
                    envTouched = true;
                  }}
                >
                  {tag}
                </button>
              {/each}
            </div>
          </div>
        </div>

        <div class="grid grid-cols-[104px_1fr] items-center gap-3">
          <label for="c-host" class="text-[13px] font-medium text-muted">Host &amp; Port</label>
          <div class="flex min-w-0 items-center gap-2">
            <input
              id="c-host"
              class="input h-8 flex-1 font-mono text-[12px]"
              bind:value={form.host}
              placeholder="ad.corp.local"
              required
            />
            <label for="c-port" class="sr-only">Port</label>
            <input
              id="c-port"
              class="input h-8 w-20 font-mono text-[12px] tabular-nums"
              type="number"
              min="1"
              max="65535"
              bind:value={form.port}
            />
          </div>
        </div>

        <div class="grid grid-cols-[104px_1fr] items-center gap-3">
          <span class="text-[13px] font-medium text-muted">Security</span>
          <div
            role="radiogroup"
            aria-label="Security"
            class="grid grid-cols-3 rounded-[6px] border border-line bg-chrome p-0.5"
          >
            {#each SECURITY_MODES as opt (opt.mode)}
              <button
                type="button"
                role="radio"
                aria-checked={form.security === opt.mode}
                class="rounded-sm px-2 py-1 text-[12px] font-medium transition-colors {form.security ===
                opt.mode
                  ? 'bg-elevated text-fg'
                  : 'text-muted hover:text-fg'}"
                onclick={() => setSecurity(opt.mode)}
              >
                {opt.label}
              </button>
            {/each}
          </div>
        </div>

        <div class="grid grid-cols-[104px_1fr] items-center gap-3">
          <label for="c-bind" class="text-[13px] font-medium text-muted">Bind DN</label>
          <input
            id="c-bind"
            class="input h-8 w-full font-mono text-[12px]"
            bind:value={form.bindDn}
            placeholder="Leave empty for anonymous bind"
          />
        </div>

        <div class="grid grid-cols-[104px_1fr] items-start gap-3">
          <label for="c-password" class="pt-1.5 text-[13px] font-medium text-muted">Password</label>
          <div class="flex min-w-0 flex-col gap-1.5">
            <div class="relative">
              <input
                id="c-password"
                class="input h-8 w-full pl-3 pr-9"
                type={showPassword ? 'text' : 'password'}
                bind:value={password}
                disabled={clearPassword}
                placeholder={isNew
                  ? 'Stored in the OS keychain'
                  : 'Leave empty to keep the stored password'}
                autocomplete="off"
              />
              <button
                type="button"
                class="absolute right-1.5 top-1/2 -translate-y-1/2 rounded p-1 text-muted hover:text-fg"
                aria-label={showPassword ? 'Hide password' : 'Show password'}
                onclick={() => (showPassword = !showPassword)}
              >
                {#if showPassword}
                  <EyeOff size={14} />
                {:else}
                  <Eye size={14} />
                {/if}
              </button>
            </div>
            {#if !isNew}
              <label class="flex cursor-pointer items-center gap-2 text-[12px] text-muted">
                <input
                  type="checkbox"
                  bind:checked={clearPassword}
                  class="h-3.5 w-3.5 accent-accent-strong"
                />
                <span>Remove the stored password</span>
              </label>
            {/if}
          </div>
        </div>

        <div class="grid grid-cols-[104px_1fr] items-center gap-3">
          <span></span>
          <label class="flex cursor-pointer items-center gap-2 text-[13px] text-fg">
            <input
              type="checkbox"
              bind:checked={form.readOnly}
              class="h-4 w-4 accent-accent-strong"
            />
            <Shield size={14} class="shrink-0 text-ok" />
            <span>Read-only (recommended for production)</span>
          </label>
        </div>

        <div class="rounded-[6px] border border-line bg-chrome/60">
          <button
            type="button"
            class="flex w-full items-center justify-between px-3 py-1.5 text-left text-[12px] font-medium text-muted hover:text-fg"
            aria-expanded={tlsOpen}
            onclick={() => (tlsOpen = !tlsOpen)}
          >
            <span>TLS &amp; Certificates</span>
            <ChevronRight size={14} class="transition-transform {tlsOpen ? 'rotate-90' : ''}" />
          </button>
          {#if tlsOpen}
            <div class="flex flex-col gap-2.5 border-t border-line px-3 pt-2.5 pb-3">
              <label class="flex cursor-pointer items-center gap-2 text-[12px] text-fg">
                <input
                  type="checkbox"
                  bind:checked={form.trustSelfSigned}
                  class="h-3.5 w-3.5 accent-accent-strong"
                />
                <span>Trust self-signed certificates (development servers only)</span>
              </label>
              <textarea
                id="c-ca"
                rows="3"
                class="input w-full resize-y font-mono text-[12px]"
                placeholder="Custom CA (PEM): -----BEGIN CERTIFICATE-----"
                aria-label="Custom CA (PEM)"
                bind:value={form.customCaPem}></textarea>
            </div>
          {/if}
        </div>

        <div class="rounded-[6px] border border-line bg-chrome/60">
          <button
            type="button"
            class="flex w-full items-center justify-between px-3 py-1.5 text-left text-[12px] font-medium text-muted hover:text-fg"
            aria-expanded={dirOpen}
            onclick={() => (dirOpen = !dirOpen)}
          >
            <span>Directory Options (Base DN, Page size)</span>
            <ChevronRight size={14} class="transition-transform {dirOpen ? 'rotate-90' : ''}" />
          </button>
          {#if dirOpen}
            <div class="grid grid-cols-[1fr_96px] gap-2 border-t border-line px-3 pt-2.5 pb-3">
              <input
                id="c-base"
                class="input h-8 font-mono text-[12px]"
                placeholder="Base DN (Auto-discover from RootDSE)"
                aria-label="Base DN"
                bind:value={form.baseDn}
              />
              <input
                id="c-page"
                type="number"
                min="50"
                max="1000"
                class="input h-8 font-mono text-[12px] tabular-nums"
                aria-label="Page size"
                title="Page size (50–1000)"
                bind:value={form.pageSize}
              />
            </div>
          {/if}
        </div>

        {#if error}
          <p
            role="alert"
            class="selectable rounded-[6px] border border-danger/35 bg-danger/10 px-3 py-2 font-mono text-[12px] text-danger"
          >
            {error}
          </p>
        {/if}
      </div>

      <footer
        class="flex shrink-0 items-center justify-between gap-2 border-t border-line bg-chrome px-4 py-3"
      >
        <div class="flex min-w-0 items-center gap-2.5">
          <button
            type="button"
            class="btn px-3 py-1.5 hover:border-accent"
            disabled={busy || !form.host.trim()}
            onclick={test}
          >
            <Zap size={13} class="text-ico-computer" />
            Test
          </button>
          {#if tested}
            <span class="truncate font-mono text-[12px] text-ok">
              Reachable · {testMs}ms · {tested.vendorName ??
                (tested.isActiveDirectory ? 'Active Directory' : 'LDAP')}
            </span>
          {/if}
        </div>

        <div class="flex shrink-0 items-center gap-2">
          <button type="button" class="btn" disabled={busy} onclick={onclose}>Cancel</button>
          <button
            type="button"
            class="btn hover:border-accent"
            disabled={busy || !canSubmit}
            onclick={() => void save(false)}
          >
            Save
          </button>
          <button
            type="submit"
            class="btn btn-primary gap-1.5 px-3 py-1.5"
            disabled={busy || !canSubmit}
          >
            Save &amp; Connect
            <span class="font-mono text-[11px] opacity-85">{MOD_LABEL}↵</span>
          </button>
        </div>
      </footer>
    </form>
  </div>
</div>
