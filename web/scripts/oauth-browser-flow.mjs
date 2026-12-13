// End-to-end browser OAuth flow against the real stack, mimicking what
// OpenCode (or any MCP client) does: DCR → browser login at Zitadel →
// bridge consent screen → code → token exchange → MCP call.
// Usage: BASE_URL=http://localhost:3000 node web/scripts/oauth-browser-flow.mjs
import { chromium } from 'playwright-core';
import { createHash, randomBytes } from 'node:crypto';

const BASE = (process.env.BASE_URL || 'http://localhost:3000').replace(/\/$/, '');
const USER = process.env.E2E_USER || 'admin@homelab.local';
const PASS = process.env.E2E_PASSWORD || 'Password1!New';
const REDIRECT = 'http://127.0.0.1:19876/callback';
let failures = 0;
const check = (name, ok, detail = '') => { console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}  ${detail}`); if (!ok) failures++; };
const b64url = (buf) => Buffer.from(buf).toString('base64url');

function pkce() {
  const verifier = b64url(randomBytes(32));
  const challenge = b64url(createHash('sha256').update(verifier).digest());
  return { verifier, challenge };
}

// 1) Dynamic client registration (what OpenCode does — no pre-registered client, no config tokens)
const regRes = await fetch(`${BASE}/oauth/register`, {
  method: 'POST',
  headers: { 'Content-Type': 'application/json' },
  body: JSON.stringify({
    client_name: 'OpenCode (browser flow test)',
    redirect_uris: [REDIRECT],
    grant_types: ['authorization_code', 'refresh_token'],
    response_types: ['code'],
    scope: 'openid profile email offline_access',
    token_endpoint_auth_method: 'client_secret_basic',
  }),
});
const reg = await regRes.json();
check('dynamic client registration', regRes.status === 201 && !!reg.client_id, `status=${regRes.status} client=${(reg.client_id || '').slice(0, 8)}…`);
const { client_id, client_secret } = reg;

// 2) Browser: authorize → Zitadel login → consent → Allow
const browser = await chromium.launch();
const ctx = await browser.newContext({ viewport: { width: 1280, height: 900 } });
const page = await ctx.newPage();
let capturedCallback = '';
page.on('request', (req) => { if (req.url().startsWith(REDIRECT)) capturedCallback = req.url(); });
page.on('requestfailed', (req) => { if (req.url().startsWith(REDIRECT)) capturedCallback = req.url(); });
await page.route('http://127.0.0.1:19876/**', async (route) => {
  capturedCallback = route.request().url();
  await route.abort();
});

async function authorizeOnce(label) {
  const { verifier, challenge } = pkce();
  const state = b64url(randomBytes(12));
  const qs = new URLSearchParams({
    response_type: 'code', client_id, redirect_uri: REDIRECT,
    scope: 'openid profile email offline_access', state,
    code_challenge: challenge, code_challenge_method: 'S256',
  });
  const authUrl = `${BASE}/oauth/authorize?${qs}`;
  capturedCallback = '';
  try {
    await page.goto(authUrl, { waitUntil: 'domcontentloaded', timeout: 30000 });
  } catch { /* navigation to loopback callback with nothing listening errors — URL still carries the code */ }
  const landed = capturedCallback || page.url();
  return { verifier, state, landed };
}

let first = await authorizeOnce('first');
if (!first.landed.includes('8080')) {
  // Login may already be complete on a later run within this context; otherwise do Zitadel login.
  console.log('  (landed at:', first.landed.slice(0, 120), ')');
}
if (page.url().includes('8080') || first.landed.includes('8080')) {
  await page.locator('input[name="loginName"], input[id*="login"], input[type="text"]').first().fill(USER);
  await page.getByRole('button', { name: /continue|next|submit/i }).first().click();
  await page.waitForTimeout(1200);
  await page.locator('input[type="password"]').first().fill(PASS);
  await page.getByRole('button', { name: /continue|next|submit|login|sign in/i }).first().click();
  await page.waitForTimeout(2500);
}
const bodyText = await page.locator('body').innerText().catch(() => '');
check('consent screen shown after login', bodyText.includes('Allow access') && bodyText.includes('127.0.0.1'), bodyText.slice(0, 120).replace(/\n/g, ' '));
await page.getByRole('button', { name: 'Allow', exact: true }).click();
await page.waitForTimeout(1500).catch(() => {});
if (capturedCallback) first.landed = capturedCallback;
check('allow redirects to loopback callback with code+state',
  first.landed.startsWith(REDIRECT) && first.landed.includes('code=') && first.landed.includes(`state=${first.state}`),
  first.landed.slice(0, 100));

// 3) Token exchange (client_secret_basic + PKCE verifier)
async function exchange(code, verifier) {
  const basic = Buffer.from(`${client_id}:${client_secret}`).toString('base64');
  const res = await fetch(`${BASE}/oauth/token`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/x-www-form-urlencoded', Authorization: `Basic ${basic}` },
    body: new URLSearchParams({ grant_type: 'authorization_code', code, redirect_uri: REDIRECT, code_verifier: verifier }),
  });
  return { status: res.status, body: await res.json() };
}
const code1 = new URL(first.landed).searchParams.get('code');
const tok1 = await exchange(code1, first.verifier);
check('token exchange', tok1.status === 200 && !!tok1.body.access_token && !!tok1.body.refresh_token, `status=${tok1.status}`);

// 4) MCP call with the browser-issued token
async function mcpCall(token, method, params = {}, id = 1) {
  const res = await fetch(`${BASE}/mcp`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${token}` },
    body: JSON.stringify({ jsonrpc: '2.0', id, method, params }),
  });
  return { status: res.status, body: await res.json() };
}
const init = await mcpCall(tok1.body.access_token, 'initialize', { protocolVersion: '2024-11-05', capabilities: {}, clientInfo: { name: 'browser-flow-test', version: '1' } });
check('mcp initialize with browser token', init.status === 200 && init.body.result?.serverInfo?.name === 'homepage');
const stats = await mcpCall(tok1.body.access_token, 'tools/call', { name: 'get_stats', arguments: {} }, 2);
check('mcp get_stats with browser token', stats.status === 200 && 'items' in (stats.body.result?.structuredContent ?? {}), JSON.stringify(stats.body.result?.structuredContent ?? stats.body).slice(0, 100));

// 5) Second authorize: consent already stored for this user+client → straight to code
const second = await authorizeOnce('second');
check('second authorize skips consent (stored consent)', second.landed.startsWith(REDIRECT) && second.landed.includes('code='), second.landed.slice(0, 100));
const code2 = new URL(second.landed).searchParams.get('code');
const tok2 = await exchange(code2, second.verifier);
check('second code exchange works', tok2.status === 200 && !!tok2.body.access_token, `status=${tok2.status}`);

await browser.close();
console.log(failures ? `\nBROWSER FLOW FAILED (${failures})` : '\nBROWSER FLOW PASSED');
process.exit(failures ? 1 : 0);
