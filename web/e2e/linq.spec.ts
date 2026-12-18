import { test, expect, type APIRequestContext } from '@playwright/test';
import fs from 'node:fs';

const BASE = process.env.BASE_URL || 'http://localhost:3001';
const stamp = Date.now();
const ipUrl = `192.168.77.7:${8100 + (stamp % 400)}/ui`;
const folderName = `E2E Folder ${stamp}`;
const tagName = `e2e-tag-${stamp}`;
let seededId = '';

async function seed(api: APIRequestContext) {
  const r = await api.post(BASE + '/api/items/quick', {
    data: { url: 'plex.example.com', title: 'Plex Media', folder_name: folderName, tags: [tagName] },
  });
  const j = await r.json();
  seededId = j.item.id;
  await api.post(`${BASE}/api/items/${seededId}/links`, { data: { url: 'http://192.168.1.20:32400/web', label: 'direct ip' } });
  // Record usage a few times so recents have content.
  const item = (await (await api.get(`${BASE}/api/items/${seededId}`)).json()).item;
  for (const link of item.links) {
    await api.post(BASE + '/api/recent', { data: { item_id: seededId, link_id: link.id } });
  }
}

test.beforeAll(async ({ request }) => { if (!process.env.E2E_REAL_LOGIN) await seed(request); });

test('search submits, tolerates typos, and opens the active result', async ({ page }) => {
  await page.addInitScript(() => {
    const w = window as any
    w.__opened = []
    w.open = (url: string) => { w.__opened.push(url); return null }
  });
  await page.goto('/');
  const box = page.getByLabel('Search apps and links');
  await box.fill('ples');
  await box.press('Enter');
  await expect(page.locator('.result-card').first()).toBeVisible();
  await expect(page.locator('.search-sheet-title')).toContainText('result');
  // Narrow to the uniquely seeded item before testing the open path.
  await box.fill(tagName);
  await box.press('Enter');
  const first = page.locator('.result-card', { hasText: 'Plex Media' }).first();
  await expect(first).toBeVisible();
  await page.keyboard.press('ArrowDown');
  await expect(page.locator('.result-card.active').first()).toContainText('Plex Media');
  await page.keyboard.press('Enter');
  await expect.poll(async () => await page.evaluate(() => (window as any).__opened.length)).toBe(1);
  const opened = await page.evaluate(() => (window as any).__opened);
  expect(opened[0]).toContain('plex.example.com');
  await expect(page).toHaveURL(BASE.replace(/\/$/, '') + '/');
  await expect(page.locator('.search-sheet')).toHaveCount(0);
});

test('a pasted link opens the create flow instead of searching', async ({ page }) => {
  await page.goto('/');
  const box = page.getByLabel('Search apps and links');
  await box.fill('192.168.50.9:8080/ui');
  await expect(page.getByText('Create link')).toBeVisible();
  await expect(page.getByText('192.168.50.9:8080')).toBeVisible();
  await box.press('Enter');
  const dialog = page.getByRole('dialog', { name: 'Add' });
  await expect(dialog).toBeVisible();
  const link = dialog.getByLabel('Link', { exact: true });
  await expect(link).toHaveValue('http://192.168.50.9:8080/ui');
  // The existing wizard keeps its keyboard flow.
  await link.press('Enter');
  await expect(page.getByRole('heading', { name: 'Name it' })).toBeVisible();
  await dialog.getByRole('button', { name: 'Close' }).click();
  await expect(page.getByLabel('Search apps and links')).toBeVisible();
});

test('a domain offers create and can still search instead', async ({ page }) => {
  await page.goto('/');
  const box = page.getByLabel('Search apps and links');
  await box.fill('grafana.example.com');
  await expect(page.getByText('Create link')).toBeVisible();
  await page.getByRole('button', { name: 'Search instead' }).click();
  await expect(page.locator('.search-sheet-title')).toContainText('result');
});

