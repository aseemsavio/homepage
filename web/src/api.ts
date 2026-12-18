export type ItemLink = { id: string; item_id: string; url: string; label: string | null; icon: string | null; tags: string[]; sort_order: number }
export type Item = { id: string; folder_id: string | null; folder_name: string | null; title: string; description: string | null; icon: string; color: string; type: 'app'|'link'|'note'|'bookmark'|'service'|string; is_favorite: boolean; is_unread: boolean; is_archived: boolean; is_reading_list: boolean; tags: string[]; links: ItemLink[]; created_at: string; updated_at: string }
export type Folder = { id: string; name: string; color: string | null; icon: string | null; sort_order: number; is_default: boolean; parent_id: string | null; is_pinned: boolean }
export type Tag = { id: string; name: string; color: string | null }
export type User = { id: string; sub: string; effective_id: string; email: string; display_name: string | null; avatar_url: string | null; is_admin: boolean; can_impersonate: boolean; impersonating: string | null; via: string; settings?: { mark_read_on_open: boolean } }
export type AdminUser = { id: string; oidc_sub: string; email: string; display_name: string | null; avatar_url: string | null; is_admin: boolean; can_impersonate: boolean; created_at: string; last_seen_at: string | null; item_count: number; link_count: number }
export type RecentEntry = { item: Item; link_id: string; access_count?: number }
export type RecentGroups = { frequent: RecentEntry[]; recent: RecentEntry[]; count: number }
export type ExtensionConnectResponse = {
  token: string
  expires_at: string
  user: { id: string; email: string; display_name: string | null }
}
export type ImportSummary = {
  id: string
  format: string
  filename: string | null
  status: 'pending_review'|'processing'|'completed'|'failed'|'cancelled'|string
  default_duplicate_action: string | null
  last_error: string | null
  created_at: string
  updated_at: string
  completed_at: string | null
  total_rows: number
  valid_rows: number
  error_count: number
  duplicate_count: number
  exact_duplicates: number
  normalized_duplicates: number
  within_file_duplicates: number
  imported_count: number
  skipped_count: number
  replaced_count: number
  merged_count: number
}
export type ImportDuplicate = { kind: 'exact'|'normalized'|'within_file'|string; item_id: string | null; row_id: string | null; title: string | null }
export type ImportRow = {
  id: string
  row_number: number
  title: string
  url: string
  raw_url: string | null
  description: string | null
  folder_path: string | null
  tags: string[]
  added_at: string | null
  is_unread: boolean
  is_archived: boolean
  is_favorite: boolean
  duplicate: ImportDuplicate | null
  action: string | null
  status: 'pending'|'imported'|'skipped'|'replaced'|'merged'|'error'|string
  item_id: string | null
  error: string | null
}
export type ImportDetail = {
  import: ImportSummary
  rows: ImportRow[]
  page: number
  page_size: number
  total: number
  has_more: boolean
}
export type SearchHit = { score: number; item: Item }
export type SearchResponse = {
  query: string
  page: number
  page_size: number
  total: number
  total_capped: boolean
  count: number
  has_more: boolean
  items: SearchHit[]
}

async function req<T>(path: string, init?: RequestInit): Promise<T> {
  const imp = localStorage.getItem('imp_email') || ''
  const r = await fetch(path, { credentials: 'include', headers: { 'Content-Type': 'application/json', ...(imp ? { 'X-Impersonate-Email': imp } : {}), ...(init?.headers as Record<string,string> || {}) }, ...init })
  if (r.status === 401) { const e = new Error('unauthorized') as Error & {status:number}; e.status = 401; throw e }
  const t = await r.text()
  let j: any = null; try { j = t ? JSON.parse(t) : null } catch { j = { error: t } }
  if (!r.ok) { const e = new Error(j?.error || `request failed ${r.status}`) as Error & {status:number}; e.status = r.status; (e as any).body = j; throw e }
  return j as T
}

