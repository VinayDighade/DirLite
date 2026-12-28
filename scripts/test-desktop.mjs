import assert from 'node:assert/strict';
import { existsSync } from 'node:fs';
import { resolve } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

// Run against the separate E2E build and the local Docker lab only.
const application = resolve(
  process.env.DIRLITE_E2E_APP ??
    `src-tauri/target/debug/dirlite${process.platform === 'win32' ? '.exe' : ''}`,
);
assert(existsSync(application), `Build the E2E app first: ${application}`);
const driver = process.env.DIRLITE_WEBDRIVER_URL ?? 'http://127.0.0.1:4444';
const suffix = Date.now().toString(36);
const names = [`DirLite E2E Corp ${suffix}`, `DirLite E2E Mega ${suffix}`];
const created = [];
const elementKey = 'element-6066-11e4-a52e-4f735466cecf';
let session;

async function request(method, path, body) {
  const response = await fetch(`${driver}${path}`, {
    method,
    headers: { 'content-type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: AbortSignal.timeout(30000),
  });
  const data = await response.json();
  if (!response.ok || data.value?.error) {
    throw new Error(data.value?.message ?? JSON.stringify(data));
  }
  return data.value;
}

function command(method, path, body) {
  return request(method, `/session/${session}${path}`, body);
}

async function element(value, using = 'css selector') {
  const deadline = Date.now() + 20000;
  let error;
  do {
    try {
      const found = await command('POST', '/element', { using, value });
      return found[elementKey];
    } catch (e) {
      error = e;
      await delay(300);
    }
  } while (Date.now() < deadline);
  throw new Error(`Element not found: ${value}`, { cause: error });
}

async function click(value, using) {
  const id = await element(value, using);
  await command('POST', `/element/${id}/click`, {});
}

async function fill(selector, value) {
  const id = await element(selector);
  await command('POST', `/element/${id}/clear`, {});
  await command('POST', `/element/${id}/value`, { text: value });
}

const button = (text) => `//button[normalize-space(.)='${text}']`;
const clickButton = (text) => click(button(text), 'xpath');
const clickText = (text) => click(`//button[contains(normalize-space(.), '${text}')]`, 'xpath');

async function addConnection(name, port, writable = false) {
  await click('[aria-label="All saved connections"]');
  await clickButton('New connection');
  await fill('#c-name', name);
  await fill('#c-host', '127.0.0.1');
  await fill('#c-port', String(port));
  await fill(
    '#c-bind',
    port === 20389 ? 'cn=admin,dc=corp,dc=local' : 'cn=admin,dc=megacorp,dc=example',
  );
  await fill('#c-password', 'admin');
  if (writable) {
    await click("//label[contains(., 'Read-only (recommended for production)')]/input", 'xpath');
  }
  created.push(name);
  await clickButton('Save & Connect');
  await element('[aria-label="Directory tree"]');
}

async function removeConnection(name) {
  await click('[aria-label="All saved connections"]');
  await click(`[aria-label="Delete ${name}"]`);
  await clickButton('Delete');
}

try {
  const result = await request('POST', '/session', {
    capabilities: { alwaysMatch: { 'tauri:options': { application } } },
  });
  session = result.sessionId;
  assert(session, 'WebDriver did not return a session ID');
  await element('[aria-label="All saved connections"]');
  // A previous interrupted run may have left profiles in the E2E data directory.
  await addConnection(names[0], 20389, true);
  await element('[aria-label="Filter tree"]');
  await click('[aria-label="Directory tree"] [aria-label="Expand"]');
  await element('[aria-label="Directory tree"] span[title*="ou=People"]');
  await fill('[aria-label="Filter tree"]', 'People');
  await element('[aria-label="Directory tree"] span[title*="ou=People"]');
  const groupsVisible = await command('POST', '/execute/sync', {
    script:
      'return !!document.querySelector(\'[aria-label="Directory tree"] span[title*="ou=Groups"]\')',
    args: [],
  });
  assert.equal(groupsVisible, false, 'Tree filter should hide Groups');
  await fill('[aria-label="Filter tree"]', '');
  await click('[aria-label="Search"]');
  await fill('#s-base', 'dc=corp,dc=local');
  await fill('#s-filter', '(cn=John Roe)');
  await clickButton('Run');
  await click('button span[title*="John Roe"]');
  await click('[aria-label="Close search"]');
  await click('[aria-label="Refresh entry"]');
  await clickButton('Edit');
  await element('h2[title*="John Roe"]');
  await clickButton('Cancel');
  await click('button[title^="Command palette"]');
  await fill('[aria-label="Command palette"] [role="combobox"]', 'search');
  await element('[aria-label="Command palette"] [role="option"]');
  const paletteInput = await element('[aria-label="Command palette"] [role="combobox"]');
  await command('POST', `/element/${paletteInput}/value`, { text: '\uE00C' });
  await click('[aria-label="Schema"]');
  await fill('[aria-label="Search schema"]', 'inetOrgPerson');
  await clickText('inetOrgPerson');
  await click('[aria-label="Close"]');
  await addConnection(names[1], 22389);
  await element('[aria-label="Directory tree"] span[title="dc=megacorp,dc=example"]');
  await click(`[aria-label="Close ${names[0]}"]`);
  await click('[aria-label="Open or switch saved connection"]');
  await clickText(names[0]);
  await element('[aria-label="Directory tree"]');
  await element('[aria-label="Directory tree"] span[title="dc=corp,dc=local"]');
  console.log(
    'Desktop connection, tree, search, editor, refresh, palette, schema and tab flows passed.',
  );
} catch (error) {
  if (session) {
    for (const path of ['/url', '/title']) {
      try {
        const value = await command('GET', path);
        console.error(`WebDriver ${path}: ${String(value).slice(0, 4000)}`);
      } catch (diagnosticError) {
        console.error(`WebDriver ${path}: ${diagnosticError.message}`);
      }
    }
    try {
      const text = await command('POST', '/execute/sync', {
        script:
          'return {text: document.body.innerText.slice(-6000), inputs: Array.from(document.querySelectorAll("input")).map(e => ({id: e.id, value: e.type === "password" ? "" : e.value}))}',
        args: [],
      });
      console.error('Visible app state:', text);
    } catch {
      // The window may already have closed.
    }
  }
  throw error;
} finally {
  if (session) {
    for (const name of created.reverse()) {
      try {
        await removeConnection(name);
      } catch (error) {
        console.error(`Could not remove E2E profile ${name}: ${error.message}`);
        process.exitCode = 1;
      }
    }
    await command('DELETE', '').catch((error) => {
      console.error(`Could not close WebDriver session: ${error.message}`);
      process.exitCode = 1;
    });
  }
}
