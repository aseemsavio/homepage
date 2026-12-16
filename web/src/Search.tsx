import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { api, isPreviewableUrl, linkDraft, previewBox, type Item, type ItemLink, type RecentGroups, type SearchResponse } from './api'
import { Icon } from './icons'
import { ConfirmDialog, ItemDetail } from './components'

type Props = {
  recent: RecentGroups
  inputRef: React.Ref<HTMLInputElement>
  onOpen: (it: Item, link?: ItemLink) => void
  onAdd: (q: string) => void
  onEdit: (it: Item) => void
  onDelete: (it: Item) => void
  onToggleFav: (it: Item) => void
  onToggleRead: (it: Item) => void
  onToggleArchive: (it: Item) => void
  onToggleReadingList: (it: Item) => void
  onCopy: (it: Item) => void
  onActiveChange?: (active: boolean) => void
  /** Incremented by the shell when the user navigates home while already on `/`. */
  navSignal?: number
}

const RECENT_LABEL_MAX = 32
function recentLabel(title: string) {
  return title.length > RECENT_LABEL_MAX ? `${title.slice(0, RECENT_LABEL_MAX - 1).trimEnd()}…` : title
}

function readSearchUrl(): { term: string; page: number } {
  try {
    const params = new URLSearchParams(window.location.search)
    const term = (params.get('q') || '').trim()
    const rawPage = Number(params.get('page') || '1')
    const page = Number.isFinite(rawPage) && rawPage >= 1 ? Math.floor(rawPage) : 1
    return { term, page }
  } catch {
    return { term: '', page: 1 }
  }
}

function searchUrl(term: string, page = 1) {
  const params = new URLSearchParams()
  params.set('q', term)
  if (page > 1) params.set('page', String(page))
  return `/?${params.toString()}`
}

function pageList(page: number, pages: number): (number | 'gap')[] {
  if (pages <= 7) return Array.from({ length: pages }, (_, i) => i + 1)
  const out: (number | 'gap')[] = [1]
  const start = Math.max(2, page - 1)
  const end = Math.min(pages - 1, page + 1)
  if (start > 2) out.push('gap')
  for (let i = start; i <= end; i++) out.push(i)
  if (end < pages - 1) out.push('gap')
  out.push(pages)
  return out
}

