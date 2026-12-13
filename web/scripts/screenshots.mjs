// Capture README/report screenshots against a DISABLE_AUTH instance.
// Usage: BASE_URL=http://localhost:3001 node web/scripts/screenshots.mjs
import { chromium } from 'playwright-core';
import { mkdir } from 'node:fs/promises';

const BASE = process.env.BASE_URL || 'http://localhost:3001';
const OUT = new URL('../../docs/assets/', import.meta.url).pathname;
await mkdir(OUT, { recursive: true });

async function api(path, opts = {}) {
  const r = await fetch(BASE + path, { headers: { 'Content-Type': 'application/json' }, ...opts });
  return r.json().catch(() => ({}));
}
async function seed() {
  const items = [
    ['Plex Media', 'plex.example.com', 'Movies and shows'],
    ['Grafana', 'grafana.local', 'Homelab metrics'],
    ['Home Assistant', 'ha.local:8123', 'House controls'],
    ['Photo Library', 'photos.example.com/library', 'Family photos'],
    ['Wiki', 'wiki.example.com/docs/home', 'Homelab notes'],
  ];
  const created = [];
  for (const [title, url, desc] of items) {
    const r = await api('/api/items/quick', { method: 'POST', body: JSON.stringify({ url, title, description: desc, folder_name: 'Homelab', tags: ['infra'] }) });
    if (r.item) {
      await api(`/api/items/${r.item.id}/links`, { method: 'POST', body: JSON.stringify({ url: 'http://192.168.1.5:32400', label: 'direct ip' }) });
      await api(`/api/items/${r.item.id}/links`, { method: 'POST', body: JSON.stringify({ url: 'https://vpn.example.com/' + title.toLowerCase().replace(/\s+/g, '-'), label: 'vpn' }) });
      created.push(r.item);
    }
  }
  // 3 most used + 2 last used for recents grouping
  const counts = [5, 4, 3, 1, 1];
  for (let idx = 0; idx < created.length; idx++) {
    const item = (await api(`/api/items/${created[idx].id}`)).item;
    if (!item) continue;
    for (let i = 0; i < counts[idx]; i++) {
      await api('/api/recent', { method: 'POST', body: JSON.stringify({ item_id: item.id, link_id: item.links[0].id }) });
      await new Promise(r => setTimeout(r, 30));
    }
  }
  return created[0];
}

const browser = await chromium.launch();
try {
  const first = await seed();
  const ctx = await browser.newContext({ viewport: { width: 1280, height: 800 } });
  const page = await ctx.newPage();
  await page.goto(BASE + '/');
  await page.evaluate(() => localStorage.setItem('theme', 'dark'));
  await page.reload();
  await page.getByLabel('Search apps and links').click();
  await page.waitForTimeout(900);
  await page.screenshot({ path: OUT + 'home-recents-dark.png' });

  await page.getByLabel('Search apps and links').fill('grafna');
  await page.waitForTimeout(900);
  await page.screenshot({ path: OUT + 'home-search-dark.png' });
  await page.keyboard.press('Escape');

  await page.getByLabel('Library').click();
  await page.waitForTimeout(900);
  await page.screenshot({ path: OUT + 'library-dark.png' });

  console.log('screenshots written to', OUT);
} finally {
  await browser.close();
}