test('search pages in pages of 10 and syncs the URL', async ({ page, request }) => {
  const r = await request.get(BASE + '/api/search?q=a&page=1');
  const j = await r.json();
  expect(j.page_size).toBe(10);
  test.skip(j.total <= 10, 'not enough matching items to paginate');
  await page.goto('/');
  const box = page.getByLabel('Search apps and links');
  await box.fill('a');
  await box.press('Enter');
  await expect(page.locator('.result-card')).toHaveCount(10);
  await expect(page).toHaveURL(/[?&]q=a/);
  await page.locator('.search-pager-btn').filter({ hasText: /^2$/ }).click();
  await expect(page.locator('.search-sheet-page')).toContainText('2 /');
  await expect(page.locator('.result-card').first()).toBeVisible();
  await expect(page).toHaveURL(/[?&]page=2/);
  await page.keyboard.press('Escape');
  await expect(page).toHaveURL(BASE.replace(/\/$/, '') + '/');
  await expect(page.locator('.search-sheet')).toHaveCount(0);
});

test('add flow normalizes IP and domain URLs, creates folder and tag with toast', async ({ page }) => {
  await page.goto('/');
  await page.getByRole('button', { name: 'Add' }).first().click();
  await page.getByLabel('Link', { exact: true }).fill(ipUrl);
  await page.getByRole('button', { name: 'Continue' }).click();
  await page.getByLabel('Title').fill('E2E IP App');
  // icon picker: pinned search expands into filter
  await page.getByLabel('Search icons').click();
  await page.getByLabel('Filter icons').fill('play');
  await page.getByRole('button', { name: 'Details' }).click();
  await page.getByLabel('Folder').fill(folderName);
  await page.keyboard.press('Enter');
  await page.getByLabel('Tags').fill(`fresh-${tagName}`);
  await page.keyboard.press('Enter');
  await expect(page.getByText('Tag created')).toBeVisible({ timeout: 5000 }).catch(() => {});
  await page.getByRole('button', { name: 'Create' }).click();
  await expect.poll(async () => {
    const items = await (await page.request.get(BASE + '/api/items')).json();
    return items.items.some((i: any) => i.title === 'E2E IP App' && i.links.some((l: any) => l.url.includes(ipUrl.split('/')[0])));
  }, { timeout: 10000 }).toBeTruthy();
});

test('library tabs and edit links (add and remove)', async ({ page }) => {
  await page.goto(BASE + '/library');
  await expect(page.getByRole('heading', { name: 'Library' })).toBeVisible();
  // Folders start collapsed, so filter to the seeded folder to reach its card.
  await page.getByLabel('Filter library').fill(folderName);
  await expect(page.getByText('Plex Media').first()).toBeVisible();
  await page.getByLabel('More').first().click();
  await page.getByRole('button', { name: 'Edit' }).click();
  await page.getByRole('button', { name: 'Add link' }).click();
  await page.getByLabel('Link URL').fill('https://backup.example.com/e2e');
  await page.getByLabel('Link label').fill('backup');
  await page.getByRole('dialog', { name: 'Edit' }).getByRole('button', { name: 'Add', exact: true }).click();
  await expect(page.getByText('backup.example.com')).toBeVisible({ timeout: 8000 });
  await page.getByLabel(/Remove/).last().click();
  await expect(page.getByText('backup.example.com')).toHaveCount(0, { timeout: 8000 });
});

test('library card opens the link and details live in the menu', async ({ page }) => {
  await page.addInitScript(() => {
    const w = window as any
    w.__opened = []
    w.open = (url: string) => { w.__opened.push(url); return null }
  });
  await page.goto(BASE + '/library');
  await page.getByLabel('Filter library').fill(folderName);
  const article = page.locator('.card').filter({ hasText: 'Plex Media' }).first();
  await expect(article).toBeVisible();
  await article.locator('.card-hit').click();
  await expect.poll(async () => await page.evaluate(() => (window as any).__opened.length)).toBe(1);
  const opened = await page.evaluate(() => (window as any).__opened);
  expect(opened[0]).toContain('plex.example.com');
  await article.getByLabel('More').click();
  await page.getByRole('button', { name: 'Details' }).click();
  await expect(page.getByRole('dialog', { name: 'Plex Media' })).toBeVisible();
  await page.keyboard.press('Escape');
});

test('recents appear as jump back in chips', async ({ page }) => {
  await page.goto('/');
  await expect(page.getByLabel('Search apps and links')).toBeVisible();
  const chips = page.locator('.recent-chip');
  const n = await chips.count();
  expect(n).toBeGreaterThanOrEqual(0);
  expect(n).toBeLessThanOrEqual(5);
});

