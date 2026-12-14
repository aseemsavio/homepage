import React, { useEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import type { Item, ItemLink } from './api'
import { api } from './api'
import { ItemCard, ItemDetail } from './components'
import { Icon } from './icons'

const SIZES = [12, 24, 48] as const
type Size = typeof SIZES[number]
type Section = 'app' | 'link' | 'fav'
type Tab = 'all' | Section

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

function byFolder(a: Item, b: Item) {
  return (a.folder_name || 'Home').localeCompare(b.folder_name || 'Home') || a.title.localeCompare(b.title)
}

function byTitle(a: Item, b: Item) {
  return a.title.localeCompare(b.title)
}

/** Place the hover box below the card, above it when there is no room. */
function previewBox(rect: DOMRect) {
  const w = 240
  const h = 150
  const pad = 8
  const left = Math.min(Math.max(pad, rect.left), window.innerWidth - w - pad)
  let top = rect.bottom + 10
  if (top + h > window.innerHeight - pad) top = Math.max(pad, rect.top - h - 10)
  return { left, top, width: w, height: h }
}

export function Library({ items, loading, version, onOpen, onEdit, onDelete, onToggleFav, onCopy, onRecordLink, onAdd }: {
  items: Item[]
  loading?: boolean
  version: string
  onOpen: (it: Item) => void
  onEdit: (it: Item) => void
  onDelete: (it: Item) => void
  onToggleFav: (it: Item) => void
  onCopy: (it: Item) => void
  onRecordLink: (it: Item, link: ItemLink) => void
  onAdd: () => void
}) {
  const [tab, setTab] = useState<Tab>('all')
  const [q, setQ] = useState('')
  const [sizes, setSizes] = useState<Record<Section, Size>>({ app: 12, link: 12, fav: 12 })
  const [pages, setPages] = useState<Record<Section, number>>({ app: 1, link: 1, fav: 1 })
  const [detail, setDetail] = useState<Item | null>(null)
  // Per-folder override, keyed by folder name. Folders without an entry use the
  // default: first folder rendered on the current page/tab is open.
  const [folderOpen, setFolderOpen] = useState<Record<string, boolean>>({})
  const pageRef = useRef<HTMLElement | null>(null)
  const originRef = useRef<HTMLElement | null>(null)
  // One hover preview at a time, cached per item so a second hover is instant
  // and never re-fetches. Desktop pointers only; touch never gets here.
  const [preview, setPreview] = useState<{ id: string; linkId: string; rect: DOMRect; state: 'loading' | 'ok' | 'none' } | null>(null)
  const previewSeen = useRef<Record<string, 'ok' | 'none'>>({})
  const previewToken = useRef(0)
  const lastFocus = useRef<HTMLElement | null>(null)
  // Return focus to the card that opened the sheet, so Escape does not drop the
  // keyboard user back at the top of the page.
  const openDetail = (it: Item) => {
    const a = document.activeElement as HTMLElement | null
    lastFocus.current = (a && a !== document.body ? a : originRef.current) || null
    setDetail(it)
  }
  const startPreview = (it: Item, rect: DOMRect) => {
    const link = it.links[0]
    if (!link) return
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

  // Keyboard grid navigation across folder heads and cards. Geometry-based, so
  // it follows the responsive column count and works across folder boundaries
  // (and onto a collapsed folder's head, which Enter or Space then expands).
  //
  // Safari does not focus a button when you click it, so listening on the grid
  // element would never fire there. The listener lives on window, and the
  // element the pointer touched is remembered as the starting point.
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
      // Until the user touches the grid, arrow keys keep scrolling the page.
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
        // Left/Right at the end of a row continue in DOM order (next row, next folder).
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

  const allApps = useMemo(() => items.filter(i => i.type === 'app'), [items])
  const allLinks = useMemo(() => items.filter(i => i.type !== 'app'), [items])
  const apps = useMemo(() => allApps.filter(i => matches(i, q)).sort(byFolder), [allApps, q])
  const links = useMemo(() => allLinks.filter(i => matches(i, q)).sort(byFolder), [allLinks, q])
  const favs = useMemo(
    () => items.filter(i => i.is_favorite && matches(i, q)).sort(byTitle),
    [items, q],
  )

  useEffect(() => { setPages({ app: 1, link: 1, fav: 1 }) }, [q, tab, sizes.app, sizes.link, sizes.fav])

  const sections: Section[] = tab === 'all' ? ['app', 'link'] : [tab]
  const total = apps.length + links.length

  const pageSlice = (list: Item[], t: Section) => {
    const size = sizes[t]
    const start = (pages[t] - 1) * size
    return list.slice(start, start + size)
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

      <div className="tabs" role="tablist" aria-label="Type">
        {([
          ['all', 'All', total],
          ['app', 'Apps', apps.length],
          ['link', 'Links', links.length],
          ['fav', 'Favorites', favs.length],
        ] as const).map(([key, label, n]) => (
          <button key={key} role="tab" aria-selected={tab === key} className={`tab ${tab === key ? 'on' : ''}`} onClick={() => setTab(key)}>
            {label} <i>{n}</i>
          </button>
        ))}
      </div>

      {total === 0 && !q && tab !== 'fav' && (
        <div className="empty">
          <span className="ring"><Icon name="grid" size={22} /></span>
          <h3>Nothing yet</h3>
          <button className="btn primary" onClick={onAdd}><Icon name="plus" size={14} /> Add link</button>
        </div>
      )}

      {total === 0 && q && tab !== 'fav' && (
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
        const list = t === 'app' ? apps : t === 'link' ? links : favs
        if (total === 0 && t !== 'fav') return null
        const size = sizes[t]
        const totalPages = Math.max(1, Math.ceil(list.length / size))
        if (list.length === 0 && (tab === 'all' || t === 'fav')) return null
        const page = Math.min(pages[t], totalPages)
        const slice = pageSlice(list, t)
        const label = t === 'app' ? 'Apps' : t === 'link' ? 'Links' : 'Favorites'
        // Favorites cut across folders, so they render as one flat grid.
        const groups: { name: string; items: Item[] }[] = []
        if (t === 'fav') {
          groups.push({ name: '', items: slice })
        } else {
          for (const it of slice) {
            const name = it.folder_name || 'Home'
            const g = groups[groups.length - 1]
            if (g && g.name === name) g.items.push(it)
            else groups.push({ name, items: [it] })
          }
        }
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
                <div className="pagenav">
                  <button disabled={page <= 1} onClick={() => setPages(prev => ({ ...prev, [t]: page - 1 }))} aria-label="Previous page">
                    <Icon name="chevronLeft" size={14} />
                  </button>
                  <span>{page} / {totalPages}</span>
                  <button disabled={page >= totalPages} onClick={() => setPages(prev => ({ ...prev, [t]: page + 1 }))} aria-label="Next page">
                    <Icon name="chevron" size={14} />
                  </button>
                </div>
              </div>
            </div>

            {list.length === 0 && <div className="empty-line">None</div>}

            {t === 'fav' ? (
              <div className="grid">
                {slice.map((it, i) => (
                  <ItemCard
                    key={it.id}
                    item={it}
                    index={i}
                    onOpen={onOpen}
                    onDetail={openDetail}
                    onEdit={onEdit}
                    onDelete={onDelete}
                    onToggleFav={onToggleFav}
                    onCopy={onCopy}
                    onPreview={startPreview}
                    onPreviewEnd={endPreview}
                  />
                ))}
              </div>
            ) : groups.map((g, gi) => {
              const panelId = `folder-${t}-${g.name.replace(/[^a-zA-Z0-9_-]/g, '-')}`
              // Only the first folder rendered on this page/tab opens by default.
              // While filtering, open everything so a match is never hidden.
              const open = q ? true : (folderOpen[g.name] ?? (t === sections[0] && gi === 0))
              return (
                <div className="folder-block" key={g.name}>
                  <button
                    type="button"
                    className="folder-head"
                    aria-expanded={open}
                    aria-controls={panelId}
                    onClick={() => setFolderOpen(prev => ({ ...prev, [g.name]: !open }))}
                  >
                    <Icon name="folder" size={12} />
                    <span className="fname">{g.name}</span>
                    <span className="fcount">{g.items.length}</span>
                    <span className="fchev"><Icon name="chevron" size={12} /></span>
                  </button>
                  <div className={`folder-body ${open ? 'open' : ''}`} id={panelId}>
                    <div className="folder-body-inner">
                      <div className="grid">
                        {g.items.map((it, i) => (
                          <ItemCard
                            key={it.id}
                            item={it}
                            index={i}
                            onOpen={onOpen}
                            onDetail={openDetail}
                            onEdit={onEdit}
                            onDelete={onDelete}
                            onToggleFav={onToggleFav}
                            onCopy={onCopy}
                            onPreview={startPreview}
                            onPreviewEnd={endPreview}
                          />
                        ))}
                      </div>
                    </div>
                  </div>
                </div>
              )
            })}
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
          onCopy={onCopy}
        />
      )}
    </main>
  )
}