export const api = {
  me: () => req<{user: User}>('/api/me'),
  updateMe: (body: { mark_read_on_open: boolean }) => req<{user: User}>('/api/me', { method: 'PATCH', body: JSON.stringify(body) }),
  extensionConnect: () => req<ExtensionConnectResponse>('/api/extension/connect', { method: 'POST' }),
  items: (q?: string) => req<{items: Item[]; count: number}>(`/api/items${q ? '?' + q : ''}`),
  getItem: (id: string) => req<{item: Item}>(`/api/items/${id}`),
  create: (body: any) => req<{item: Item}>('/api/items', { method: 'POST', body: JSON.stringify(body) }),
  quick: (body: any) => req<{item: Item}>('/api/items/quick', { method: 'POST', body: JSON.stringify(body) }),
  update: (id: string, body: any) => req<{item: Item}>(`/api/items/${id}`, { method: 'PATCH', body: JSON.stringify(body) }),
  remove: (id: string) => req<{ok: boolean}>(`/api/items/${id}`, { method: 'DELETE' }),
  addLink: (id: string, body: any) => req<{item: Item}>(`/api/items/${id}/links`, { method: 'POST', body: JSON.stringify(body) }),
  removeLink: (id: string, linkId: string) => req<{item: Item}>(`/api/items/${id}/links/${linkId}`, { method: 'DELETE' }),
  folders: () => req<{folders: Folder[]}>('/api/folders'),
  createFolder: (body: { name: string; parent_id?: string | null; color?: string; icon?: string }) => req<{folders: Folder[]; folder?: Folder}>('/api/folders', { method: 'POST', body: JSON.stringify(body) }),
  updateFolder: (id: string, body: any) => req<{folder: Folder; folders: Folder[]}>(`/api/folders/${id}`, { method: 'PATCH', body: JSON.stringify(body) }),
  reorderFolders: (parent_id: string | null, ids: string[]) => req<{folders: Folder[]}>('/api/folders/reorder', { method: 'POST', body: JSON.stringify({ parent_id, ids }) }),
  deleteFolder: (id: string) => req<{ok: boolean}>(`/api/folders/${id}`, { method: 'DELETE' }),
  moveItems: (item_ids: string[], folder_id: string | null) => req<{ok: boolean; moved: number}>('/api/items/move', { method: 'POST', body: JSON.stringify({ item_ids, folder_id }) }),
  tags: () => req<{tags: Tag[]}>('/api/tags'),
  createTag: (name: string) => req<{tags: Tag[]; created: boolean}>('/api/tags', { method: 'POST', body: JSON.stringify({ name }) }),
  search: (q: string, page = 1, signal?: AbortSignal, opts?: { unread?: boolean; archived?: boolean }) => {
    const extra = opts?.unread ? '&unread=true' : opts?.archived ? '&archived=true' : ''
    return req<SearchResponse>(`/api/search?q=${encodeURIComponent(q)}&page=${page}${extra}`, signal ? { signal } : undefined)
  },
  linkTitle: (url: string, signal?: AbortSignal) => req<{ title: string | null }>(`/api/link-title?url=${encodeURIComponent(url)}`, signal ? { signal } : undefined),
  suggest: (kind: string, q: string, signal?: AbortSignal) => req<{suggestions: string[]}>(`/api/autocomplete?kind=${encodeURIComponent(kind)}&q=${encodeURIComponent(q)}`, signal ? { signal } : undefined),
  recent: () => req<RecentGroups>('/api/recent'),
  recordRecent: (item_id: string, link_id: string) => req<{ok: boolean}>('/api/recent', { method: 'POST', body: JSON.stringify({ item_id, link_id }) }),
  stats: () => req<{items:number; links:number}>('/api/stats'),
  version: () => req<{version: string; repo: string; git_sha?: string}>('/api/version'),
  linkPreview: (itemId: string, linkId: string) => req<{preview: {available: boolean; reason?: string}}>(`/api/items/${itemId}/links/${linkId}/preview`, { method: 'POST' }),
  linkPreviewUrl: (itemId: string, linkId: string) => `/api/items/${itemId}/links/${linkId}/preview`,
  users: (q?: string) => req<{users: AdminUser[]}>(`/api/users${q ? `?q=${encodeURIComponent(q)}` : ''}`),
  importCurrent: () => req<{import: ImportSummary | null}>('/api/imports/current'),
  importGet: (id: string, page = 1, pageSize = 50, filter: 'all'|'duplicates'|'errors' = 'all') =>
    req<ImportDetail>(`/api/imports/${id}?page=${page}&page_size=${pageSize}&filter=${filter}`),
  importCommit: (id: string, body: { default_duplicate_action: string; decisions: { row_id: string; action: string }[] }) =>
    req<{import: ImportSummary}>(`/api/imports/${id}/commit`, { method: 'POST', body: JSON.stringify(body) }),
  importCancel: (id: string) => req<{ok: boolean}>(`/api/imports/${id}`, { method: 'DELETE' }),
  importUpload: async (file: File): Promise<{import: ImportSummary}> => {
    const imp = localStorage.getItem('imp_email') || ''
    const r = await fetch(`/api/imports?filename=${encodeURIComponent(file.name)}`, {
      method: 'POST',
      credentials: 'include',
      body: file,
      headers: imp ? { 'X-Impersonate-Email': imp } : undefined,
    })
    const t = await r.text()
    let j: any = null
    try { j = t ? JSON.parse(t) : null } catch { j = { error: t } }
    if (!r.ok) {
      const e = new Error(j?.error_description || j?.error || `request failed ${r.status}`) as Error & { status: number; body: any }
      e.status = r.status
      e.body = j
      throw e
    }
    return j as {import: ImportSummary}
  },
  exportNetscapeUrl: (includeArchived = true) => `/api/export/netscape?include_archived=${includeArchived ? 'true' : 'false'}`,
  exportArchiveUrl: (includeArchived = true) => `/api/export/archive?include_archived=${includeArchived ? 'true' : 'false'}`,
}