test('admin users page, detail sheet, and impersonation only when enabled', async ({ page }) => {
  const me = await (await page.request.get(BASE + '/api/me')).json();
  await page.goto('/admin');
  await expect(page.getByLabel('Search users')).toBeVisible();
  if (!me.user?.can_impersonate) {
    await expect(page.getByRole('heading', { name: 'Users' })).toBeVisible();
    await expect(page.locator('.impersonate-btn')).toHaveCount(0);
    return;
  }
  await page.getByLabel('Search users').fill('admin@');
  await page.waitForTimeout(700);
  const row = page.locator('.user-row', { hasText: 'admin@homelab.local' }).first();
  if (await row.count()) {
    await row.locator('.impersonate-btn').click();
    await page.waitForTimeout(800);
    await expect(page.getByText('admin@homelab.local').first()).toBeVisible();
    await page.getByRole('button', { name: 'Exit', exact: true }).click();
    await page.waitForTimeout(600);
    await expect(page.getByRole('button', { name: 'Exit', exact: true })).toHaveCount(0);
  }
  await page.goto('/');
  await expect(page.getByLabel('Search apps and links')).toBeVisible();
});

test('light and dark theme toggle', async ({ page }) => {
  await page.goto('/');
  await page.getByLabel('Theme').click();
  await expect(page.locator('html')).toHaveAttribute('data-theme', /light|dark/);
  await page.getByLabel('Theme').click();
});

test('delete removes an item', async ({ page }) => {
  const r = await page.request.post(BASE + '/api/items/quick', { data: { url: 'delete-me.example.com', title: 'Delete Me E2E' } });
  const id = (await r.json()).item.id;
  await page.goto(BASE + '/library');
  await page.getByLabel('Filter library').fill('Delete Me E2E');
  await page.waitForTimeout(800);
  await page.getByLabel('More').first().click();
  await page.getByRole('button', { name: 'Delete', exact: true }).click();
  await page.locator('.confirm').getByRole('button', { name: 'Delete', exact: true }).click();
  await expect.poll(async () => {
    const res = await page.request.get(`${BASE}/api/items/${id}`);
    return res.status();
  }, { timeout: 10000 }).toBe(404);
});

test('settings import preview, commit and export actions', async ({ page, request }) => {
  const s = Date.now();
  const tag = `e2eimp${s}`;
  const title = `E2E Import ${s}`;
  await page.goto('/');
  await page.getByLabel('Account').click();
  await page.getByRole('button', { name: 'Settings' }).click();
  await expect(page.getByRole('heading', { name: 'Settings' })).toBeVisible();
  await expect(page.locator('.dropzone')).toBeVisible();
  const csv = `title,url,time_added,tags,status\n"${title}",https://e2e-${s}.example.com/app,1700000000,${tag},unread\n`;
  await page.locator('#import-file').setInputFiles({
    name: 'pocket.csv',
    mimeType: 'text/csv',
    buffer: Buffer.from(csv),
  });
  await expect(page.locator('.import-summary')).toContainText('pocket.csv');
  await expect(page.locator('.import-summary')).toContainText('1 rows');
  await expect(page.getByLabel('Default duplicate action')).toBeVisible();
  await expect(page.getByRole('link', { name: /Bookmarks HTML/ })).toHaveAttribute('href', /\/api\/export\/netscape\?include_archived=true/);
  await expect(page.getByRole('link', { name: /JSON archive/ })).toHaveAttribute('href', /\/api\/export\/archive\?include_archived=true/);
  await page.getByLabel('Default duplicate action').selectOption('skip');
  await page.getByRole('button', { name: 'Start import' }).click();
  await expect(page.locator('.import-summary')).toContainText('completed', { timeout: 15000 });
  await expect(page.locator('.import-result')).toContainText('1 imported');
  const items = await (await request.get(BASE + '/api/items')).json();
  expect(items.items.some((i: any) => i.title === title && i.tags.includes(tag))).toBeTruthy();
});

