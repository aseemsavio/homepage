// Real Zitadel login check: logs in as E2E_USER, then reports /api/me,
// /api/users status (403 expected for non-admins), impersonation header
// effect, and session cookie flags. Usage:
//   BASE_URL=http://localhost:3000 E2E_USER=user@homelab.local E2E_PASSWORD='...' node web/scripts/real-auth-check.mjs
import { chromium } from 'playwright-core';

const BASE = process.env.BASE_URL || 'http://localhost:3000';
const USER = process.env.E2E_USER || 'user@homelab.local';
const PASS = process.env.E2E_PASSWORD || 'Password1!New';

const browser = await chromium.launch();
const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
const page = await ctx.newPage();
await page.goto(BASE + '/');
await page.getByRole('link', { name: 'Sign in with SSO' }).click();
await page.waitForURL(/8080|login/, { timeout: 20000 });
await page.locator('input[name="loginName"], input[id*="login"], input[type="text"]').first().fill(USER);
await page.getByRole('button', { name: /continue|next|submit/i }).first().click();
await page.waitForTimeout(1200);
await page.locator('input[type="password"]').first().fill(PASS);
await page.getByRole('button', { name: /continue|next|submit|login|sign in/i }).first().click();
await page.waitForURL(/3000|\/$/, { timeout: 25000 });
await page.waitForTimeout(1000);

const cookies = await ctx.cookies();
for (const c of cookies.filter(c => c.name.includes('homepage'))) {
  console.log(`cookie ${c.name} httpOnly=${c.httpOnly} sameSite=${c.sameSite} secure=${c.secure} path=${c.path}`);
}
const result = await page.evaluate(async () => {
  const me = await (await fetch('/api/me')).json();
  const usersRes = await fetch('/api/users');
  const usersBody = await usersRes.text();
  const imp = await (await fetch('/api/me', { headers: { 'X-Impersonate-Email': 'admin@homelab.local' } })).json();
  return { me, usersStatus: usersRes.status, usersBody: usersBody.slice(0, 120), impersonating: imp.user?.impersonating ?? null, isAdmin: imp.user?.is_admin, canImpersonate: imp.user?.can_impersonate };
});
console.log(JSON.stringify(result, null, 2));
await browser.close();
