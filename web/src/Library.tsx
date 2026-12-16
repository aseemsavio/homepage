import React, { useEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import type { Folder, Item, ItemLink } from './api'
import { api, isPreviewableUrl, previewBox } from './api'
import { ConfirmDialog, IconRow, ItemCard, ItemDetail } from './components'
import { Icon } from './icons'

const SIZES = [12, 24, 48] as const
type Size = typeof SIZES[number]
type Section = 'app' | 'link' | 'fav' | 'reading'
type Tab = 'all' | Section

const FOLDER_COLORS = ['#1ed760', '#539df5', '#ffa42b', '#f3727f', '#b3b3b3']

const FOLDER_ERRORS: Record<string, string> = {
  cycle: 'A folder cannot be moved into itself or its child',
  depth_exceeded: 'Folders can be nested up to 8 levels',
  folder_not_empty: 'Move or delete the items and subfolders first',
  duplicate_name: 'A folder with that name already exists here',
  invalid_name: 'Enter a valid folder name',
  invalid_order: 'Could not save that order',
  cannot_delete_default: 'Home cannot be deleted',
  invalid_move: 'Home must stay at the top level',
  not_found: 'Folder not found',
}

function folderError(e: any) {
  const code = e?.body?.error || ''
  return FOLDER_ERRORS[code] || e?.message || 'Something went wrong'
}

function matches(it: Item, q: string) {
  if (!q) return true
  const t = q.toLowerCase()
  const hay = [
    it.title,
    it.description || '',
    it.folder_name || '',
    ...it.tags,
    ...it.links.flatMap(l => [l.url, l.label || '', ...l.tags]),
  ].join(' ').toLowerCase()
  return hay.includes(t)
}

function byTitle(a: Item, b: Item) {
  return a.title.localeCompare(b.title)
}

function sortFolders(a: Folder, b: Folder) {
  return Number(b.is_pinned) - Number(a.is_pinned) || a.sort_order - b.sort_order || a.name.localeCompare(b.name)
}

type FolderNode = { folder: Folder; children: FolderNode[]; items: Item[] }

function descendantsOf(folders: Folder[], id: string) {
  const out = new Set<string>()
  let changed = true
  while (changed) {
    changed = false
    for (const f of folders) {
      if (f.parent_id && (f.parent_id === id || out.has(f.parent_id)) && !out.has(f.id)) {
        out.add(f.id)
        changed = true
      }
    }
  }
  return out
}

function folderPath(folders: Folder[], id: string | null): string {
  if (!id) return 'Top level'
  const byId = new Map<string, Folder>(folders.map((f: Folder): [string, Folder] => [f.id, f]))
  const names: string[] = []
  const seen = new Set<string>()
  let cur: string | null = id
  while (cur && byId.has(cur) && !seen.has(cur)) {
    seen.add(cur)
    const f: Folder = byId.get(cur)!
    names.unshift(f.name)
    cur = f.parent_id
  }
  return names.join(' / ') || 'Top level'
}

function orderedFolders(folders: Folder[]): Folder[] {
  const byParent = new Map<string | null, Folder[]>()
  const known = new Set(folders.map(f => f.id))
  for (const f of folders) {
    const key = f.parent_id && known.has(f.parent_id) && f.parent_id !== f.id ? f.parent_id : null
    const list = byParent.get(key) || []
    list.push(f)
    byParent.set(key, list)
  }
  for (const list of byParent.values()) list.sort(sortFolders)
  const out: Folder[] = []
  const seen = new Set<string>()
  const walk = (parent: string | null) => {
    for (const f of byParent.get(parent) || []) {
      if (seen.has(f.id)) continue
      seen.add(f.id)
      out.push(f)
      walk(f.id)
    }
  }
  walk(null)
  // Malformed cycles (never produced by the API) still render somewhere.
  for (const f of folders) if (!seen.has(f.id)) out.push(f)
  return out
}

function buildTree(folders: Folder[], items: Item[]): FolderNode[] {
  const sorted = orderedFolders(folders)
  const nodes = new Map<string, FolderNode>()
  for (const f of sorted) nodes.set(f.id, { folder: f, children: [], items: [] })
  const roots: FolderNode[] = []
  for (const f of sorted) {
    const node = nodes.get(f.id)!
    if (f.parent_id && nodes.has(f.parent_id) && f.parent_id !== f.id) {
      nodes.get(f.parent_id)!.children.push(node)
    } else {
      roots.push(node)
    }
  }
  let home = roots.find(n => n.folder.is_default) || [...nodes.values()].find(n => n.folder.is_default)
  if (!home) {
    const pseudo: FolderNode = {
      folder: { id: '__home__', name: 'Home', color: null, icon: null, sort_order: -1, is_default: true, parent_id: null, is_pinned: false },
      children: [], items: [],
    }
    roots.unshift(pseudo)
    home = pseudo
  }
  for (const it of items) {
    const node = it.folder_id ? nodes.get(it.folder_id) : undefined
    if (node) node.items.push(it)
    else home.items.push(it)
  }
  const sortItems = (n: FolderNode) => {
    n.items.sort(byTitle)
    n.children.sort((a, b) => sortFolders(a.folder, b.folder))
    n.children.forEach(sortItems)
  }
  roots.sort((a, b) => sortFolders(a.folder, b.folder))
  roots.forEach(sortItems)
  return roots
}

function pruneTree(nodes: FolderNode[], keepEmpty: boolean, foldersWithItems: Set<string>): FolderNode[] {
  const out: FolderNode[] = []
  for (const node of nodes) {
    const children = pruneTree(node.children, keepEmpty, foldersWithItems)
    const show = node.items.length > 0
      || children.length > 0
      || (keepEmpty && !foldersWithItems.has(node.folder.id))
    if (show) out.push({ ...node, children })
  }
  return out
}

type DragInfo = { kind: 'folder' | 'item'; id: string }
type DropPos = 'before' | 'inside' | 'after'

function FolderEditor({ folder, folders, onClose, onSaved }: {
  folder: Folder
  folders: Folder[]
  onClose: () => void
  onSaved: (folders: Folder[]) => void
}) {
  const [name, setName] = useState(folder.name)
  const [parentId, setParentId] = useState(folder.parent_id || '')
  const [icon, setIcon] = useState(folder.icon || 'folder')
  const [color, setColor] = useState(folder.color || '')
  const [busy, setBusy] = useState(false)
  const [err, setErr] = useState('')
  const blocked = useMemo(() => descendantsOf(folders, folder.id), [folders, folder.id])
  const options = useMemo(() => orderedFolders(folders).filter(f => f.id !== folder.id && !blocked.has(f.id)), [folders, folder.id, blocked])

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => { if (e.key === 'Escape') onClose() }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onClose])

  const save = async () => {
    setBusy(true); setErr('')
    try {
      const body: any = { name: name.trim(), icon, color }
      if (!folder.is_default) body.parent_id = parentId || null
      const r = await api.updateFolder(folder.id, body)
      onSaved(r.folders)
    } catch (e: any) {
      setErr(folderError(e))
    } finally {
      setBusy(false)
    }
  }

  return createPortal(
    <div className="overlay" onMouseDown={onClose} role="dialog" aria-modal="true" aria-label={`Edit ${folder.name}`}>
      <div className="sheet folder-sheet" onMouseDown={e => e.stopPropagation()}>
        <div className="sheet-head">
          <h2>Edit folder</h2>
          <div style={{ flex: 1 }} />
          <button className="iconbtn" onClick={onClose} aria-label="Close"><Icon name="x" size={18} /></button>
        </div>
        <div className="sheet-body">
          <div className="field">
            <label>Name</label>
            <input
              className="inp"
              value={name}
              onChange={e => setName(e.target.value)}
              onKeyDown={e => { if (e.key === 'Enter') save() }}
              aria-label="Folder name"
              autoComplete="off"
            />
          </div>
          {!folder.is_default && (
            <div className="field">
              <label>Parent folder</label>
              <select className="inp" value={parentId} onChange={e => setParentId(e.target.value)} aria-label="Parent folder">
                <option value="">Top level</option>
                {options.map(f => <option key={f.id} value={f.id}>{folderPath(folders, f.id)}</option>)}
              </select>
            </div>
          )}
          <div className="field">
            <label>Icon</label>
            <IconRow value={icon} onChange={setIcon} />
          </div>
          <div className="field">
            <label>Color</label>
            <div className="folder-swatches" role="group" aria-label="Folder color">
              <button type="button" className={`swatch none ${color === '' ? 'on' : ''}`} onClick={() => setColor('')} aria-label="No color">None</button>
              {FOLDER_COLORS.map(c => (
                <button
                  key={c}
                  type="button"
                  className={`swatch ${color === c ? 'on' : ''}`}
                  style={{ background: c }}
                  onClick={() => setColor(color === c ? '' : c)}
                  aria-label={`Color ${c}`}
                />
              ))}
            </div>
          </div>
          {err && <div className="error-line" style={{ textAlign: 'left' }}>{err}</div>}
        </div>
        <div className="sheet-foot">
          <button className="btn ghost" onClick={onClose} disabled={busy}>Cancel</button>
          <button className="btn primary" onClick={save} disabled={busy || !name.trim()}>{busy ? 'Saving' : 'Save'}</button>
        </div>
      </div>
    </div>,
    document.body,
  )
}