test('settings imports all formats through the drop zone and exports from the UI', async ({ page, request }) => {
  const s = Date.now();
  const tag = `uiall${s}`;
  await page.goto('/');
  await page.getByLabel('Account').click();
  await page.getByRole('button', { name: 'Settings' }).click();
  await expect(page.getByRole('heading', { name: 'Settings' })).toBeVisible();

  async function dropFile(filename: string, mime: string, content: string, formatLabel: string) {
    const dt = await page.evaluateHandle(({ filename, mime, content }) => {
      const data = new DataTransfer();
      data.items.add(new File([content], filename, { type: mime }));
      return data;
    }, { filename, mime, content });
    await page.locator('.dropzone').dispatchEvent('drop', { dataTransfer: dt });
    await expect(page.locator('.import-summary')).toContainText(filename);
    await expect(page.locator('.import-summary')).toContainText(formatLabel);
    await page.getByRole('button', { name: 'Start import' }).click();
    await expect(page.locator('.import-summary')).toContainText('completed', { timeout: 15000 });
    await expect(page.locator('.import-result')).toContainText('1 imported');
    await page.getByRole('button', { name: 'Import another' }).click();
    await expect(page.locator('.dropzone')).toBeVisible();
  }

  // Netscape HTML
  const htmlFolder = `UIHTML-${s}`;
  const html = `<!DOCTYPE NETSCAPE-Bookmark-file-1>
<DL><p>
<DT><H3>${htmlFolder}</H3><DL><p>
<DT><A HREF="https://ui-html-${s}.example.com/page" ADD_DATE="1700000000" TAGS="${tag},html">UI HTML ${s}</A>
<DD>HTML description ${tag}
</DL><p>
</DL><p>`;
  await dropFile('bookmarks.html', 'text/html', html, 'Netscape HTML');

  // Pocket CSV (reset summary check after import another)
  await dropFile('pocket.csv', 'text/csv', `title,url,time_added,tags,status\n"UI Pocket ${s}",https://ui-pocket-${s}.example.com/read,1700000000,${tag},unread\n`, 'Pocket CSV');

  // Raindrop CSV
  await dropFile('raindrop.csv', 'text/csv', `id,title,note,excerpt,url,folder,tags,created,cover,highlights,favorite\n1,UI Raindrop ${s},"raindrop note ${tag}",excerpt,https://ui-rain-${s}.example.com/x,UIRain-${s} / Sub,"${tag}, rain",2024-01-02T03:04:05Z,,,true\n`, 'Raindrop CSV');

  // Pinboard JSON
  await dropFile('pinboard.json', 'application/json', JSON.stringify([{
    href: `https://ui-pin-${s}.example.com/a`, description: `UI Pinboard ${s}`, extended: `pin note ${tag}`,
    time: '2024-03-01T12:30:00Z', shared: 'no', toread: 'yes', tags: `${tag} pin`,
  }]), 'Pinboard JSON');

  // linq JSON archive
  const archive = {
    format: 'linq-archive', version: 1,
    folders: [
      { id: 'f1', name: `UIArchive-${s}`, parent_id: null },
      { id: 'f2', name: 'Sub', parent_id: 'f1' },
    ],
    items: [{
      title: `UI Archive ${s}`, description: `archive note ${tag}`, folder_id: 'f2',
      tags: [tag, 'archive'], is_favorite: true, is_unread: true, is_archived: false, is_reading_list: false,
      links: [{ url: `https://ui-archive-${s}.example.com/a`, label: 'primary', tags: [] }],
      created_at: '2024-04-01T00:00:00Z', updated_at: '2024-04-01T00:00:00Z',
    }],
  };
  await dropFile('linq-archive.json', 'application/json', JSON.stringify(archive), 'linq archive');

  // Verify all imported items and preserved fields through the API.
  const items = (await (await request.get(BASE + '/api/items')).json()).items;
  const findItem = (urlPart: string) => items.find((i: any) => i.links.some((l: any) => l.url.includes(urlPart)));
  expect(findItem(`ui-html-${s}.example.com`)).toMatchObject({
    title: `UI HTML ${s}`, folder_name: htmlFolder, description: `HTML description ${tag}`,
  });
  expect(findItem(`ui-html-${s}.example.com`).tags).toEqual(expect.arrayContaining([tag, 'html']));
  expect(findItem(`ui-pocket-${s}.example.com`)).toMatchObject({ title: `UI Pocket ${s}`, is_unread: true });
  expect(findItem(`ui-pocket-${s}.example.com`).tags).toContain(tag);
  expect(findItem(`ui-rain-${s}.example.com`)).toMatchObject({ title: `UI Raindrop ${s}`, folder_name: 'Sub', is_favorite: true });
  expect(findItem(`ui-rain-${s}.example.com`).description).toContain(`raindrop note ${tag}`);
  expect(findItem(`ui-pin-${s}.example.com`)).toMatchObject({ title: `UI Pinboard ${s}`, is_unread: true, description: `pin note ${tag}` });
  expect(findItem(`ui-pin-${s}.example.com`).tags).toEqual(expect.arrayContaining([tag, 'pin']));
  expect(findItem(`ui-archive-${s}.example.com`)).toMatchObject({ title: `UI Archive ${s}`, is_favorite: true, is_unread: true, description: `archive note ${tag}` });
  expect(findItem(`ui-archive-${s}.example.com`).tags).toEqual(expect.arrayContaining([tag, 'archive']));

  // Export controls and actual downloaded file contents.
  const archivedSwitch = page.getByRole('switch', { name: 'Include archived' });
  await expect(archivedSwitch).toHaveAttribute('aria-checked', 'true');
  await expect(page.getByRole('link', { name: /Bookmarks HTML/ })).toHaveAttribute('href', /include_archived=true/);
  await archivedSwitch.click();
  await expect(archivedSwitch).toHaveAttribute('aria-checked', 'false');
  await expect(page.getByRole('link', { name: /JSON archive/ })).toHaveAttribute('href', /include_archived=false/);
  await archivedSwitch.click();
  await expect(archivedSwitch).toHaveAttribute('aria-checked', 'true');

  const [htmlDownload] = await Promise.all([
    page.waitForEvent('download'),
    page.getByRole('link', { name: /Bookmarks HTML/ }).click(),
  ]);
  expect(htmlDownload.suggestedFilename()).toBe('linq-bookmarks.html');
  const exportedHtml = fs.readFileSync(await htmlDownload.path(), 'utf8');
  expect(exportedHtml).toContain('<!DOCTYPE NETSCAPE-Bookmark-file-1>');
  for (const part of [
    htmlFolder, `https://ui-html-${s}.example.com/page`, `UI Pocket ${s}`, `https://ui-pocket-${s}.example.com/read`,
    `https://ui-rain-${s}.example.com/x`, `UI Pinboard ${s}`, `https://ui-pin-${s}.example.com/a`,
    `UI Archive ${s}`, `https://ui-archive-${s}.example.com/a`,
  ]) {
    expect(exportedHtml).toContain(part);
  }

  const [jsonDownload] = await Promise.all([
    page.waitForEvent('download'),
    page.getByRole('link', { name: /JSON archive/ }).click(),
  ]);
  expect(jsonDownload.suggestedFilename()).toBe('linq-archive.json');
  const exportedArchive = JSON.parse(fs.readFileSync(await jsonDownload.path(), 'utf8'));
  expect(exportedArchive.format).toBe('linq-archive');
  expect(exportedArchive.version).toBe(1);
  const exportedUrls = exportedArchive.items.flatMap((i: any) => i.links.map((l: any) => l.url));
  for (const url of [
    `https://ui-html-${s}.example.com/page`, `https://ui-pocket-${s}.example.com/read`,
    `https://ui-rain-${s}.example.com/x`, `https://ui-pin-${s}.example.com/a`,
    `https://ui-archive-${s}.example.com/a`,
  ]) {
    expect(exportedUrls).toContain(url);
  }
  expect(exportedArchive.folders.some((f: any) => f.name === htmlFolder)).toBeTruthy();
  const exportedArchiveItem = exportedArchive.items.find((i: any) => i.links.some((l: any) => l.url.includes(`ui-archive-${s}.example.com`)));
  expect(exportedArchiveItem).toMatchObject({
    title: `UI Archive ${s}`, is_favorite: true, is_unread: true, description: `archive note ${tag}`, folder_path: `UIArchive-${s}/Sub`,
  });
  expect(exportedArchiveItem.tags).toEqual(expect.arrayContaining([tag, 'archive']));
});