export function hostOf(u: string) { try { return new URL(u).hostname.replace(/^www\./,'') } catch { return u } }
export function favTitle(u: string) { try { return new URL(u).hostname.replace(/^www\./,'') } catch { return u.slice(0,48) } }
export function detectType(url: string) { try { const u = new URL(url); const segs = u.pathname.split('/').filter(Boolean); return segs.length <= 1 ? 'app' : 'link' } catch { return 'app' } }

/** Only http(s) links can have a server-side page preview. */
export function isPreviewableUrl(url: string | undefined) {
  return !!url && /^https?:\/\//i.test(url.trim())
}

/** Place the hover preview box below the target, or above when there is no room. */
export function previewBox(rect: DOMRect) {
  const w = 240
  const h = 150
  const pad = 8
  const left = Math.min(Math.max(pad, rect.left), window.innerWidth - w - pad)
  let top = rect.bottom + 10
  if (top + h > window.innerHeight - pad) top = Math.max(pad, rect.top - h - 10)
  return { left, top, width: w, height: h }
}

export function normalizeUrl(raw: string) {
  const s = raw.trim()
  if (!s) return ''
  if (/^https?:\/\//i.test(s)) return s
  const withoutSlashes = s.replace(/^\/\//, '')
  const authority = withoutSlashes.split(/[/?#]/)[0] || withoutSlashes
  const host = authority.startsWith('[')
    ? authority.slice(0, authority.indexOf(']') + 1)
    : authority.split(':')[0]
  const bare = host.replace(/^\[|\]$/g, '')
  const isIpv4 = /^\d{1,3}(\.\d{1,3}){3}$/.test(bare) && bare.split('.').every(p => Number(p) <= 255)
  const isIpv6 = host.startsWith('[') || bare.split(':').length >= 3
  const isLocalhost = bare.toLowerCase() === 'localhost'
  const scheme = isIpv4 || isIpv6 || isLocalhost ? 'http' : 'https'
  return `${scheme}://${withoutSlashes}`
}

/**
 * Recognize a pasted link, IP, localhost, or domain so the search dock can
 * offer creation instead of a search. Plain words stay searches.
 */
export function linkDraft(raw: string): { url: string; host: string } | null {
  const s = raw.trim()
  if (!s || /\s/.test(s)) return null
  const explicit = /^https?:\/\//i.test(s)
  const ipv4 = /^\d{1,3}(\.\d{1,3}){3}(:\d+)?([/?#].*)?$/
  const ipv6 = /^\[[0-9a-f:]+\](:\d+)?([/?#].*)?$/i
  const local = /^localhost(:\d+)?([/?#].*)?$/i
  const domain = /^[a-z0-9]([a-z0-9-]*[a-z0-9])?(\.[a-z0-9]([a-z0-9-]*[a-z0-9])?)+\.?(:\d+)?([/?#].*)?$/i

  let candidate = explicit || ipv4.test(s) || ipv6.test(s) || local.test(s)
  if (!candidate && domain.test(s)) {
    const authority = s.split(/[/?#]/)[0].replace(/\.$/, '')
    const tld = authority.split(':')[0].split('.').pop() || ''
    candidate = /^[a-z]{2,24}$/i.test(tld)
  }
  if (!candidate) return null

  if (ipv4.test(s)) {
    const bare = s.split(/[/:?#]/)[0]
    if (!bare.split('.').every(p => Number(p) <= 255)) return null
  }

  const url = normalizeUrl(s)
  try {
    const u = new URL(url)
    if (!u.hostname) return null
    return { url, host: u.host }
  } catch {
    return null
  }
}