export function Library({ items, folders, onFoldersChange, onMoveItems, onToast, loading, version, onOpen, onEdit, onDelete, onToggleFav, onToggleRead, onToggleArchive, onToggleReadingList, onCopy, onRecordLink, onAdd }: {
  items: Item[]
  folders: Folder[]
  onFoldersChange: (folders: Folder[]) => void
  onMoveItems: (ids: string[], folderId: string | null) => Promise<void>
  onToast?: (message: string) => void
  loading?: boolean
  version: string
  onOpen: (it: Item) => void
  onEdit: (it: Item) => void
  onDelete: (it: Item) => void
  onToggleFav: (it: Item) => void
  onToggleRead: (it: Item) => void
  onToggleArchive: (it: Item) => void
  onToggleReadingList: (it: Item) => void
  onCopy: (it: Item) => void
  onRecordLink: (it: Item, link: ItemLink) => void
  onAdd: () => void
}) {
  const [tab, setTab] = useState<Tab>('all')
  const [q, setQ] = useState('')
  const [archivedView, setArchivedView] = useState(false)
  const [readFilter, setReadFilter] = useState<'all' | 'unread' | 'read'>('all')
  const [sizes, setSizes] = useState<Record<Section, Size>>({ app: 12, link: 12, fav: 12, reading: 12 })
  const [pages, setPages] = useState<Record<Section, number>>({ app: 1, link: 1, fav: 1, reading: 1 })
  const [detail, setDetail] = useState<Item | null>(null)
  const [folderOpen, setFolderOpen] = useState<Record<string, boolean>>({})
  const [folderPages, setFolderPages] = useState<Record<string, number>>({})
  const [newOpen, setNewOpen] = useState(false)
  const [newName, setNewName] = useState('')
  const [newErr, setNewErr] = useState('')
  const [creating, setCreating] = useState(false)
  const [editingFolder, setEditingFolder] = useState<Folder | null>(null)
  const [deletingFolder, setDeletingFolder] = useState<Folder | null>(null)
  const [folderMenu, setFolderMenu] = useState<{ folder: Folder; x: number; y: number } | null>(null)
  const [dropHint, setDropHint] = useState<{ id: string; pos: DropPos } | null>(null)
  const dragRef = useRef<DragInfo | null>(null)
  const pageRef = useRef<HTMLElement | null>(null)
  const originRef = useRef<HTMLElement | null>(null)
  // One hover preview at a time, cached per item so a second hover is instant
  // and never re-fetches. Desktop pointers only; touch never gets here.
  const [preview, setPreview] = useState<{ id: string; linkId: string; rect: DOMRect; state: 'loading' | 'ok' | 'none' } | null>(null)
  const previewSeen = useRef<Record<string, 'ok' | 'none'>>({})
  const previewToken = useRef(0)
  const lastFocus = useRef<HTMLElement | null>(null)
  const ordered = useMemo(() => orderedFolders(folders), [folders])
  const foldersWithItems = useMemo(
    () => new Set(items.map(i => i.folder_id).filter((x): x is string => !!x)),
    [items],
  )

  // Return focus to the card that opened the sheet, so Escape does not drop the
  // keyboard user back at the top of the page.
  const openDetail = (it: Item) => {
    const a = document.activeElement as HTMLElement | null
    lastFocus.current = (a && a !== document.body ? a : originRef.current) || null
    setDetail(it)
  }
  const startPreview = (it: Item, rect: DOMRect) => {
    const link = it.links[0]
    if (!link || !isPreviewableUrl(link.url)) return
    const known = previewSeen.current[it.id]
    setPreview({ id: it.id, linkId: link.id, rect, state: known ?? 'loading' })
    if (known) return
    const token = ++previewToken.current
    api.linkPreview(it.id, link.id)
      .then(r => {
        const state = r.preview.available ? 'ok' : 'none'
        previewSeen.current[it.id] = state
        if (token === previewToken.current) {
          setPreview(p => (p && p.id === it.id ? { ...p, state } : p))
        }
      })
      .catch(() => {
        previewSeen.current[it.id] = 'none'
        if (token === previewToken.current) {
          setPreview(p => (p && p.id === it.id ? { ...p, state: 'none' } : p))
        }
      })
  }
  const endPreview = () => {
    previewToken.current++
    setPreview(null)
  }

  // The box is anchored to a scrolled card, so it goes away when the page moves.
  useEffect(() => {
    if (!preview) return
    const clear = () => setPreview(null)
    window.addEventListener('scroll', clear, true)
    window.addEventListener('resize', clear)
    return () => {
      window.removeEventListener('scroll', clear, true)
      window.removeEventListener('resize', clear)
    }
  }, [preview])

  const closeDetail = () => {
    setDetail(null)
    window.requestAnimationFrame(() => {
      const el = lastFocus.current
      if (el && document.contains(el)) el.focus()
    })
  }

  // Keyboard grid navigation across folder heads and cards.
  useEffect(() => {
    const gridEls = () =>
      Array.from(pageRef.current?.querySelectorAll<HTMLElement>('.folder-head, .card-hit') ?? [])
        .filter(el => el.getClientRects().length > 0 && getComputedStyle(el).visibility !== 'hidden')

    const onPointerDown = (e: PointerEvent) => {
      const el = (e.target as HTMLElement | null)?.closest?.('.card-hit, .folder-head') as HTMLElement | null
      if (el && pageRef.current?.contains(el)) originRef.current = el
    }

    const onKeyDown = (e: KeyboardEvent) => {
      const dir = e.key
      if (!['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(dir)) return
      if (e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return
      const t = e.target as HTMLElement | null
      if (t?.closest?.('input, textarea, select, [contenteditable="true"], [role="dialog"]')) return
      const root = pageRef.current
      if (!root) return
      const active = document.activeElement as HTMLElement | null
      const focused = (active?.closest?.('.card-hit, .folder-head') as HTMLElement | null) || null
      const origin = originRef.current && root.contains(originRef.current) ? originRef.current : null
      const from = focused || origin
      if (!from) return
      const all = gridEls()
      if (all.length < 2) return
      const idx = all.indexOf(from)
      if (idx < 0) return
      let next: HTMLElement | undefined
      if (dir === 'Home') {
        next = all[0]
      } else if (dir === 'End') {
        next = all[all.length - 1]
      } else {
        const cur = from.getBoundingClientRect()
        const ccx = cur.left + cur.width / 2
        const ccy = cur.top + cur.height / 2
        let best: HTMLElement | undefined
        let bestScore: [number, number] | null = null
        for (const el of all) {
          if (el === from) continue
          const r = el.getBoundingClientRect()
          const dx = r.left + r.width / 2 - ccx
          const dy = r.top + r.height / 2 - ccy
          let primary: number
          let orth: number
          if (dir === 'ArrowDown') {
            if (r.top < cur.bottom - 4) continue
            primary = Math.max(0, r.top - cur.bottom)
            orth = Math.abs(dx)
          } else if (dir === 'ArrowUp') {
            if (r.bottom > cur.top + 4) continue
            primary = Math.max(0, cur.top - r.bottom)
            orth = Math.abs(dx)
          } else if (dir === 'ArrowRight') {
            if (r.left < cur.right - 4) continue
            primary = Math.max(0, r.left - cur.right)
            orth = Math.abs(dy)
          } else {
            if (r.right > cur.left + 4) continue
            primary = Math.max(0, cur.left - r.right)
            orth = Math.abs(dy)
          }
          if (!bestScore || primary < bestScore[0] || (primary === bestScore[0] && orth < bestScore[1])) {
            bestScore = [primary, orth]
            best = el
          }
        }
        if (!best && dir === 'ArrowRight' && idx + 1 < all.length) best = all[idx + 1]
        if (!best && dir === 'ArrowLeft' && idx > 0) best = all[idx - 1]
        next = best
      }
      if (!next) return
      e.preventDefault()
      next.focus()
      originRef.current = next
      next.scrollIntoView({ block: 'nearest', inline: 'nearest' })
    }

    document.addEventListener('pointerdown', onPointerDown, true)
    window.addEventListener('keydown', onKeyDown)
    return () => {
      document.removeEventListener('pointerdown', onPointerDown, true)
      window.removeEventListener('keydown', onKeyDown)
    }
  }, [])

  const inView = useMemo(
    () => items.filter(i => archivedView ? i.is_archived : !i.is_archived),
    [items, archivedView],
  )
  const stateFiltered = useMemo(
    () => inView.filter(i => readFilter === 'all' || (readFilter === 'unread' ? i.is_unread : !i.is_unread)),
    [inView, readFilter],
  )
  const archivedCount = useMemo(() => items.filter(i => i.is_archived).length, [items])
  const allApps = useMemo(() => stateFiltered.filter(i => i.type === 'app'), [stateFiltered])
  const allLinks = useMemo(() => stateFiltered.filter(i => i.type !== 'app'), [stateFiltered])
  const orderIndex = useMemo(() => {
    const map = new Map<string, number>()
    ordered.forEach((f, i) => map.set(f.id, i))
    return map
  }, [ordered])
  const byFolderTree = (a: Item, b: Item) => {
    const ai = a.folder_id && orderIndex.has(a.folder_id) ? orderIndex.get(a.folder_id)! : -1
    const bi = b.folder_id && orderIndex.has(b.folder_id) ? orderIndex.get(b.folder_id)! : -1
    return ai - bi || byTitle(a, b)
  }
  const apps = useMemo(() => allApps.filter(i => matches(i, q)).sort(byFolderTree), [allApps, q, orderIndex])
  const links = useMemo(() => allLinks.filter(i => matches(i, q)).sort(byFolderTree), [allLinks, q, orderIndex])
  const favs = useMemo(
    () => stateFiltered.filter(i => i.is_favorite && matches(i, q)).sort(byTitle),
    [stateFiltered, q],
  )
  const readingList = useMemo(
    () => items.filter(i => i.is_reading_list && !i.is_archived && matches(i, q)).sort(byFolderTree),
    [items, q, orderIndex],
  )

  useEffect(() => { setPages({ app: 1, link: 1, fav: 1, reading: 1 }); setFolderPages({}) }, [q, tab, sizes.app, sizes.link, sizes.fav, sizes.reading, archivedView, readFilter])

  const sections: Section[] = tab === 'all' ? ['app', 'link'] : [tab]
  const total = apps.length + links.length

  const pageSlice = (list: Item[], t: Section) => {
    const size = sizes[t]
    const start = (pages[t] - 1) * size
    return list.slice(start, start + size)
  }

  const submitNew = async () => {
    const raw = newName.trim()
    if (!raw) { setNewErr('Enter a folder name'); return }
    setCreating(true); setNewErr('')
    try {
      const r = await api.createFolder({ name: raw })
      onFoldersChange(r.folders)
      // Open the new folder and its ancestors so a nested path is visible.
      const byId = new Map(r.folders.map(f => [f.id, f]))
      const openNext = { ...folderOpen }
      let cur = r.folder
      while (cur) {
        openNext[cur.id] = true
        cur = cur.parent_id ? byId.get(cur.parent_id) : undefined
      }
      setFolderOpen(openNext)
      setNewName('')
      setNewOpen(false)
      onToast?.('Folder created')
    } catch (e: any) {
      setNewErr(folderError(e))
    } finally {
      setCreating(false)
    }
  }

  const togglePin = async (f: Folder) => {
    try {
      const r = await api.updateFolder(f.id, { is_pinned: !f.is_pinned })
      onFoldersChange(r.folders)
      onToast?.(!f.is_pinned ? 'Pinned' : 'Unpinned')
    } catch (e: any) {
      onToast?.(folderError(e))
    }
  }

  const removeFolder = async (f: Folder) => {
    try {
      await api.deleteFolder(f.id)
      const r = await api.folders()
      onFoldersChange(r.folders)
      onToast?.('Folder deleted')
    } catch (e: any) {
      onToast?.(folderError(e))
    }
  }

  const moveSibling = async (f: Folder, delta: -1 | 1) => {
    const siblings = ordered.filter(x => x.parent_id === f.parent_id)
    const idx = siblings.findIndex(x => x.id === f.id)
    const other = siblings[idx + delta]
    if (idx < 0 || !other) return
    const ids = siblings.map(x => x.id)
    ids[idx] = other.id
    ids[idx + delta] = f.id
    try {
      const r = await api.reorderFolders(f.parent_id, ids)
      onFoldersChange(r.folders)
    } catch (e: any) {
      onToast?.(folderError(e))
    }
  }

  const handleDrop = async (drag: DragInfo, target: Folder, pos: DropPos) => {
    if (!target.id) return
    if (drag.kind === 'item') {
      try {
        await onMoveItems([drag.id], target.id)
        onToast?.(`Moved to ${target.name}`)
      } catch (e: any) {
        onToast?.(folderError(e))
      }
      return
    }
    if (drag.id === target.id) return
    try {
      if (pos === 'inside') {
        const r = await api.updateFolder(drag.id, { parent_id: target.id })
        onFoldersChange(r.folders)
        return
      }
      let current = folders
      const dragged = current.find(f => f.id === drag.id)
      if (!dragged) return
      const targetParent = target.parent_id
      if (dragged.parent_id !== targetParent) {
        const r = await api.updateFolder(drag.id, { parent_id: targetParent })
        current = r.folders
      }
      const siblings = current.filter(f => f.parent_id === targetParent && f.id !== drag.id).sort(sortFolders)
      const ti = siblings.findIndex(f => f.id === target.id)
      if (ti < 0) return
      const at = pos === 'before' ? ti : ti + 1
      siblings.splice(at, 0, { ...dragged, parent_id: targetParent })
      const r2 = await api.reorderFolders(targetParent, siblings.map(f => f.id))
      onFoldersChange(r2.folders)
    } catch (e: any) {
      onToast?.(folderError(e))
    }
  }

  const renderCard = (it: Item, i: number) => (
    <ItemCard
      key={it.id}
      item={it}
      index={i}
      onDragStartItem={x => { dragRef.current = { kind: 'item', id: x.id } }}
      onOpen={onOpen}
      onDetail={openDetail}
      onEdit={onEdit}
      onDelete={onDelete}
      onToggleFav={onToggleFav}
      onToggleRead={onToggleRead}
      onToggleArchive={onToggleArchive}
      onToggleReadingList={onToggleReadingList}
      onCopy={onCopy}
      onPreview={startPreview}
      onPreviewEnd={endPreview}
    />
  )

  const renderNode = (node: FolderNode, depth: number, rootIdx: number, key: string, section: Section): React.ReactNode => {
    const f = node.folder
    const real = !!folders.some(x => x.id === f.id)
    const panelId = `folder-${key.replace(/[^a-zA-Z0-9_-]/g, '-')}`
    // Only the first root folder opens by default; filtering opens everything so
    // a match is never hidden.
    const open = q ? true : (folderOpen[f.id] ?? (depth === 0 && rootIdx === 0))
    const hint = dropHint && dropHint.id === f.id
    const siblings = real ? ordered.filter(x => x.parent_id === f.parent_id) : []
    const sIdx = siblings.findIndex(x => x.id === f.id)
    const pageSize = sizes[section]
    const pageKey = `${section}:${f.id}`
    const folderTotalPages = Math.max(1, Math.ceil(node.items.length / pageSize))
    const folderPage = Math.min(folderPages[pageKey] || 1, folderTotalPages)
    const visibleItems = node.items.slice((folderPage - 1) * pageSize, folderPage * pageSize)
    return (
      <div className={`folder-block ${depth > 0 ? 'nested' : ''}`} key={key}>
        <div
          className={`folder-line ${hint ? `drop-${dropHint!.pos}` : ''}`}
          style={{ paddingLeft: depth * 18 }}
          draggable={real}
          onDragStart={e => {
            if (!real) return
            e.dataTransfer.setData('text/linq-folder', f.id)
            e.dataTransfer.effectAllowed = 'move'
            dragRef.current = { kind: 'folder', id: f.id }
          }}
          onDragEnd={() => { dragRef.current = null; setDropHint(null) }}
          onDragOver={e => {
            if (!real || !dragRef.current) return
            if (dragRef.current.kind === 'folder' && dragRef.current.id === f.id) return
            e.preventDefault()
            e.dataTransfer.dropEffect = 'move'
            let pos: DropPos = 'inside'
            if (dragRef.current.kind === 'folder') {
              const r = e.currentTarget.getBoundingClientRect()
              const rel = (e.clientY - r.top) / Math.max(r.height, 1)
              if (rel < 0.3) pos = 'before'
              else if (rel > 0.7) pos = 'after'
            }
            setDropHint(prev => (prev && prev.id === f.id && prev.pos === pos ? prev : { id: f.id, pos }))
          }}
          onDrop={e => {
            if (!real) return
            e.preventDefault()
            const drag = dragRef.current
            const pos = dropHint && dropHint.id === f.id ? dropHint.pos : 'inside'
            dragRef.current = null
            setDropHint(null)
            if (drag) handleDrop(drag, f, pos)
          }}
        >
          <button
            type="button"
            className="folder-head"
            aria-expanded={open}
            aria-controls={panelId}
            onClick={() => setFolderOpen(prev => ({ ...prev, [f.id]: !open }))}
          >
            <Icon name="folder" size={12} />
            {f.color && <span className="folder-dot" style={{ background: f.color }} />}
            {f.icon && f.icon !== 'folder' && <Icon name={f.icon} size={12} />}
            <span className="fname">{f.name}</span>
            {f.is_pinned && <span className="fpin" aria-label="Pinned"><Icon name="star" size={10} /></span>}
            <span className="fcount">{node.items.length}</span>
            <span className="fchev"><Icon name="chevron" size={12} /></span>
          </button>
          {real && (
            <div className="folder-tools">
              <button
                type="button"
                className={`iconbtn ${f.is_pinned ? 'on' : ''}`}
                onClick={() => togglePin(f)}
                aria-label={f.is_pinned ? `Unpin ${f.name}` : `Pin ${f.name}`}
                title={f.is_pinned ? 'Unpin' : 'Pin'}
              >
                <Icon name="star" size={12} />
              </button>
              <button
                type="button"
                className="iconbtn"
                aria-label={`Folder actions for ${f.name}`}
                onClick={e => {
                  if (folderMenu?.folder.id === f.id) { setFolderMenu(null); return }
                  const r = e.currentTarget.getBoundingClientRect()
                  const width = 190
                  const height = 220
                  let x = Math.min(r.right - width, window.innerWidth - width - 10)
                  x = Math.max(10, x)
                  let y = r.bottom + 6
                  if (y + height > window.innerHeight - 10) y = Math.max(10, r.top - height - 6)
                  setFolderMenu({ folder: f, x, y })
                }}
              >
                <Icon name="more" size={14} />
              </button>
            </div>
          )}
        </div>
        <div className={`folder-body ${open ? 'open' : ''}`} id={panelId}>
          <div className="folder-body-inner">
            {folderTotalPages > 1 && (
              <div className="pagenav folder-pager">
                <button
                  disabled={folderPage <= 1}
                  onClick={() => setFolderPages(prev => ({ ...prev, [pageKey]: folderPage - 1 }))}
                  aria-label={`Previous page in ${f.name}`}
                >
                  <Icon name="chevronLeft" size={13} />
                </button>
                <span>{folderPage} / {folderTotalPages}</span>
                <button
                  disabled={folderPage >= folderTotalPages}
                  onClick={() => setFolderPages(prev => ({ ...prev, [pageKey]: folderPage + 1 }))}
                  aria-label={`Next page in ${f.name}`}
                >
                  <Icon name="chevron" size={13} />
                </button>
              </div>
            )}
            {visibleItems.length > 0 && <div className="grid">{visibleItems.map((it, i) => renderCard(it, i))}</div>}
            {node.children.map((child, i) => renderNode(child, depth + 1, i, `${key}-${child.folder.id}`, section))}
          </div>
        </div>
      </div>
    )
  }

  if (loading && items.length === 0) {
    return (
      <main className="page">
        <div className="lib-head"><h1 className="lib-title">Library</h1></div>
        <div className="loading" style={{ minHeight: 180 }}>Loading</div>
      </main>
    )
  }

  return (
    <main className="page" ref={pageRef}>
      <div className="lib-head">
        <h1 className="lib-title">Library</h1>
        <div className="lib-tools">
          <select
            className="inp lib-state"
            value={readFilter}
            onChange={e => setReadFilter(e.target.value as 'all' | 'unread' | 'read')}
            aria-label="Read state"
            disabled={tab === 'reading'}
          >
            <option value="all">All states</option>
            <option value="unread">Unread</option>
            <option value="read">Read</option>
          </select>
          <button className="btn ghost" onClick={() => { setNewOpen(o => !o); setNewErr('') }}>
            <Icon name="folderplus" size={14} /> New folder
          </button>
          <label className="lib-search">
            <Icon name="search" size={15} />
            <input value={q} onChange={e => setQ(e.target.value)} placeholder="Filter" aria-label="Filter library" />
            {q && (
              <button className="iconbtn" style={{ width: 20, height: 20 }} onClick={() => setQ('')} aria-label="Clear">
                <Icon name="x" size={12} />
              </button>
            )}
          </label>
        </div>
      </div>

      {newOpen && (
        <form className="folder-newbar" onSubmit={e => { e.preventDefault(); submitNew() }}>
          <label className="lib-search folder-newsearch">
            <Icon name="folderplus" size={15} />
            <input
              value={newName}
              onChange={e => { setNewName(e.target.value); if (newErr) setNewErr('') }}
              placeholder="Folder or path like media/movies"
              aria-label="New folder"
              autoFocus
            />
          </label>
          <button className="btn primary" type="submit" disabled={creating}>{creating ? 'Creating' : 'Create'}</button>
          <button className="btn ghost" type="button" onClick={() => { setNewOpen(false); setNewName(''); setNewErr('') }}>Cancel</button>
          {newErr && <span className="folder-error" role="alert">{newErr}</span>}
        </form>
      )}

      <div className="tabs" role="tablist" aria-label="Type">
        {([
          ['all', 'All', total],
          ['app', 'Apps', apps.length],
          ['link', 'Links', links.length],
          ['fav', 'Favorites', favs.length],
          ['reading', 'Reading list', readingList.length],
        ] as const).map(([key, label, n]) => (
          <button
            key={key}
            role="tab"
            aria-selected={tab === key}
            className={`tab ${tab === key ? 'on' : ''}`}
            onClick={() => {
              if (key === 'reading') { setArchivedView(false); setReadFilter('all') }
              setTab(key)
            }}
          >
            {label} <i>{n}</i>
          </button>
        ))}
        <button
          type="button"
          className={`tab archive-tab ${archivedView ? 'on' : ''}`}
          aria-pressed={archivedView}
          onClick={() => {
            setArchivedView(v => !v)
            if (tab === 'reading') setTab('all')
          }}
        >
          <Icon name="archive" size={12} /> Archive <i>{archivedCount}</i>
        </button>
      </div>

      {total === 0 && !q && tab !== 'fav' && tab !== 'reading' && !archivedView && (
        <div className="empty">
          <span className="ring"><Icon name="grid" size={22} /></span>
          <h3>Nothing yet</h3>
          <button className="btn primary" onClick={onAdd}><Icon name="plus" size={14} /> Add link</button>
        </div>
      )}
      {archivedView && items.every(i => !i.is_archived) && tab !== 'reading' && (
        <div className="empty">
          <span className="ring"><Icon name="archive" size={22} /></span>
          <h3>Archive is empty</h3>
        </div>
      )}
      {tab === 'reading' && readingList.length === 0 && (
        <div className="empty">
          <span className="ring"><Icon name="bookopen" size={22} /></span>
          <h3>{q ? 'No matches' : 'Reading list is empty'}</h3>
          {q && <button className="btn ghost" onClick={() => setQ('')}>Clear</button>}
        </div>
      )}

      {total === 0 && q && tab !== 'fav' && tab !== 'reading' && (
        <div className="empty">
          <span className="ring"><Icon name="search" size={22} /></span>
          <h3>No matches</h3>
          <button className="btn ghost" onClick={() => setQ('')}>Clear</button>
        </div>
      )}

      {tab === 'fav' && favs.length === 0 && (
        <div className="empty">
          <span className="ring"><Icon name="star" size={22} /></span>
          <h3>{q ? 'No matches' : 'No favorites yet'}</h3>
          <p>{q ? 'Nothing favorited matches that filter.' : 'Tap the star on any card to pin it here, in any folder.'}</p>
          {q && <button className="btn ghost" onClick={() => setQ('')}>Clear</button>}
        </div>
      )}

      {sections.map(t => {
        const list = t === 'app' ? apps : t === 'link' ? links : t === 'reading' ? readingList : favs
        if (total === 0 && t !== 'fav' && t !== 'reading') return null
        const size = sizes[t]
        const favTotalPages = Math.max(1, Math.ceil(list.length / size))
        if (list.length === 0 && (tab === 'all' || t === 'fav' || t === 'reading')) return null
        const favPage = Math.min(pages[t], favTotalPages)
        const slice = pageSlice(list, t)
        const label = t === 'app' ? 'Apps' : t === 'link' ? 'Links' : t === 'reading' ? 'Reading list' : 'Favorites'
        const tree = (t === 'fav' || t === 'reading') ? [] : pruneTree(buildTree(folders, list), !q && t === sections[0], foldersWithItems)
        return (
          <section className="lib-section" key={t}>
            <div className="lib-section-head">
              <h2>{label} <b>{list.length}</b></h2>
              <div className="pager">
                <div className="sizes" role="group" aria-label={`Page size for ${label.toLowerCase()}`}>
                  {SIZES.map(s => (
                    <button key={s} className={sizes[t] === s ? 'on' : ''} onClick={() => setSizes(prev => ({ ...prev, [t]: s }))}>
                      {s}
                    </button>
                  ))}
                </div>
                {(t === 'fav' || t === 'reading') && (
                  <div className="pagenav">
                    <button disabled={favPage <= 1} onClick={() => setPages(prev => ({ ...prev, [t]: favPage - 1 }))} aria-label="Previous page">
                      <Icon name="chevronLeft" size={14} />
                    </button>
                    <span>{favPage} / {favTotalPages}</span>
                    <button disabled={favPage >= favTotalPages} onClick={() => setPages(prev => ({ ...prev, [t]: favPage + 1 }))} aria-label="Next page">
                      <Icon name="chevron" size={14} />
                    </button>
                  </div>
                )}
              </div>
            </div>

            {list.length === 0 && <div className="empty-line">None</div>}

            {(t === 'fav' || t === 'reading') ? (
              <div className="grid">
                {slice.map((it, i) => renderCard(it, i))}
              </div>
            ) : tree.map((node, i) => renderNode(node, 0, i, `${t}-${node.folder.id}`, t))}
          </section>
        )
      })}

      <footer className="lib-foot">
        {version && (
          <a href="https://github.com/aseemsavio/linq" target="_blank" rel="noreferrer">
            linq v{version}
          </a>
        )}
      </footer>

      {folderMenu && createPortal(
        <>
          <div className="menu-backdrop" onClick={() => setFolderMenu(null)} />
          <div
            className="menu folder-menu"
            style={{ position: 'fixed', left: folderMenu.x, top: folderMenu.y, right: 'auto', width: 190 }}
          >
            <button onClick={() => { const f = folderMenu.folder; setFolderMenu(null); setEditingFolder(f) }}>
              <Icon name="edit" size={15} /> Edit
            </button>
            <button onClick={() => { const f = folderMenu.folder; setFolderMenu(null); togglePin(f) }}>
              <Icon name="star" size={15} /> {folderMenu.folder.is_pinned ? 'Unpin' : 'Pin'}
            </button>
            <button
              disabled={!(() => { const s = ordered.filter(x => x.parent_id === folderMenu.folder.parent_id); return s.findIndex(x => x.id === folderMenu.folder.id) > 0 })()}
              onClick={() => { const f = folderMenu.folder; setFolderMenu(null); moveSibling(f, -1) }}
            >
              <Icon name="up" size={15} /> Move up
            </button>
            <button
              disabled={!(() => { const s = ordered.filter(x => x.parent_id === folderMenu.folder.parent_id); const i = s.findIndex(x => x.id === folderMenu.folder.id); return i >= 0 && i < s.length - 1 })()}
              onClick={() => { const f = folderMenu.folder; setFolderMenu(null); moveSibling(f, 1) }}
            >
              <Icon name="down" size={15} /> Move down
            </button>
            <button
              className="danger"
              onClick={() => { const f = folderMenu.folder; setFolderMenu(null); setDeletingFolder(f) }}
            >
              <Icon name="trash" size={15} /> Delete
            </button>
          </div>
        </>,
        document.body,
      )}

      {editingFolder && (
        <FolderEditor
          folder={editingFolder}
          folders={folders}
          onClose={() => setEditingFolder(null)}
          onSaved={next => { onFoldersChange(next); setEditingFolder(null); onToast?.('Folder saved') }}
        />
      )}

      {deletingFolder && (
        <ConfirmDialog
          title={`Delete ${deletingFolder.name}?`}
          body="Only empty folders can be deleted."
          onCancel={() => setDeletingFolder(null)}
          onConfirm={() => { const f = deletingFolder; setDeletingFolder(null); removeFolder(f) }}
        />
      )}

      {preview && preview.state === 'ok' && createPortal(
        <div className="card-preview" style={previewBox(preview.rect)} aria-hidden="true">
          <img src={api.linkPreviewUrl(preview.id, preview.linkId)} alt="" />
        </div>,
        document.body,
      )}

      {detail && (
        <ItemDetail
          item={items.find(i => i.id === detail.id) || detail}
          onClose={closeDetail}
          onOpen={it => { closeDetail(); onOpen(it) }}
          onOpenLink={onRecordLink}
          onEdit={onEdit}
          onDelete={onDelete}
          onToggleFav={onToggleFav}
          onToggleRead={onToggleRead}
          onToggleArchive={onToggleArchive}
          onToggleReadingList={onToggleReadingList}
          onCopy={onCopy}
        />
      )}
    </main>
  )
}