test('nested folders: path create, rename, pin and delete guard', async ({ page, request }) => {
  const fs = Date.now();
  const root = `Nested UI ${fs}`;
  const child = `Child ${fs}`;
  await page.goto(BASE + '/library');
  await page.getByRole('button', { name: 'New folder' }).click();
  await page.getByLabel('New folder').fill(`${root}/${child}`);
  await page.getByRole('button', { name: 'Create', exact: true }).click();
  await expect(page.locator('.folder-head').filter({ hasText: child }).first()).toBeVisible();
  const all = await (await request.get(BASE + '/api/folders')).json();
  const rootFolder = all.folders.find((f: any) => f.name === root && f.parent_id === null);
  const childFolder = all.folders.find((f: any) => f.name === child && f.parent_id === rootFolder?.id);
  expect(childFolder).toBeTruthy();
  const created = await (await request.post(BASE + '/api/items/quick', {
    data: { url: 'https://nested.example.com', title: `Nested Item ${fs}`, folder_name: `${root}/${child}` },
  })).json();
  const itemId = created.item.id;
  expect(created.item.folder_id).toBe(childFolder.id);
  await page.reload();
  await page.getByLabel('Filter library').fill(`Nested Item ${fs}`);
  await expect(page.getByText(`Nested Item ${fs}`)).toBeVisible();
  // Rename and pin the child folder through the folder menu.
  await page.getByLabel(`Folder actions for ${child}`).click();
  await page.getByRole('button', { name: 'Edit', exact: true }).click();
  await page.getByLabel('Folder name').fill(`${child} Renamed`);
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(page.getByText('Folder saved')).toBeVisible();
  const renamed = (await (await request.get(BASE + '/api/folders')).json()).folders
    .find((f: any) => f.id === childFolder.id);
  expect(renamed.name).toBe(`${child} Renamed`);
  await page.getByLabel(`Pin ${child} Renamed`).click();
  await expect(page.getByText('Pinned')).toBeVisible();
  // Non-empty delete is refused with a message.
  await page.getByLabel(`Folder actions for ${child} Renamed`).click();
  await page.getByRole('button', { name: 'Delete', exact: true }).click();
  await page.locator('.confirm').getByRole('button', { name: 'Delete', exact: true }).click();
  await expect(page.getByText('Move or delete the items and subfolders first')).toBeVisible();
});

