import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { api, hostOf, type Item, type ItemLink, type RecentGroups, type SearchResponse } from './api'
import { Icon } from './icons'
import { ItemDetail } from './components'

type Props = {
  recent: RecentGroups
  inputRef: React.Ref<HTMLInputElement>
  onOpen: (it: Item, link?: ItemLink) => void
  onAdd: (q: string) => void
  onEdit: (it: Item) => void
  onDelete: (it: Item) => void
  onToggleFav: (it: Item) => void
  onCopy: (it: Item) => void
  onActiveChange?: (active: boolean) => void
}

const TYPE_LABEL: Record<string, string> = {
  app: 'Apps',
  link: 'Links',
  note: 'Notes',
  bookmark: 'Bookmarks',
  service: 'Services',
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

function ResultCard({ hit, index, active, onOpen, onDetail, onToggleFav, onActivate }: {
  hit: { score: number; item: Item }
  index: number
  active: boolean
  onOpen: (it: Item) => void
  onDetail: (it: Item) => void
  onToggleFav: (it: Item) => void
  onActivate: (i: number) => void
}) {
  const it = hit.item
  const tags = it.tags.slice(0, 3)
  return (
    <article
      className={`result-card type-${it.type} ${active ? 'active' : ''}`}
      data-index={index}
      role="listitem"
      style={{ animationDelay: `${Math.min(index, 10) * 24}ms` }}
      onMouseEnter={() => onActivate(index)}
    >
      <button className="result-hit" onClick={() => onOpen(it)}>
        <span className="result-icon"><Icon name={it.icon} size={18} /></span>
        <span className="result-main">
          <span className="result-top">
            <span className="result-title">{it.title}</span>
            <span className="result-type">{it.type}</span>
          </span>
          <span className="result-meta">
            <span className="result-folder">{it.folder_name || 'Home'}</span>
            {tags.map(t => <span key={t} className="result-tag">#{t}</span>)}
          </span>
          {it.description && <span className="result-desc">{it.description}</span>}
          {it.links.length > 0 && (
            <span className="result-links">
              {it.links.slice(0, 2).map(l => (
                <span key={l.id} className="result-link" title={l.url}>
                  <Icon name="external" size={9} />
                  <span>{l.label || hostOf(l.url)}</span>
                </span>
              ))}
              {it.links.length > 2 && <span className="result-more">+{it.links.length - 2}</span>}
            </span>
          )}
        </span>
      </button>
      <div className="result-actions">
        <button
          className={`iconbtn star ${it.is_favorite ? 'on' : ''}`}
          onClick={() => onToggleFav(it)}
          aria-label={it.is_favorite ? 'Unfavorite' : 'Favorite'}
          title={it.is_favorite ? 'Unfavorite' : 'Favorite'}
        >
          <Icon name="star" size={14} />
        </button>
        <button className="iconbtn" onClick={() => onDetail(it)} aria-label="Details" title="Details">
          <Icon name="eye" size={15} />
        </button>
      </div>
    </article>
  )
}

export function SearchStage({
  recent, inputRef, onOpen, onAdd, onEdit, onDelete, onToggleFav, onCopy, onActiveChange,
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

  const localRef = useRef<HTMLInputElement | null>(null)
  const stageRef = useRef<HTMLElement | null>(null)
  const sheetRef = useRef<HTMLDivElement | null>(null)
  const ctrlRef = useRef<AbortController | null>(null)
  const closeTimer = useRef<number | undefined>(undefined)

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
    api.search(term, nextPage, ctrl.signal)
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

  useEffect(() => () => {
    ctrlRef.current?.abort()
    if (closeTimer.current) window.clearTimeout(closeTimer.current)
  }, [])

  useEffect(() => { onActiveChange?.(open) }, [open, onActiveChange])
  useEffect(() => () => { onActiveChange?.(false) }, [onActiveChange])

  useEffect(() => {
    if (active < 0) return
    const el = sheetRef.current?.querySelector<HTMLElement>(`.result-card[data-index="${active}"]`)
    el?.scrollIntoView({ block: 'nearest' })
  }, [active])

  const submit = (e?: React.FormEvent) => {
    e?.preventDefault()
    const term = q.trim()
    if (!term) return
    if (closeTimer.current) window.clearTimeout(closeTimer.current)
    setClosing(false)
    setOpen(true)
    setSubmitted(term)
    setPage(1)
    setData(null)
    setActive(-1)
    run(term, 1)
  }

  const goPage = (p: number) => {
    if (p < 1 || p === page || !submitted) return
    setPage(p)
    setData(null)
    setActive(-1)
    sheetRef.current?.scrollTo({ top: 0, behavior: 'smooth' })
    run(submitted, p)
  }

  const closeSheet = useCallback(() => {
    setOpen(false)
    setClosing(true)
    setActive(-1)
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
  }, [])

  const clear = () => {
    if (open || closing) { closeSheet(); localRef.current?.focus(); return }
    setQ('')
    localRef.current?.focus()
  }

  const onInputKey = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'Escape') {
      e.preventDefault()
      if (open) closeSheet()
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
      onOpen(data.items[active].item)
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

  const removeHit = (it: Item) => {
    setData(d => d ? {
      ...d,
      total: Math.max(0, d.total - 1),
      count: Math.max(0, d.count - 1),
      items: d.items.filter(h => h.item.id !== it.id),
    } : d)
    onDelete(it)
  }

  const recentEntries = useMemo(
    () => [...recent.frequent, ...recent.recent].slice(0, 5),
    [recent],
  )

  const hits = data?.items ?? []
  const total = data?.total ?? 0
  const pageSize = data?.page_size ?? 50
  const pages = Math.max(1, Math.ceil(total / pageSize))
  const from = total === 0 ? 0 : (page - 1) * pageSize + 1
  const to = Math.min(page * pageSize, total)
  const totalLabel = data?.total_capped ? `${total}+` : `${total}`
  const scene = useMemo(() => {
    const counts: Record<string, number> = {}
    for (const h of hits) counts[h.item.type] = (counts[h.item.type] || 0) + 1
    return Object.entries(counts).sort((a, b) => b[1] - a[1])[0]?.[0] || 'all'
  }, [hits])
  const sceneLabel = scene === 'all' ? 'Results' : (TYPE_LABEL[scene] || 'Results')

  const onMove = (e: React.PointerEvent) => {
    const el = stageRef.current
    if (!el) return
    const r = el.getBoundingClientRect()
    el.style.setProperty('--mx', `${e.clientX - r.left}px`)
    el.style.setProperty('--my', `${e.clientY - r.top}px`)
  }

  const showSheet = open || closing

  return (
    <main className={`stage ${open ? 'active' : ''}`} onPointerMove={onMove} ref={stageRef}>
      <div className="stage-glow" />

      <div className="dock">
        <form className={`search-field ${focused ? 'focused' : ''}`} onSubmit={submit} role="search">
          <span className="lead"><Icon name="search" size={19} /></span>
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
            aria-label="Search"
            title="Search"
          >
            <Icon name="chevron" size={18} />
          </button>
        </form>
        {!open && (
          <div className="dock-hint">
            Press <b>Enter</b> to search. Typos are fine.
          </div>
        )}
      </div>

      {!open && !closing && recentEntries.length > 0 && (
        <div className="idle-recent">
          <div className="idle-recent-head">
            <Icon name="sparkles" size={12} />
            Jump back in
          </div>
          <div className="idle-recent-row">
            {recentEntries.map(e => (
              <button key={e.item.id} className="recent-chip" onClick={() => onOpen(e.item)}>
                <span className="ri"><Icon name={e.item.icon} size={13} /></span>
                {e.item.title}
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
          <header className="search-sheet-head">
            <div>
              <span className="eyebrow">
                <span className="eyebrow-dot" data-scene={scene} />
                {sceneLabel}
              </span>
              <h2 className="search-sheet-title">
                {error ? (
                  <>Search failed for <em>“{submitted}”</em></>
                ) : loading && !data ? (
                  <>Searching for <em>“{submitted}”</em></>
                ) : data && total > 0 ? (
                  <>{totalLabel} {total === 1 ? 'result' : 'results'} for <em>“{submitted}”</em></>
                ) : data ? (
                  <>No results for <em>“{submitted}”</em></>
                ) : (
                  <>Searching for <em>“{submitted}”</em></>
                )}
              </h2>
              <p className="search-sheet-sub">
                {error ? error
                  : loading ? 'Looking across titles, links, tags and folders.'
                  : data && total > 0 ? `Showing ${from} to ${to}${data.total_capped ? ` of the top ${total}` : ''}`
                  : data ? 'Try a different word, or add it as a new link.'
                  : ''}
              </p>
            </div>
            {data && pages > 1 && <div className="search-sheet-page">Page {page} of {pages}</div>}
          </header>

          {error && !loading ? (
            <div className="search-sheet-empty">
              <span className="empty-icon"><Icon name="zap" size={24} /></span>
              <h3>Search failed</h3>
              <p>{error}</p>
              <button className="btn primary" onClick={() => submit()}>Try again</button>
            </div>
          ) : loading && !data ? (
            <div className="result-grid" aria-hidden="true">
              {[0, 1, 2, 3, 4, 5].map(i => <div className="result-skel" key={i} />)}
            </div>
          ) : hits.length === 0 && data ? (
            <div className="search-sheet-empty">
              <span className="empty-icon"><Icon name="search" size={24} /></span>
              <h3>Nothing matched “{submitted}”</h3>
              <p>Check the spelling, try a broader word, or add it to your library.</p>
              <button className="btn primary" onClick={() => onAdd(submitted)}>
                <Icon name="plus" size={15} /> Add to library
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
                    onOpen={onOpen}
                    onDetail={setDetail}
                    onToggleFav={toggleFav}
                    onActivate={setActive}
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
        </section>
      )}

      {detail && (
        <ItemDetail
          item={detail}
          onClose={() => setDetail(null)}
          onOpen={(it) => { setDetail(null); onOpen(it) }}
          onOpenLink={(it, link) => { setDetail(null); onOpen(it, link) }}
          onEdit={(it) => { setDetail(null); onEdit(it) }}
          onDelete={(it) => { setDetail(null); removeHit(it) }}
          onToggleFav={toggleFav}
          onCopy={onCopy}
        />
      )}
    </main>
  )
}
