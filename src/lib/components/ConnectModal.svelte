<script lang="ts">
  import { untrack } from 'svelte';
  import { api, toCmdError } from '../ipc';
  import type { ConnectionProfile, SecurityMode, ServerInfo } from '../types';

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
  let busy = $state(false);
  let error = $state<string | null>(null);
  let tested = $state<ServerInfo | null>(null);
  const isNew = $derived(form.id === '');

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
  }

  async function test() {
    busy = true;
    error = null;
    tested = null;
    try {
      tested = await api.testConnection(toProfile(), password || null);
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
      onclose();
    }
  }
</script>

<svelte:window onkeydown={onKeydown} />

<div class="fixed inset-0 z-40 flex items-center justify-center bg-black/40 p-4">
  <div
    class="panel flex max-h-[calc(100vh-32px)] w-[560px] flex-col overflow-hidden"
    role="dialog"
    aria-modal="true"
    aria-labelledby="connect-title"
  >
    <header class="border-b border-line px-4 py-3">
      <h2 id="connect-title" class="text-[15px] font-semibold">
        {isNew ? 'New Connection' : 'Edit Connection'}
      </h2>
    </header>

    <form
      class="grid grid-cols-[130px_1fr] items-center gap-x-3 gap-y-2 overflow-auto px-4 py-3"
      onsubmit={(e) => {
        e.preventDefault();
        void save(true);
      }}
    >
      <label for="c-name">Name</label>
      <input
        id="c-name"
        class="input"
        bind:value={form.name}
        placeholder="Prod Active Directory"
        required
      />

      <label for="c-host">Host</label>
      <div class="flex gap-2">
        <input
          id="c-host"
          class="input flex-1"
          bind:value={form.host}
          placeholder="ad.corp.local"
          required
        />
        <label for="c-port" class="sr-only">Port</label>
        <input
          id="c-port"
          class="input w-24"
          type="number"
          min="1"
          max="65535"
          bind:value={form.port}
        />
      </div>

      <label for="c-security">Security</label>
      <select
        id="c-security"
        class="input"
        value={form.security}
        onchange={(e) => setSecurity(e.currentTarget.value as SecurityMode)}
      >
        <option value="plain">Plain (no TLS)</option>
        <option value="startTls">StartTLS</option>
        <option value="ldaps">LDAPS</option>
      </select>

      <span></span>
      <label class="flex items-center gap-2">
        <input type="checkbox" bind:checked={form.trustSelfSigned} />
        Trust self-signed certificates (development servers only)
      </label>

      <label for="c-ca" class="self-start pt-1">Custom CA (PEM)</label>
      <textarea
        id="c-ca"
        class="input h-16 font-mono text-[11px]"
        bind:value={form.customCaPem}
        placeholder="-----BEGIN CERTIFICATE-----"></textarea>

      <label for="c-bind">Bind DN</label>
      <input
        id="c-bind"
        class="input"
        bind:value={form.bindDn}
        placeholder="Leave empty for anonymous bind"
      />

      <label for="c-password">Password</label>
      <div class="flex flex-col gap-1">
        <input
          id="c-password"
          class="input"
          type="password"
          autocomplete="off"
          bind:value={password}
          disabled={clearPassword}
          placeholder={isNew
            ? 'Stored in the OS keychain'
            : 'Leave empty to keep the stored password'}
        />
        {#if !isNew}
          <label class="flex items-center gap-2 text-xs text-muted">
            <input type="checkbox" bind:checked={clearPassword} />
            Remove the stored password
          </label>
        {/if}
      </div>

      <label for="c-base">Base DN</label>
      <input
        id="c-base"
        class="input"
        bind:value={form.baseDn}
        placeholder="Auto-discover from RootDSE"
      />

      <label for="c-page">Page size</label>
      <input
        id="c-page"
        class="input w-24"
        type="number"
        min="50"
        max="1000"
        bind:value={form.pageSize}
      />

      <span></span>
      <label class="flex items-center gap-2">
        <input type="checkbox" bind:checked={form.readOnly} />
        Read-only (recommended for production)
      </label>

      {#if tested}
        <p class="col-span-2 rounded-md bg-ok/10 px-3 py-2 text-ok">
          Connected: {tested.vendorName ?? 'LDAP server'}{tested.vendorVersion
            ? ` ${tested.vendorVersion}`
            : ''}
          · {tested.namingContexts.length} naming context(s){tested.isActiveDirectory
            ? ' · Active Directory'
            : ''}
        </p>
      {/if}
      {#if error}
        <p class="selectable col-span-2 rounded-md bg-danger/10 px-3 py-2 text-danger">
          {error}
        </p>
      {/if}
      <button type="submit" class="hidden" tabindex="-1" aria-label="Save and connect"></button>
    </form>

    <footer class="flex items-center gap-2 border-t border-line bg-chrome px-4 py-3">
      <button type="button" class="btn" disabled={busy} onclick={test}>Test</button>
      <span class="flex-1"></span>
      <button type="button" class="btn" onclick={onclose}>Cancel</button>
      <button type="button" class="btn" disabled={busy} onclick={() => save(false)}>Save</button>
      <button type="button" class="btn btn-primary" disabled={busy} onclick={() => save(true)}>
        Save &amp; Connect
      </button>
    </footer>
  </div>
</div>