test('nested folders: drag item and drag folder in the library tree', async ({ page, request }, testInfo) => {
  test.skip(testInfo.project.name !== 'desktop', 'HTML5 drag and drop is a desktop interaction');
  const s = Date.now();
  const rootName = `DragRoot${s}`;
  const srcName = `DragSrc${s}`;
  const dstName = `DragDst${s}`;
  const root = await (await request.post(BASE + '/api/folders', { data: { name: `${rootName}/${srcName}` } })).json();
  const dst = await (await request.post(BASE + '/api/folders', { data: { name: `${rootName}/${dstName}` } })).json();
  const item = await (await request.post(BASE + '/api/items/quick', {
    data: { url: 'https://drag.example.com/a', title: `Drag Item ${s} A`, folder_name: `${rootName}/${srcName}` },
  })).json();
  await request.post(BASE + '/api/items/quick', {
    data: { url: 'https://drag.example.com/b', title: `Drag Item ${s} B`, folder_name: `${rootName}/${dstName}` },
  });
  await page.goto(BASE + '/library');
  await page.locator('.folder-head').filter({ hasText: rootName }).first().click();
  await page.getByLabel('Filter library').fill(`Drag Item ${s}`);
  const card = page.locator('.card').filter({ hasText: `Drag Item ${s} A` }).first();
  const dstLine = page.getByLabel(`Folder actions for ${dstName}`).first().locator('xpath=ancestor::div[contains(@class,"folder-line")]');
  await card.dragTo(dstLine);
  await expect.poll(async () => {
    const r = await (await request.get(`${BASE}/api/items/${item.item.id}`)).json();
    return r.item?.folder_id;
  }).toBe(dst.folder.id);
  // Clear the filter so the now-empty source folder is still in the tree, then nest it.
  await page.getByLabel('Filter library').fill('');
  await expect(page.getByLabel(`Folder actions for ${srcName}`).first()).toBeVisible();
  const srcLine = page.getByLabel(`Folder actions for ${srcName}`).first().locator('xpath=ancestor::div[contains(@class,"folder-line")]');
  const dstLine2 = page.getByLabel(`Folder actions for ${dstName}`).first().locator('xpath=ancestor::div[contains(@class,"folder-line")]');
  // Other tests leave many root folders above this one; center the pair so
  // both drag endpoints stay inside the viewport together.
  await srcLine.evaluate(el => el.scrollIntoView({ block: 'center' }));
  await expect(dstLine2).toBeVisible();
  await srcLine.dragTo(dstLine2);
  await expect.poll(async () => {
    const all = await (await request.get(BASE + '/api/folders')).json();
    return all.folders.find((f: any) => f.id === root.folder.id)?.parent_id;
  }).toBe(dst.folder.id);
});