function ResultCard({ hit, index, active, onOpen, onActivate, onToggleFav, onToggleRead, onToggleReadingList, onCopy, onMenu, onPreview, onPreviewEnd }: {
  hit: { score: number; item: Item }
  index: number
  active: boolean
  onOpen: (it: Item) => void
  onActivate: (i: number) => void
  onToggleFav: (it: Item) => void
  onToggleRead: (it: Item) => void
  onToggleReadingList: (it: Item) => void
  onCopy: (it: Item) => void
  onMenu: (e: React.MouseEvent<HTMLButtonElement>, it: Item) => void
  onPreview?: (it: Item, rect: DOMRect) => void
  onPreviewEnd?: () => void
}) {
  const it = hit.item
  const previewTimer = useRef<number | undefined>(undefined)
  const startPreview = (e: React.MouseEvent<HTMLElement>) => {
    if (!onPreview) return
    if (!window.matchMedia?.('(hover: hover) and (pointer: fine)').matches) return
    const el = e.currentTarget
    window.clearTimeout(previewTimer.current)
    previewTimer.current = window.setTimeout(() => onPreview(it, el.getBoundingClientRect()), 350)
  }
  const stopPreview = () => {
    window.clearTimeout(previewTimer.current)
    onPreviewEnd?.()
  }
  return (
    <article
      className={`result-card type-${it.type} ${active ? 'active' : ''}`}
      data-index={index}
      role="listitem"
      style={{ animationDelay: `${Math.min(index, 12) * 18}ms` }}
      onMouseEnter={e => { onActivate(index); startPreview(e) }}
      onMouseLeave={stopPreview}
    >
      <button className="result-open" onClick={() => onOpen(it)} title={it.links[0]?.url || it.title}>
        <span className="result-glyph"><Icon name={it.icon} size={18} /></span>
        <span className="result-copy">
          <span className="result-title">{it.title}</span>
          <span className="result-line">
            <span className="result-folder">{it.folder_name || 'Home'}</span>
            {it.is_reading_list && <span className="result-tag">Reading list</span>}
            {it.is_unread && <span className="result-tag">Unread</span>}
            {it.is_archived && <span className="result-tag">Archived</span>}
            {it.tags.slice(0, 3).map(t => <span key={t} className="result-tag">#{t}</span>)}
          </span>
        </span>
      </button>
      <div className="result-actions">
        <button
          className={`iconbtn bookmark ${it.is_reading_list ? 'on' : ''}`}
          onClick={() => onToggleReadingList(it)}
          aria-label={it.is_reading_list ? 'Remove from reading list' : 'Add to reading list'}
          title={it.is_reading_list ? 'Remove from reading list' : 'Add to reading list'}
        >
          <Icon name="bookmark" size={14} />
        </button>
        <button
          className={`iconbtn read ${!it.is_unread ? 'on' : ''}`}
          onClick={() => onToggleRead(it)}
          aria-label={it.is_unread ? 'Mark read' : 'Mark unread'}
          title={it.is_unread ? 'Mark read' : 'Mark unread'}
        >
          <Icon name={it.is_unread ? 'check' : 'bookopen'} size={14} />
        </button>
        <button
          className={`iconbtn star ${it.is_favorite ? 'on' : ''}`}
          onClick={() => onToggleFav(it)}
          aria-label={it.is_favorite ? 'Unfavorite' : 'Favorite'}
          title={it.is_favorite ? 'Unfavorite' : 'Favorite'}
        >
          <Icon name="star" size={14} />
        </button>
        <button className="iconbtn" onClick={() => onCopy(it)} aria-label="Copy link" title="Copy link">
          <Icon name="copy" size={14} />
        </button>
        <button className="iconbtn" onClick={e => onMenu(e, it)} aria-label="More actions" title="More actions">
          <Icon name="more" size={15} />
        </button>
      </div>
    </article>
  )
}

export function SearchStage({
  recent, inputRef, onOpen, onAdd, onEdit, onDelete, onToggleFav, onToggleRead, onToggleArchive, onToggleReadingList, onCopy, onActiveChange, navSignal = 0,
}: Props) {
  const [q, setQ] = useState('')
  const [submitted, setSubmitted] = useState('')
  const [page, setPage] = useState(1)
  const [data, setData] = useState<SearchResponse | null>(null)
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState('')
  const [focused, setFocused] = useState(false)
  const [open, setOpen] = useState(false)
  const [closing, setClosing] = useState(false)
  const [active, setActive] = useState(-1)
  const [detail, setDetail] = useState<Item | null>(null)
  const [menu, setMenu] = useState<{ item: Item; x: number; y: number } | null>(null)
  const [askDelete, setAskDelete] = useState<Item | null>(null)
  const [preview, setPreview] = useState<{ id: string; linkId: string; rect: DOMRect; state: 'loading' | 'ok' | 'none' } | null>(null)
  const [readingOnly, setReadingOnly] = useState(false)
  const readingOnlyRef = useRef(false)
  const draft = useMemo(() => linkDraft(q), [q])

  const localRef = useRef<HTMLInputElement | null>(null)
  const stageRef = useRef<HTMLElement | null>(null)
  const sheetRef = useRef<HTMLElement | null>(null)
  const ctrlRef = useRef<AbortController | null>(null)
  const closeTimer = useRef<number | undefined>(undefined)
  const previewSeen = useRef<Record<string, 'ok' | 'none'>>({})
  const previewToken = useRef(0)
  const lastNav = useRef(navSignal)

  const bindRef = (el: HTMLInputElement | null) => {
    localRef.current = el
    if (typeof inputRef === 'function') inputRef(el)
    else if (inputRef) (inputRef as React.MutableRefObject<HTMLInputElement | null>).current = el
  }

  const run = useCallback((term: string, nextPage: number) => {
    ctrlRef.current?.abort()
    const ctrl = new AbortController()
    ctrlRef.current = ctrl
    setLoading(true)
    setError('')
    api.search(term, nextPage, ctrl.signal, readingOnlyRef.current ? { unread: true } : undefined)
      .then(r => {
        if (ctrl.signal.aborted) return
        setData(r)
        setActive(-1)
        setLoading(false)
      })
      .catch((e: any) => {
        if (ctrl.signal.aborted) return
        setError(e?.message || 'Search failed')
        setLoading(false)
      })
  }, [])

  const clearSearchUrl = useCallback(() => {
    if (window.location.pathname === '/' && window.location.search) {
      window.history.replaceState({}, '', '/')
    }
  }, [])

  const endPreview = useCallback(() => {
    previewToken.current++
    setPreview(null)
  }, [])

  const resetAll = useCallback(() => {
    ctrlRef.current?.abort()
    if (closeTimer.current) window.clearTimeout(closeTimer.current)
    previewToken.current++
    setPreview(null)
    setOpen(false)
    setClosing(false)
    setActive(-1)
    setMenu(null)
    setDetail(null)
    setAskDelete(null)
    setSubmitted('')
    setData(null)
    setPage(1)
    setQ('')
    setLoading(false)
    setError('')
  }, [])

  const searchTerm = useCallback((term: string, nextPage = 1, fromUrl = false) => {
    if (!fromUrl) {
      const next = searchUrl(term, nextPage)
      const current = window.location.pathname + window.location.search
      if (window.location.pathname === '/' && current !== next) {
        window.history.pushState({}, '', next)
      }
    }
    if (closeTimer.current) window.clearTimeout(closeTimer.current)
    previewToken.current++
    setPreview(null)
    setClosing(false)
    setOpen(true)
    setSubmitted(term)
    setPage(nextPage)
    setData(null)
    setActive(-1)
    run(term, nextPage)
  }, [run])

  useEffect(() => () => {
    ctrlRef.current?.abort()
    if (closeTimer.current) window.clearTimeout(closeTimer.current)
    previewToken.current++
  }, [])

  useEffect(() => { onActiveChange?.(open) }, [open, onActiveChange])
  useEffect(() => () => { onActiveChange?.(false) }, [onActiveChange])

  // Restore/clear search from the URL on mount and on browser back/forward.
  useEffect(() => {
    const applyLocation = () => {
      if (window.location.pathname !== '/') return
      const { term, page: urlPage } = readSearchUrl()
      if (term) {
        setQ(term)
        searchTerm(term, urlPage, true)
      } else {
        resetAll()
      }
    }
    applyLocation()
    window.addEventListener('popstate', applyLocation)
    return () => window.removeEventListener('popstate', applyLocation)
  }, [searchTerm, resetAll])

  // Brand/home click or keyboard shortcut while already on `/` resets search.
  useEffect(() => {
    if (lastNav.current === navSignal) return
    lastNav.current = navSignal
    resetAll()
    clearSearchUrl()
    localRef.current?.focus()
  }, [navSignal, resetAll, clearSearchUrl])

  useEffect(() => {
    if (active < 0) return
    const el = sheetRef.current?.querySelector<HTMLElement>(`.result-card[data-index="${active}"]`)
    el?.scrollIntoView({ block: 'nearest' })
  }, [active])

  useEffect(() => {
    if (!menu) return
    const close = () => setMenu(null)
    window.addEventListener('resize', close)
    return () => window.removeEventListener('resize', close)
  }, [menu])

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

  // The preview box is anchored to a scrolling sheet, so it goes away on move.
  useEffect(() => {
    if (!preview) return
    const clear = () => { previewToken.current++; setPreview(null) }
    window.addEventListener('scroll', clear, true)
    window.addEventListener('resize', clear)
    return () => {
      window.removeEventListener('scroll', clear, true)
      window.removeEventListener('resize', clear)
    }
  }, [preview])

  const goPage = (p: number) => {
    if (p < 1 || p === page || !submitted) return
    sheetRef.current?.scrollTo({ top: 0, behavior: 'smooth' })
    searchTerm(submitted, p)
  }

  const closeSheet = useCallback(() => {
    clearSearchUrl()
    setOpen(false)
    setClosing(true)
    setActive(-1)
    setMenu(null)
    endPreview()
    ctrlRef.current?.abort()
    if (closeTimer.current) window.clearTimeout(closeTimer.current)
    closeTimer.current = window.setTimeout(() => {
      setClosing(false)
      setSubmitted('')
      setData(null)
      setPage(1)
      setQ('')
      setLoading(false)
      setError('')
    }, 240)
  }, [clearSearchUrl, endPreview])

  // Escape anywhere in the results view returns to the main palette.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented) return
      if (menu || detail || askDelete) return
      if (open || closing) {
        e.preventDefault()
        closeSheet()
        localRef.current?.focus()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [open, closing, menu, detail, askDelete, closeSheet])

  const openResult = (it: Item, link?: ItemLink) => {
    clearSearchUrl()
    endPreview()
    onOpen(it, link)
    closeSheet()
  }

  const startCreate = (url: string) => {
    clearSearchUrl()
    endPreview()
    onAdd(url)
    setQ('')
    if (open || closing) closeSheet()
  }

  const submit = (e?: React.FormEvent) => {
    e?.preventDefault()
    const term = q.trim()
    if (!term) return
    if (draft) { startCreate(draft.url); return }
    searchTerm(term)
  }

  const clear = () => {
    if (open || closing) { closeSheet(); localRef.current?.focus(); return }
    setQ('')
    localRef.current?.focus()
  }

  const onInputKey = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'Escape') {
      e.preventDefault()
      if (open || closing) closeSheet()
      else { setQ(''); localRef.current?.blur() }
      return
    }
    if (e.key === 'ArrowDown' && open && data?.items.length) {
      e.preventDefault()
      setActive(a => Math.min(a + 1, data.items.length - 1))
      return
    }
    if (e.key === 'ArrowUp' && open && data?.items.length) {
      e.preventDefault()
      setActive(a => Math.max(a - 1, -1))
      return
    }
    if (e.key === 'Enter' && active >= 0 && data?.items[active]) {
      e.preventDefault()
      openResult(data.items[active].item)
    }
  }

  const toggleFav = (it: Item) => {
    setData(d => d ? {
      ...d,
      items: d.items.map(h => h.item.id === it.id
        ? { ...h, item: { ...h.item, is_favorite: !h.item.is_favorite } }
        : h),
    } : d)
    onToggleFav(it)
  }

  const toggleRead = (it: Item) => {
    if (readingOnlyRef.current && it.is_unread) {
      setData(d => d ? {
        ...d,
        total: Math.max(0, d.total - 1),
        count: Math.max(0, d.count - 1),
        items: d.items.filter(h => h.item.id !== it.id),
      } : d)
    } else {
      setData(d => d ? {
        ...d,
        items: d.items.map(h => h.item.id === it.id
          ? { ...h, item: { ...h.item, is_unread: !h.item.is_unread } }
          : h),
      } : d)
    }
    onToggleRead(it)
  }

  const toggleReadingList = (it: Item) => {
    setData(d => d ? {
      ...d,
      items: d.items.map(h => h.item.id === it.id
        ? { ...h, item: { ...h.item, is_reading_list: !h.item.is_reading_list } }
        : h),
    } : d)
    onToggleReadingList(it)
  }

  const toggleArchive = (it: Item) => {
    if (!it.is_archived) {
      setData(d => d ? {
        ...d,
        total: Math.max(0, d.total - 1),
        count: Math.max(0, d.count - 1),
        items: d.items.filter(h => h.item.id !== it.id),
      } : d)
    }
    onToggleArchive(it)
  }

  const toggleReadingOnly = () => {
    const next = !readingOnly
    setReadingOnly(next)
    readingOnlyRef.current = next
    if (submitted) run(submitted, 1)
  }

  const removeHit = (it: Item) => {
    setData(d => d ? {
      ...d,
      total: Math.max(0, d.total - 1),
      count: Math.max(0, d.count - 1),
      items: d.items.filter(h => h.item.id !== it.id),
    } : d)
    onDelete(it)
  }

  const openMenu = (e: React.MouseEvent<HTMLButtonElement>, it: Item) => {
    endPreview()
    const r = e.currentTarget.getBoundingClientRect()
    const width = 192
    const height = 340
    let x = Math.min(r.right - width, window.innerWidth - width - 12)
    x = Math.max(12, x)
    let y = r.bottom + 8
    if (y + height > window.innerHeight - 12) y = Math.max(12, r.top - height - 8)
    setMenu({ item: it, x, y })
  }

  const recentEntries = useMemo(
    () => [...recent.frequent, ...recent.recent].slice(0, 5),
    [recent],
  )

  const hits = data?.items ?? []
  const total = data?.total ?? 0
  const pageSize = data?.page_size ?? 10
  const pages = Math.max(1, Math.ceil(total / pageSize))
  const totalLabel = data?.total_capped ? `${total}+` : `${total}`
  const scene = useMemo(() => {
    const counts: Record<string, number> = {}
    for (const h of hits) counts[h.item.type] = (counts[h.item.type] || 0) + 1
    return Object.entries(counts).sort((a, b) => b[1] - a[1])[0]?.[0] || 'all'
  }, [hits])

  const onMove = (e: React.PointerEvent) => {
    const el = stageRef.current
    if (!el) return
    const r = el.getBoundingClientRect()
    el.style.setProperty('--mx', `${e.clientX - r.left}px`)
    el.style.setProperty('--my', `${e.clientY - r.top}px`)
  }

  const showSheet = open || closing
  const showHead = loading || (data && total > 0)
  const stale = open && submitted !== '' && q.trim().toLowerCase() !== submitted.toLowerCase()

  return (
    <main className={`stage ${open ? 'active' : ''} ${draft ? 'drafting' : ''}`} data-scene={scene} onPointerMove={onMove} ref={stageRef}>
      <div className="stage-aurora" aria-hidden="true" />
      <div className="stage-orb" aria-hidden="true" />

      <div className="dock">
        <form className={`search-field ${focused ? 'focused' : ''}`} onSubmit={submit} role="search">
          <span className="lead"><Icon name="search" size={20} /></span>
          <input
            ref={bindRef}
            value={q}
            onChange={e => { setQ(e.target.value); setActive(-1) }}
            onFocus={() => setFocused(true)}
            onBlur={() => setFocused(false)}
            onKeyDown={onInputKey}
            placeholder="Search anything"
            aria-label="Search apps and links"
            autoComplete="off"
            autoCapitalize="off"
            spellCheck={false}
          />
          {q && (
            <button type="button" className="kbd clear" onClick={clear} aria-label="Clear search">
              <Icon name="x" size={12} />
            </button>
          )}
          <button
            type="submit"
            className="search-go"
            disabled={!q.trim()}
            aria-label={draft ? 'Create link' : 'Search'}
            title={draft ? 'Create link' : 'Search'}
          >
            <Icon name={draft ? 'plus' : 'chevron'} size={18} />
          </button>
        </form>

        {draft && (
          <div className="dock-draft" aria-live="polite">
            <button type="button" className="dock-draft-main" onClick={() => startCreate(draft.url)}>
              <span className="dock-draft-icon"><Icon name="plus" size={15} /></span>
              <span className="dock-draft-copy">
                <span className="dock-draft-title">Create link</span>
                <span className="dock-draft-url">{draft.host}</span>
              </span>
              <span className="dock-draft-key"><b>↵</b></span>
            </button>
            <button type="button" className="dock-draft-alt" onClick={() => searchTerm(q.trim())}>
              Search instead
            </button>
          </div>
        )}
      </div>

      {!open && !closing && !draft && recentEntries.length > 0 && (
        <div className="idle-recent">
          <div className="idle-recent-head">Jump back in</div>
          <div className="idle-recent-row">
            {recentEntries.map(e => (
              <button
                key={e.item.id}
                className="recent-chip"
                onClick={() => onOpen(e.item)}
                title={e.item.title}
              >
                <span className="ri" aria-hidden="true"><Icon name={e.item.icon} size={13} /></span>
                <span className="recent-label" aria-hidden="true">{recentLabel(e.item.title)}</span>
                <span className="sr-only">{e.item.title}</span>
              </button>
            ))}
          </div>
        </div>
      )}

      {showSheet && (
        <section
          className={`search-sheet ${closing ? 'closing' : ''}`}
          ref={sheetRef}
          aria-label="Search results"
          aria-busy={loading}
          aria-live="polite"
        >
          <div className="search-inner">
            {showHead && (
              <header className="search-head">
                <div className="search-headline">
                  <span className="search-sheet-title">
                    {loading && !data ? 'Searching' : <>{totalLabel} {total === 1 ? 'result' : 'results'}</>}
                  </span>
                  {stale && <span className="search-stale">for “{submitted}”</span>}
                </div>
                <div className="search-headmeta">
                  <button
                    type="button"
                    className={`search-filter-btn ${readingOnly ? 'on' : ''}`}
                    aria-pressed={readingOnly}
                    onClick={toggleReadingOnly}
                  >
                    <Icon name="bookopen" size={12} /> Reading list
                  </button>
                  {!loading && pages > 1 && <span className="search-sheet-page">{page} / {pages}</span>}
                </div>
              </header>
            )}

            {error && !loading ? (
              <div className="search-empty">
                <span className="empty-orb danger"><Icon name="zap" size={24} /></span>
                <h3>Search failed</h3>
                <p>{error}</p>
                <button className="btn ghost" onClick={() => submit()}>Try again</button>
              </div>
            ) : loading && !data ? (
              <div className="result-grid" aria-hidden="true">
                {[0, 1, 2, 3, 4, 5].map(i => (
                  <div className="result-skel" key={i}>
                    <i /><span><b /><b /></span>
                  </div>
                ))}
              </div>
            ) : hits.length === 0 && data ? (
              <div className="search-empty">
                <span className="empty-orb"><Icon name="search" size={24} /></span>
                <h3>Nothing for “{submitted}”</h3>
                <button className="btn primary" onClick={() => startCreate(submitted)}>
                  <Icon name="plus" size={15} /> Add link
                </button>
              </div>
            ) : (
              <>
                <div className="result-grid" role="list">
                  {hits.map((hit, i) => (
                    <ResultCard
                      key={hit.item.id}
                      hit={hit}
                      index={i}
                      active={i === active}
                      onOpen={openResult}
                      onActivate={setActive}
                      onToggleFav={toggleFav}
                      onToggleRead={toggleRead}
                      onToggleReadingList={toggleReadingList}
                      onCopy={onCopy}
                      onMenu={openMenu}
                      onPreview={startPreview}
                      onPreviewEnd={endPreview}
                    />
                  ))}
                </div>
                {pages > 1 && (
                  <nav className="search-pager" aria-label="Search result pages">
                    <button
                      className="search-pager-btn"
                      disabled={page === 1}
                      onClick={() => goPage(page - 1)}
                      aria-label="Previous page"
                    >
                      <Icon name="chevronleft" size={15} />
                    </button>
                    {pageList(page, pages).map((p, i) =>
                      p === 'gap' ? (
                        <span className="search-pager-gap" key={`g${i}`}>…</span>
                      ) : (
                        <button
                          key={p}
                          className="search-pager-btn"
                          aria-current={p === page ? 'page' : undefined}
                          onClick={() => goPage(p)}
                        >
                          {p}
                        </button>
                      ),
                    )}
                    <button
                      className="search-pager-btn"
                      disabled={page === pages}
                      onClick={() => goPage(page + 1)}
                      aria-label="Next page"
                    >
                      <Icon name="chevron" size={15} />
                    </button>
                  </nav>
                )}
              </>
            )}
          </div>
        </section>
      )}

      {preview && preview.state === 'ok' && createPortal(
        <div className="card-preview" style={previewBox(preview.rect)} aria-hidden="true">
          <img src={api.linkPreviewUrl(preview.id, preview.linkId)} alt="" />
        </div>,
        document.body,
      )}

      {menu && createPortal(
        <>
          <div className="menu-backdrop" onClick={() => setMenu(null)} />
          <div
            className="menu result-menu"
            style={{ position: 'fixed', left: menu.x, top: menu.y, right: 'auto', width: 192 }}
            role="menu"
          >
            <button onClick={() => { setMenu(null); openResult(menu.item) }}>
              <Icon name="external" size={15} /> Open
            </button>
            <button onClick={() => { setMenu(null); onCopy(menu.item) }}>
              <Icon name="copy" size={15} /> Copy link
            </button>
            <button onClick={() => { setMenu(null); toggleReadingList(menu.item) }}>
              <Icon name="bookmark" size={15} /> {menu.item.is_reading_list ? 'Remove from reading list' : 'Add to reading list'}
            </button>
            <button onClick={() => { setMenu(null); toggleRead(menu.item) }}>
              <Icon name={menu.item.is_unread ? 'check' : 'bookopen'} size={15} /> {menu.item.is_unread ? 'Mark read' : 'Mark unread'}
            </button>
            <button onClick={() => { setMenu(null); toggleArchive(menu.item) }}>
              <Icon name={menu.item.is_archived ? 'unarchive' : 'archive'} size={15} /> {menu.item.is_archived ? 'Unarchive' : 'Archive'}
            </button>
            <button onClick={() => { setMenu(null); setDetail(menu.item) }}>
              <Icon name="eye" size={15} /> Details
            </button>
            <button onClick={() => { setMenu(null); onEdit(menu.item) }}>
              <Icon name="edit" size={15} /> Edit
            </button>
            <button className="danger" onClick={() => { setMenu(null); setAskDelete(menu.item) }}>
              <Icon name="trash" size={15} /> Delete
            </button>
          </div>
        </>,
        document.body
      )}

      {askDelete && (
        <ConfirmDialog
          title={`Delete ${askDelete.title}?`}
          body="This cannot be undone."
          onCancel={() => setAskDelete(null)}
          onConfirm={() => { const it = askDelete; setAskDelete(null); removeHit(it) }}
        />
      )}

      {detail && (
        <ItemDetail
          item={detail}
          onClose={() => setDetail(null)}
          onOpen={(it) => { setDetail(null); openResult(it) }}
          onOpenLink={(it, link) => { setDetail(null); openResult(it, link) }}
          onEdit={(it) => { setDetail(null); onEdit(it) }}
          onDelete={(it) => { setDetail(null); removeHit(it) }}
          onToggleFav={toggleFav}
          onToggleRead={toggleRead}
          onToggleArchive={toggleArchive}
          onToggleReadingList={toggleReadingList}
          onCopy={onCopy}
        />
      )}
    </main>
  )
}