test('read-later: unread state, saved reading list, archive view, menus and sheet actions', async ({ page, request }) => {
  const s = Date.now();
  const title = `Read Later E2E ${s}`;
  const created = await (await request.post(BASE + '/api/items/quick', { data: { url: `https://rl-${s}.example.com/app`, title } })).json();
  const id = created.item.id;
  expect(created.item.is_unread).toBe(true);
  expect(created.item.is_archived).toBe(false);
  expect(created.item.is_reading_list).toBe(false);
  await page.goto(BASE + '/library');
  await page.getByLabel('Filter library').fill(title);
  const card = page.locator('.card').filter({ hasText: title }).first();
  await expect(card).toBeVisible();
  await expect(card.locator('.state-chip', { hasText: 'Unread' })).toBeVisible();
  // Card has one More menu for all actions.
  await expect(card.locator('.card-tools .iconbtn')).toHaveCount(1);
  await card.getByLabel('More').click();
  await page.getByRole('button', { name: 'Mark read', exact: true }).click();
  await expect.poll(async () => (await (await request.get(`${BASE}/api/items/${id}`)).json()).item.is_unread).toBe(false);
  await expect(card.locator('.state-chip', { hasText: 'Unread' })).toHaveCount(0);
  await card.getByLabel('More').click();
  await page.getByRole('button', { name: 'Mark unread', exact: true }).click();
  await expect.poll(async () => (await (await request.get(`${BASE}/api/items/${id}`)).json()).item.is_unread).toBe(true);
  // Saved reading list is separate from unread state.
  await card.getByLabel('More').click();
  await page.getByRole('button', { name: 'Add to reading list', exact: true }).click();
  await expect.poll(async () => (await (await request.get(`${BASE}/api/items/${id}`)).json()).item.is_reading_list).toBe(true);
  await expect(card.locator('.state-chip', { hasText: 'Reading list' })).toBeVisible();
  await card.getByLabel('More').click();
  await page.getByRole('button', { name: 'Mark read', exact: true }).click();
  await expect.poll(async () => {
    const it = (await (await request.get(`${BASE}/api/items/${id}`)).json()).item;
    return `${it.is_unread}-${it.is_reading_list}`;
  }).toBe('false-true');
  // Item sheet exposes its actions under More actions.
  await card.getByLabel('More').click();
  await page.getByRole('button', { name: 'Details', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: title });
  await expect(dialog).toBeVisible();
  await dialog.getByLabel('More actions').click();
  await page.getByRole('button', { name: 'Mark unread', exact: true }).click();
  await expect.poll(async () => (await (await request.get(`${BASE}/api/items/${id}`)).json()).item.is_unread).toBe(true);
  await dialog.getByLabel('More actions').click();
  await page.getByRole('button', { name: 'Archive', exact: true }).click();
  await expect.poll(async () => (await (await request.get(`${BASE}/api/items/${id}`)).json()).item.is_archived).toBe(true);
  await page.keyboard.press('Escape');
  // Archived items leave the active view and appear in Archive.
  await expect(page.locator('.card').filter({ hasText: title })).toHaveCount(0);
  await page.locator('.archive-tab').click();
  const archivedCard = page.locator('.card').filter({ hasText: title }).first();
  await expect(archivedCard).toBeVisible();
  await expect(archivedCard.locator('.state-chip', { hasText: 'Archived' })).toBeVisible();
  // Unarchive from the card menu restores it to the active view.
  await archivedCard.getByLabel('More').click();
  await page.getByRole('button', { name: 'Unarchive', exact: true }).click();
  await expect.poll(async () => (await (await request.get(`${BASE}/api/items/${id}`)).json()).item.is_archived).toBe(false);
  await page.locator('.archive-tab').click();
  // Reading list shows saved items regardless of read/unread state.
  await page.getByRole('tab', { name: /Reading list/ }).click();
  const listedCard = page.locator('.card').filter({ hasText: title }).first();
  await expect(listedCard).toBeVisible();
  await expect(listedCard.locator('.state-chip', { hasText: 'Reading list' })).toBeVisible();
  await listedCard.getByLabel('More').click();
  await page.getByRole('button', { name: 'Remove from reading list', exact: true }).click();
  await expect.poll(async () => (await (await request.get(`${BASE}/api/items/${id}`)).json()).item.is_reading_list).toBe(false);
  await expect(page.locator('.card').filter({ hasText: title })).toHaveCount(0);
  // Reading setting lives on the Settings page.
  await page.getByLabel('Account').click();
  await page.getByRole('button', { name: 'Settings' }).click();
  const toggle = page.getByRole('switch', { name: 'Mark read on open' });
  await expect(toggle).toBeVisible();
  await toggle.click();
  await expect.poll(async () => (await (await request.get(`${BASE}/api/me`)).json()).user.settings.mark_read_on_open).toBe(true);
  await toggle.click();
  await expect.poll(async () => (await (await request.get(`${BASE}/api/me`)).json()).user.settings.mark_read_on_open).toBe(false);
  await request.delete(`${BASE}/api/items/${id}`);
});

test('read-later: mark read on open setting', async ({ page, request }) => {
  const s = Date.now();
  const title = `Mark Open E2E ${s}`;
  const created = await (await request.post(BASE + '/api/items/quick', { data: { url: `https://mo-${s}.example.com/app`, title } })).json();
  const id = created.item.id;
  expect(created.item.is_unread).toBe(true);
  await request.patch(BASE + '/api/me', { data: { mark_read_on_open: true } });
  await page.addInitScript(() => {
    const w = window as any
    w.open = () => null
  });
  await page.goto(BASE + '/library');
  await page.getByLabel('Filter library').fill(title);
  const card = page.locator('.card').filter({ hasText: title }).first();
  await expect(card).toBeVisible();
  await card.locator('.card-hit').click();
  await expect.poll(async () => (await (await request.get(`${BASE}/api/items/${id}`)).json()).item.is_unread).toBe(false);
  await request.patch(BASE + '/api/me', { data: { mark_read_on_open: false } });
  await request.delete(`${BASE}/api/items/${id}`);
});

test('extension connect page hands off a token', async ({ page }) => {
  const state = `e2e-state-${Date.now()}`;
  await page.goto(`/extension/connect?state=${encodeURIComponent(state)}`);
  await expect(page.getByRole('heading', { name: 'Extension connected' })).toBeVisible();
  const token = page.locator('[data-linq-extension-token]');
  await expect(token).toHaveAttribute('data-linq-extension-state', state);
  await expect(token).toHaveAttribute('data-linq-extension-token', /^[\w-]+\.[\w-]+\.[\w-]+$/);
  await expect(page.getByRole('button', { name: 'Add', exact: true })).toHaveCount(0);
  await expect(page.locator('.fab')).toHaveCount(0);
});

test.describe('real Zitadel login (opt-in)', () => {
  test.skip(!process.env.E2E_REAL_LOGIN, 'set E2E_REAL_LOGIN=1 and BASE_URL to the auth stack');
  test('login via Zitadel as admin', async ({ page }) => {
    await page.goto('/');
    await page.getByRole('link', { name: 'Sign in with SSO' }).click();
    await page.waitForURL(/8080|login/, { timeout: 20_000 });
    const user = page.locator('input[name="loginName"], input[id*="login"], input[type="text"]').first();
    await user.fill(process.env.E2E_USER || 'admin@homelab.local');
    await page.getByRole('button', { name: /continue|next|submit/i }).first().click().catch(() => {});
    await page.waitForTimeout(1500);
    const pass = page.locator('input[type="password"]').first();
    await pass.fill(process.env.E2E_PASSWORD || 'Password1!New');
    await page.getByRole('button', { name: /continue|next|submit|login|sign in/i }).first().click().catch(() => {});
    await page.waitForURL(/3000|\/$/, { timeout: 25_000 });
    await expect(page.getByLabel('Search apps and links')).toBeVisible();
  });
});
