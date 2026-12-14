import React, { useEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { api, hostOf, detectType, normalizeUrl, type Item, type ItemLink, type RecentGroups } from './api'
import { Icon, ICON_NAMES } from './icons'

export function tileBg(_color: string) {
  return 'var(--surface-2)'
}

function useDebouncedSearch(q: string) {
  const [raw, setRaw] = useState<{ score: number; item: Item }[] | null>(null)
  const [loading, setLoading] = useState(false)
  const seq = useRef(0)
  useEffect(() => {
    const term = q.trim()
    if (!term) { setRaw(null); setLoading(false); return }
    setLoading(true)
    const id = ++seq.current
    const t = setTimeout(() => {
      api.search(term)
        .then(r => { if (id === seq.current) setRaw(r.items) })
        .catch(() => { if (id === seq.current) setRaw([]) })
        .finally(() => { if (id === seq.current) setLoading(false) })
    }, 140)
    return () => clearTimeout(t)
  }, [q])
  return { raw, loading }
}

export function Palette({ items, recent, onOpenItem, onAdd, inputRef, autoFocus, onActiveChange }: {
  items: Item[]
  recent: RecentGroups
  onOpenItem: (it: Item, link?: ItemLink) => void
  onAdd: (q: string) => void
  inputRef: React.Ref<HTMLInputElement>
  autoFocus?: boolean
  onActiveChange?: (active: boolean) => void
}) {
  const [q, setQ] = useState('')
  const [open, setOpen] = useState(false)
  const [focused, setFocused] = useState(false)
  const [active, setActive] = useState(0)
  const [linkIdx, setLinkIdx] = useState(0)
  const [closing, setClosing] = useState(false)
  const localRef = useRef<HTMLInputElement | null>(null)
  const panelRef = useRef<HTMLDivElement | null>(null)
  const bindRef = (el: HTMLInputElement | null) => {
    localRef.current = el
    if (typeof inputRef === 'function') inputRef(el)
    else if (inputRef) (inputRef as any).current = el
  }
  const clear = () => { setQ(''); localRef.current?.focus(); setOpen(true) }
  const isMac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform || '')
  const { raw, loading } = useDebouncedSearch(q)
  const searching = q.trim().length > 0

  const frequent = recent.frequent
  const recentList = recent.recent
  const recentEntries = useMemo(() => [...frequent, ...recentList], [frequent, recentList])
  const recentDefault = useMemo(() => {
    const m = new Map<string, string>()
    for (const r of recentEntries) if (!m.has(r.item.id)) m.set(r.item.id, r.link_id)
    return m
  }, [recentEntries])
  const list: Item[] = searching ? (raw ?? []).map(r => r.item) : recentEntries.map(r => r.item)

  useEffect(() => { setActive(0) }, [q])
  useEffect(() => { if (open) setActive(0) }, [open])
  useEffect(() => {
    const p = panelRef.current
    const el = p?.querySelector<HTMLElement>('.prow.active')
    if (!p || !el) return
    const top = el.offsetTop
    if (top < p.scrollTop) p.scrollTop = Math.max(0, top - 8)
    else if (top + el.offsetHeight > p.scrollTop + p.clientHeight) p.scrollTop = top + el.offsetHeight - p.clientHeight + 8
  }, [active, list.length])
  useEffect(() => { onActiveChange?.(open) }, [open, onActiveChange])
  useEffect(() => () => { onActiveChange?.(false) }, [onActiveChange])

  useEffect(() => {
    if (!searching && list[active]) {
      const it = list[active]
      const wanted = recentDefault.get(it.id)
      const idx = it.links.findIndex(l => l.id === wanted)
      setLinkIdx(idx >= 0 ? idx : 0)
    } else {
      setLinkIdx(0)
    }
  }, [active, q, recentDefault])

  const close = () => { setClosing(true); setTimeout(() => { setOpen(false); setClosing(false) }, 130) }

  const pick = (it: Item, link?: ItemLink) => {
    if (closing) return
    const chosen = link || it.links[linkIdx] || it.links[0]
    close()
    setQ('')
    onOpenItem(it, chosen)
    setFocused(false)
    localRef.current?.blur()
  }
  const create = () => { const term = q.trim(); close(); setQ(''); onAdd(term); setFocused(false); localRef.current?.blur() }

  const onKey = (e: React.KeyboardEvent<HTMLInputElement>) => {
    const links = list[active]?.links || []
    if (e.key === 'ArrowDown') {
      e.preventDefault()
      if (!open) { setOpen(true); return }
      setActive(a => Math.min(a + 1, Math.max(list.length - 1, 0)))
    } else if (e.key === 'ArrowUp') {
      e.preventDefault()
      setActive(a => Math.max(a - 1, 0))
    } else if (e.key === 'ArrowRight' && links.length > 1) {
      e.preventDefault()
      setLinkIdx(i => (i + 1) % links.length)
    } else if (e.key === 'ArrowLeft' && links.length > 1) {
      e.preventDefault()
      setLinkIdx(i => (i - 1 + links.length) % links.length)
    } else if (e.key === 'Enter') {
      e.preventDefault()
      if (list[active]) pick(list[active])
      else if (searching) create()
    } else if (e.key === 'Escape') {
      e.preventDefault(); close(); (e.target as HTMLInputElement).blur(); setFocused(false)
    }
  }

  const row = (it: Item, i: number) => {
    const tags = it.tags.slice(0, 2)
    const isActive = i === active
    const selected = isActive ? (it.links[linkIdx] || it.links[0]) : it.links[0]
    return (
      <div
        key={it.id}
        className={`prow ${isActive ? 'active' : ''}`}
        style={{ animationDelay: `${Math.min(i, 10) * 18}ms` }}
        onMouseEnter={() => setActive(i)}
        onMouseDown={e => e.preventDefault()}
        onClick={() => pick(it, selected)}
        role="option"
        aria-selected={isActive}
      >
        <span className="prow-bar" />
        <span className="prow-icon"><Icon name={it.icon} size={16} /></span>
        <span className="prow-main">
          <span className="prow-title">
            {it.title}
            <span className="prow-type">{it.type}</span>
          </span>
          <span className="prow-meta">
            <em>{it.folder_name || 'Home'}</em>
            {tags.length > 0 && <> · {tags.map(t => `#${t}`).join(' ')}</>}
          </span>
          {it.links.length > 0 && (
            <span className="prow-links">
              {it.links.map((l, li) => (
                <button
                  key={l.id}
                  type="button"
                  className={`plink ${isActive && li === linkIdx ? 'on' : ''}`}
                  tabIndex={-1}
                  title={l.url}
                  onMouseDown={e => e.preventDefault()}
                  onClick={e => { e.stopPropagation(); pick(it, l) }}
                >
                  <Icon name="external" size={9} />
                  <span className="pl">{l.label || hostOf(l.url)}</span>
                  {l.tags[0] && l.tags[0].toLowerCase() !== (l.label || '').toLowerCase() && <span className="pt">{l.tags[0]}</span>}
                </button>
              ))}
            </span>
          )}
        </span>
        <span className="prow-enter"><Icon name="enter" size={14} /></span>
      </div>
    )
  }

  const showPanel = open && (focused || closing) && (searching || recentEntries.length > 0)

  return (
    <div className="palette-wrap">
      <div
        className={`palette ${focused ? 'focused' : ''}`}
        onClick={() => { setOpen(true); setFocused(true); localRef.current?.focus() }}
      >
        <span className="lead"><Icon name="search" size={19} /></span>
        <input
          ref={bindRef}
          value={q}
          autoFocus={autoFocus}
          onChange={e => { setQ(e.target.value); setOpen(true) }}
          onFocus={() => { setFocused(true); setOpen(true) }}
          onBlur={() => setTimeout(() => { setFocused(false); setOpen(false) }, 120)}
          onKeyDown={onKey}
          placeholder="Search"
          aria-label="Search apps and links"
          autoComplete="off"
          autoCapitalize="off"
          spellCheck={false}
        />
        {q ? (
          <button className="kbd clear" onClick={clear} aria-label="Clear"><Icon name="x" size={12} /></button>
        ) : (
          <span className="kbd">{isMac ? '⌘K' : 'Ctrl K'}</span>
        )}
      </div>

      {showPanel && (
        <>
          <div style={{ position: 'fixed', inset: 0, zIndex: 10 }} onMouseDown={() => { close(); setFocused(false); localRef.current?.blur() }} />
          <div
            ref={panelRef}
            className={`palette-panel ${closing ? 'closing' : ''}`}
            role="listbox"
            aria-label="Results"
            onMouseDown={e => e.preventDefault()}
            style={{ position: 'absolute', zIndex: 20 }}
          >
            {!searching && (frequent.length > 0 || recentList.length > 0) && (
              <>
                {frequent.length > 0 && <div className="pgroup-label">Most used <span>{frequent.length}</span></div>}
                {frequent.map((e, i) => row(e.item, i))}
                {recentList.length > 0 && <div className="pgroup-label">Recent <span>{recentList.length}</span></div>}
                {recentList.map((e, i) => row(e.item, frequent.length + i))}
              </>
            )}

            {searching && loading && (
              <>
                {[0, 1, 2].map(i => <div className="skel" key={i}><i /><b className={i === 2 ? 'short' : ''} /></div>)}
              </>
            )}

            {searching && !loading && list.map((it, i) => row(it, i))}

            {searching && !loading && list.length === 0 && (
              <button className="prow create" onMouseDown={e => { e.preventDefault(); create() }}>
                <span className="prow-icon"><Icon name="plus" size={16} /></span>
                <span className="prow-main">
                  <span className="prow-title">Add “{q.trim()}”</span>
                </span>
                <span className="prow-enter"><Icon name="enter" size={14} /></span>
              </button>
            )}
          </div>
        </>
      )}
      <div className={`keyhints ${focused ? 'show' : ''}`}>
        <span><b>↑</b><b>↓</b> Items</span>
        <span><b>←</b><b>→</b> Links</span>
        <span><b>↵</b> Open</span>
        <span><b>esc</b> Close</span>
      </div>
    </div>
  )
}

function sortItems(a: Item, b: Item) {
  return Number(b.is_favorite) - Number(a.is_favorite) || a.title.localeCompare(b.title)
}

/** One line of secondary context: where it goes, or how many places it has. */
function cardSubtitle(item: Item) {
  const first = item.links[0]
  if (first) {
    const host = hostOf(first.url)
    return item.links.length > 1 ? `${host} · ${item.links.length} links` : host
  }
  return item.description || (item.type === 'app' ? 'App' : 'Link')
}

export function ItemCard({ item, onOpen, onDetail, onEdit, onDelete, onToggleFav, onCopy, index = 0 }: {
  item: Item
  onOpen: (it: Item) => void
  onDetail: (it: Item) => void
  onEdit: (it: Item) => void
  onDelete: (it: Item) => void
  onToggleFav: (it: Item) => void
  onCopy: (it: Item) => void
  index?: number
}) {
  const [menuPos, setMenuPos] = useState<{ x: number; y: number } | null>(null)
  const [removing, setRemoving] = useState(false)

  useEffect(() => {
    if (!menuPos) return
    // Only a real page scroll should close the fixed menu. Inner scroll
    // containers (e.g. the clipped folder body) fire scroll on focus and would
    // close the menu the instant it opens.
    const close = (e: Event) => {
      const t = e.target as Node | null
      if (t && t !== document && t !== document.documentElement) return
      setMenuPos(null)
    }
    window.addEventListener('scroll', close, true)
    window.addEventListener('resize', close)
    return () => {
      window.removeEventListener('scroll', close, true)
      window.removeEventListener('resize', close)
    }
  }, [menuPos])

  const openMenu = (e: React.MouseEvent<HTMLButtonElement>) => {
    if (menuPos) { setMenuPos(null); return }
    const r = e.currentTarget.getBoundingClientRect()
    const width = 196
    const height = 196
    let x = Math.min(r.right - width, window.innerWidth - width - 10)
    x = Math.max(10, x)
    let y = r.bottom + 6
    if (y + height > window.innerHeight - 10) y = Math.max(10, r.top - height - 6)
    setMenuPos({ x, y })
  }

  return (
    <article className={`card ${item.is_favorite ? 'fav' : ''} ${removing ? 'removing' : ''}`} style={{ animationDelay: `${Math.min(index, 14) * 26}ms` }}>
      <button
        className="card-hit"
        onClick={() => onDetail(item)}
        onKeyDown={e => {
          // Enter keeps the fast path: open the item, no extra click.
          if (e.key === 'Enter') { e.preventDefault(); onOpen(item) }
        }}
      >
        <span className="tile"><Icon name={item.icon} size={20} /></span>
        <span className="card-txt">
          <span className="card-title">{item.title}</span>
          <span className="card-sub">{cardSubtitle(item)}</span>
        </span>
      </button>

      <div className={`card-tools ${menuPos ? 'pinned' : ''}`}>
        <button
          className={`iconbtn star ${item.is_favorite ? 'on' : ''}`}
          onClick={() => onToggleFav(item)}
          aria-label={item.is_favorite ? 'Unfavorite' : 'Favorite'}
        >
          <Icon name="star" size={14} />
        </button>
        <button className="iconbtn" onClick={openMenu} aria-label="More">
          <Icon name="more" size={15} />
        </button>
      </div>

      {menuPos && createPortal(
        <>
          <div className="menu-backdrop" onClick={() => setMenuPos(null)} />
          <div
            className="menu card-menu"
            style={{ position: 'fixed', left: menuPos.x, top: menuPos.y, right: 'auto', width: 196 }}
          >
            <button onClick={() => { setMenuPos(null); onOpen(item) }}><Icon name="external" size={15} /> Open</button>
            <button onClick={() => { setMenuPos(null); onCopy(item) }}><Icon name="copy" size={15} /> Copy link</button>
            <button onClick={() => { setMenuPos(null); onEdit(item) }}><Icon name="edit" size={15} /> Edit</button>
            <button
              className="danger"
              onClick={() => {
                setMenuPos(null)
                if (!confirm(`Delete ${item.title}?`)) return
                setRemoving(true)
                setTimeout(() => onDelete(item), 160)
              }}
            >
              <Icon name="trash" size={15} /> Delete
            </button>
          </div>
        </>,
        document.body
      )}
    </article>
  )
}

/** Full detail for one item, reusing the existing overlay/sheet pattern. */
export function ItemDetail({ item, onClose, onOpen, onOpenLink, onEdit, onDelete, onToggleFav, onCopy }: {
  item: Item
  onClose: () => void
  onOpen: (it: Item) => void
  onOpenLink: (it: Item, link: ItemLink) => void
  onEdit: (it: Item) => void
  onDelete: (it: Item) => void
  onToggleFav: (it: Item) => void
  onCopy: (it: Item) => void
}) {
  const [preview, setPreview] = useState<'idle' | 'loading' | 'ok' | 'none'>('idle')
  const primary = item.links[0]
  const sheetRef = useRef<HTMLDivElement | null>(null)
  useEffect(() => { sheetRef.current?.focus() }, [])
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => { if (e.key === 'Escape') onClose() }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onClose])

  // Explicit action only: clicking here is the only way a preview fetch runs.
  const loadPreview = async () => {
    if (!primary || preview === 'loading') return
    setPreview('loading')
    try {
      const r = await api.linkPreview(item.id, primary.id)
      setPreview(r.preview.available ? 'ok' : 'none')
    } catch {
      setPreview('none')
    }
  }

  return createPortal(
    <div className="overlay" onMouseDown={onClose} role="dialog" aria-modal="true" aria-label={item.title}>
      <div className="sheet detail-sheet" tabIndex={-1} ref={sheetRef} onMouseDown={e => e.stopPropagation()}>
        <div className="sheet-head detail-head">
          <span className="tile detail-tile"><Icon name={item.icon} size={20} /></span>
          <div className="detail-head-txt">
            <h2>{item.title}</h2>
            <span className="detail-sub">{item.folder_name || 'Home'} · {item.type}</span>
          </div>
          <button
            className={`iconbtn star ${item.is_favorite ? 'on' : ''}`}
            onClick={() => onToggleFav(item)}
            aria-label={item.is_favorite ? 'Unfavorite' : 'Favorite'}
          >
            <Icon name="star" size={16} />
          </button>
          <button
            className="iconbtn danger-ink"
            aria-label="Delete"
            onClick={() => { if (confirm(`Delete ${item.title}?`)) { onClose(); onDelete(item) } }}
          >
            <Icon name="trash" size={16} />
          </button>
          <button className="iconbtn" onClick={onClose} aria-label="Close"><Icon name="x" size={18} /></button>
        </div>

        <div className="sheet-body detail-body">
          {item.description && <p className="detail-desc">{item.description}</p>}
          {primary && (
            <div className="detail-preview-wrap">
              {preview === 'ok' ? (
                <img
                  className="detail-preview"
                  src={api.linkPreviewUrl(item.id, primary.id)}
                  alt=""
                  loading="lazy"
                />
              ) : (
                <button className="detail-preview-cta" onClick={loadPreview} disabled={preview === 'loading'}>
                  <Icon name="image" size={15} />
                  {preview === 'loading' ? 'Fetching preview' : preview === 'none' ? 'Try preview again' : 'Show preview'}
                </button>
              )}
              {preview === 'none' && <span className="detail-preview-note">No preview available for this site</span>}
            </div>
          )}
          {item.tags.length > 0 && (
            <div className="chips detail-chips">
              {item.tags.map(t => <span key={t} className="tag">{t}</span>)}
            </div>
          )}
          <div className="detail-links">
            <div className="links-head">
              <label>Links</label>
              <span className="opt">{item.links.length}</span>
            </div>
            {item.links.map((l, i) => (
              <a
                key={l.id}
                className="link-card detail-link"
                href={l.url}
                target="_blank"
                rel="noreferrer"
                onClick={() => onOpenLink(item, l)}
              >
                <span className="link-ic"><Icon name={l.icon || 'external'} size={14} /></span>
                <span className="link-info">
                  <span className="link-top">
                    <span className="link-label">{l.label || hostOf(l.url)}</span>
                    {i === 0 && <span className="mini">Primary</span>}
                  </span>
                  <span className="link-url">{l.url}</span>
                  {l.tags.length > 0 && (
                    <span className="link-tags">
                      {l.tags.map(t => <span key={t} className="tag">{t}</span>)}
                    </span>
                  )}
                </span>
              </a>
            ))}
            {item.links.length === 0 && <div className="link-empty">No links</div>}
          </div>
        </div>

        <div className="sheet-foot detail-foot">
          <button className="btn ghost" onClick={() => onCopy(item)}><Icon name="copy" size={14} /> Copy</button>
          <button className="btn ghost" onClick={() => { onClose(); onEdit(item) }}><Icon name="edit" size={14} /> Edit</button>
          <button className="btn primary" onClick={() => { onClose(); onOpen(item) }}>Open</button>
        </div>
      </div>
    </div>,
    document.body
  )
}

export function SuggestInput({ value, onChange, kind, placeholder, multi, onCreate, ariaLabel }: {
  value: string
  onChange: (s: string) => void
  kind: string
  placeholder?: string
  multi?: boolean
  onCreate?: (name: string) => Promise<unknown> | void
  ariaLabel?: string
}) {
  const [opts, setOpts] = useState<string[]>([])
  const [extra, setExtra] = useState<string[]>([])
  const [open, setOpen] = useState(false)
  const [creating, setCreating] = useState(false)

  const current = (multi ? (value.split(',').pop() || '') : value).trim()

  // Debounce plus cancellation: while typing quickly only the last prefix is
  // requested, and the in-flight request is aborted instead of being ignored.
  useEffect(() => {
    const ctrl = new AbortController()
    const t = window.setTimeout(() => {
      api.suggest(kind, current, ctrl.signal)
        .then(r => { if (!ctrl.signal.aborted) setOpts(r.suggestions) })
        .catch(() => {})
    }, 130)
    return () => { window.clearTimeout(t); ctrl.abort() }
  }, [current, kind])

  const suggestions = useMemo(() => {
    const seen = new Set<string>()
    return [...opts, ...extra].filter(v => {
      if (!v || seen.has(v.toLowerCase())) return false
      seen.add(v.toLowerCase())
      return true
    })
  }, [opts, extra])
  const exact = suggestions.some(v => v.toLowerCase() === current.toLowerCase())
  const canCreate = !!onCreate && current.length > 0 && !exact
  const filtered = suggestions.filter(v => current === '' || v.toLowerCase().includes(current.toLowerCase()))

  const accept = (o: string) => {
    if (multi) {
      const parts = value.split(',')
      parts[parts.length - 1] = o
      onChange(parts.join(', '))
    } else {
      onChange(o)
    }
    setOpen(false)
  }

  const commit = async () => {
    if (!canCreate || creating) return
    setCreating(true)
    try {
      await onCreate!(current)
      setExtra(prev => [...prev, current])
      if (multi) {
        const parts = value.split(',')
        parts[parts.length - 1] = current
        onChange(parts.join(', ') + ', ')
      } else {
        onChange(current)
      }
      setOpen(false)
    } catch {
      // keep the field and the menu as they are
    } finally {
      setCreating(false)
    }
  }

  return (
    <div className="suggest">
      <input
        className="inp"
        value={value}
        placeholder={placeholder}
        aria-label={ariaLabel || placeholder || kind}
        autoComplete="off"
        onChange={e => onChange(e.target.value)}
        onFocus={() => setOpen(true)}
        onBlur={() => setTimeout(() => setOpen(false), 140)}
        onKeyDown={e => {
          if (e.key === 'Enter') {
            e.preventDefault()
            if (exact) { accept(current); return }
            if (canCreate) commit()
            else setOpen(false)
          } else if (e.key === 'Escape') {
            setOpen(false)
          }
        }}
      />
      {open && (filtered.length > 0 || canCreate) && (
        <div className="suggest-list">
          {canCreate && (
            <button type="button" className="suggest-create" onMouseDown={e => { e.preventDefault(); commit() }} disabled={creating}>
              <Icon name="plus" size={13} /> Create “{current}”
            </button>
          )}
          {filtered.slice(0, 8).map(o => (
            <button key={o} type="button" onMouseDown={e => { e.preventDefault(); accept(o) }}>{o}</button>
          ))}
        </div>
      )}
    </div>
  )
}

function IconRow({ value, onChange }: { value: string; onChange: (s: string) => void }) {
  const [q, setQ] = useState('')
  const [open, setOpen] = useState(false)
  const inputRef = useRef<HTMLInputElement | null>(null)
  const selRef = useRef<HTMLButtonElement | null>(null)

  const list = useMemo(() => {
    const term = q.trim().toLowerCase()
    return term ? ICON_NAMES.filter(n => n.includes(term)) : ICON_NAMES
  }, [q])

  useEffect(() => {
    selRef.current?.scrollIntoView({ inline: 'center', block: 'nearest' })
  }, [value, q])

  useEffect(() => {
    if (open) inputRef.current?.focus()
  }, [open])

  return (
    <div className="icon-picker">
      <div className="icon-bar">
        <button
          type="button"
          className={`icon-search ${open ? 'on' : ''}`}
          onClick={() => {
            if (open) { setOpen(false); setQ('') }
            else setOpen(true)
          }}
          aria-label="Search icons"
          aria-expanded={open}
        >
          <Icon name="search" size={15} />
        </button>
        <input
          ref={inputRef}
          className={`icon-filter ${open ? 'open' : ''}`}
          value={q}
          tabIndex={open ? 0 : -1}
          onChange={e => setQ(e.target.value)}
          onKeyDown={e => { if (e.key === 'Escape') { setOpen(false); setQ('') } }}
          placeholder="Filter"
          aria-label="Filter icons"
          autoComplete="off"
        />
        <div className="icon-scroll">
          {list.map((n, i) => (
            <button
              key={`${q}-${n}`}
              ref={n === value ? selRef : undefined}
              type="button"
              className={`icon-cell ${n === value ? 'on' : ''}`}
              style={{ animationDelay: `${Math.min(i, 14) * 14}ms` }}
              onClick={() => onChange(n)}
              aria-label={n}
            >
              <Icon name={n} size={16} />
            </button>
          ))}
          {list.length === 0 && <span className="icon-none">None</span>}
        </div>
      </div>
    </div>
  )
}

function guessIcon(u: string) {
  const t = u.toLowerCase()
  if (/plex|jellyfin|sonarr|radarr|jellyseerr/.test(t)) return 'play'
  if (/github/.test(t)) return 'github'
  if (/youtube/.test(t)) return 'youtube'
  if (/grafana|prometheus|uptime/.test(t)) return 'activity'
  if (/tailscale|vault|authentik|zitadel/.test(t)) return 'shield'
  if (/nextcloud/.test(t)) return 'cloud'
  if (/immich|photos/.test(t)) return 'image'
  if (/spotify|music/.test(t)) return 'music'
  if (/ollama|openai|claude/.test(t)) return 'cpu'
  return 'globe'
}

export function AddWizard({ onClose, onCreated, initialUrl, onToast }: {
  onClose: () => void
  onCreated: (it: Item) => void
  initialUrl?: string
  onToast?: (message: string) => void
}) {
  const [step, setStep] = useState(0)
  const [url, setUrl] = useState(initialUrl || '')
  const [title, setTitle] = useState('')
  const [icon, setIcon] = useState('globe')
  const [desc, setDesc] = useState('')
  const [folder, setFolder] = useState('')
  const [tagStr, setTagStr] = useState('')
  const [busy, setBusy] = useState(false)
  const [err, setErr] = useState('')
  const urlRef = useRef<HTMLInputElement | null>(null)
  const titleRef = useRef<HTMLInputElement | null>(null)
  const sheetRef = useRef<HTMLDivElement | null>(null)
  useEffect(() => { urlRef.current?.focus() }, [])
  useEffect(() => {
    if (step === 1) {
      const el = titleRef.current
      if (el) { el.focus(); el.select() }
    } else if (step === 2) {
      sheetRef.current?.focus()
    }
  }, [step])

  const parseTags = (s: string) => s.split(',').map(x => x.trim()).filter(Boolean)

  const next = () => {
    setErr('')
    const raw = url.trim()
    if (!raw) { setErr('Enter a link'); return }
    const norm = normalizeUrl(raw)
    try { new URL(norm) } catch { setErr('Invalid link'); return }
    setUrl(norm)
    if (!title.trim()) setTitle(hostOf(norm))
    if (icon === 'globe') setIcon(guessIcon(norm))
    setStep(1)
  }

  const create = async () => {
    setBusy(true); setErr('')
    try {
      const r = await api.quick({
        url: url.trim(),
        title: title.trim() || hostOf(url.trim()),
        icon,
        description: desc || undefined,
        folder_name: folder || undefined,
        tags: parseTags(tagStr),
      })
      onCreated(r.item)
    } catch (e: any) { setErr(e.message || 'Failed to save') } finally { setBusy(false) }
  }

  return (
    <div className="overlay" onMouseDown={onClose} role="dialog" aria-modal="true" aria-label="Add">
      <div className="sheet" tabIndex={-1} ref={sheetRef} onMouseDown={e => e.stopPropagation()}>
        <div className="sheet-head">
          <h2>{['Add link', 'Name it', 'Details'][step]}</h2>
          <div style={{ flex: 1 }} />
          <button className="iconbtn" onClick={onClose} aria-label="Close"><Icon name="x" size={18} /></button>
        </div>
        <div className="sheet-steps">{[0, 1, 2].map(i => <i key={i} className={i <= step ? 'on' : ''} />)}</div>

        <div className="sheet-body">
          {step === 0 && (
            <div className="field" style={{ marginBottom: 8 }}>
              <label>Link</label>
              <input
                ref={urlRef}
                className="inp"
                value={url}
                onChange={e => setUrl(e.target.value)}
                aria-label="Link"
                placeholder="https:// or 192.168.1.10"
                onKeyDown={e => e.key === 'Enter' && next()}
                inputMode="url"
                autoCapitalize="off"
                autoCorrect="off"
                spellCheck={false}
              />
              <div className="hint">
                {url.trim() ? normalizeUrl(url) : 'https'}
                <span style={{ marginLeft: 8 }}>{detectType(normalizeUrl(url || 'https://x')) === 'app' ? 'App' : 'Link'}</span>
              </div>
            </div>
          )}

          {step === 1 && (
            <>
              <div className="field">
                <label>Title</label>
                <input
                  ref={titleRef}
                  className="inp"
                  value={title}
                  onChange={e => setTitle(e.target.value)}
                  onKeyDown={e => e.key === 'Enter' && create()}
                  aria-label="Title"
                  placeholder="Name"
                />
              </div>
              <div className="field">
                <label>Icon</label>
                <IconRow value={icon} onChange={setIcon} />
              </div>
            </>
          )}

          {step === 2 && (
            <>
              <div className="row2">
                <div className="field">
                  <label>Folder <span className="opt">optional</span></label>
                  <SuggestInput value={folder} onChange={setFolder} kind="folder" placeholder="Home" ariaLabel="Folder" onCreate={(v) => api.createFolder({ name: v })} />
                </div>
                <div className="field">
                  <label>Tags <span className="opt">optional</span></label>
                  <SuggestInput value={tagStr} onChange={setTagStr} kind="tag" multi placeholder="media, infra" ariaLabel="Tags" onCreate={async (v) => { const r = await api.createTag(v); if (r.created) onToast?.('Tag created') }} />
                </div>
              </div>
              <div className="field">
                <label>Note <span className="opt">optional</span></label>
                <textarea className="inp" value={desc} onChange={e => setDesc(e.target.value)} aria-label="Note" placeholder="Short note" />
              </div>
            </>
          )}
          {err && <div className="error-line" style={{ textAlign: 'left' }}>{err}</div>}
        </div>

        <div className="sheet-foot">
          {step > 0 && <button className="btn ghost" onClick={() => setStep(s => s - 1)} disabled={busy}>Back</button>}
          {step === 0 && <button className="btn primary" onClick={next} disabled={busy}>Continue</button>}
          {step === 1 && (
            <>
              <button className="btn ghost" onClick={() => setStep(2)} disabled={busy}>Details</button>
              <button className="btn primary" onClick={create} disabled={busy}>{busy ? 'Saving' : 'Create'}</button>
            </>
          )}
          {step === 2 && <button className="btn primary" onClick={create} disabled={busy}>{busy ? 'Saving' : 'Create'}</button>}
        </div>
      </div>
    </div>
  )
}

export function EditSheet({ item, onClose, onSaved, onDeleted, onToast }: {
  item: Item
  onClose: () => void
  onSaved: (it: Item) => void
  onDeleted: (id: string) => void
  onToast?: (message: string) => void
}) {
  const [title, setTitle] = useState(item.title)
  const [desc, setDesc] = useState(item.description || '')
  const [icon, setIcon] = useState(item.icon)
  const [folder, setFolder] = useState(item.folder_name || '')
  const [tagStr, setTagStr] = useState(item.tags.join(', '))
  const [links, setLinks] = useState(item.links)
  const [newUrl, setNewUrl] = useState('')
  const [newLabel, setNewLabel] = useState('')
  const [newTags, setNewTags] = useState('')
  const [busy, setBusy] = useState(false)
  const [addOpen, setAddOpen] = useState(false)
  const [adding, setAdding] = useState(false)
  const [linkErr, setLinkErr] = useState('')
  const urlRef = useRef<HTMLInputElement | null>(null)
  const parse = (s: string) => s.split(',').map(x => x.trim()).filter(Boolean)

  useEffect(() => { if (addOpen) urlRef.current?.focus() }, [addOpen])

  const save = async () => {
    setBusy(true)
    try {
      const r = await api.update(item.id, {
        title, description: desc || null, icon,
        folder_name: folder || undefined, tags: parse(tagStr), type: item.type,
      })
      onSaved(r.item)
    } finally { setBusy(false) }
  }

  const closeAdd = () => {
    setAddOpen(false); setNewUrl(''); setNewLabel(''); setNewTags(''); setLinkErr('')
  }

  const addLink = async () => {
    const raw = newUrl.trim()
    if (!raw) return
    const url = normalizeUrl(raw)
    try { new URL(url) } catch { setLinkErr('Invalid link'); return }
    setAdding(true); setLinkErr('')
    try {
      const r = await api.addLink(item.id, { url, label: newLabel.trim() || undefined, tags: parse(newTags) })
      setLinks(r.item.links)
      closeAdd()
    } catch {
      setLinkErr('Could not add link')
    } finally {
      setAdding(false)
    }
  }

  const removeLink = async (id: string) => {
    try {
      const r = await api.removeLink(item.id, id)
      setLinks(r.item.links)
    } catch { /* keep list as is */ }
  }

  return (
    <div className="overlay" onMouseDown={onClose} role="dialog" aria-modal="true" aria-label="Edit">
      <div className="sheet" onMouseDown={e => e.stopPropagation()}>
        <div className="sheet-head">
          <h2>Edit</h2>
          <div style={{ flex: 1 }} />
          <button className="iconbtn" onClick={onClose} aria-label="Close"><Icon name="x" size={18} /></button>
        </div>
        <div className="sheet-body">
          <div className="field">
            <label>Title</label>
            <input className="inp" value={title} onChange={e => setTitle(e.target.value)} aria-label="Title" />
          </div>
          <div className="field">
            <label>Icon</label>
            <IconRow value={icon} onChange={setIcon} />
          </div>
          <div className="row2">
            <div className="field">
              <label>Folder</label>
              <SuggestInput value={folder} onChange={setFolder} kind="folder" placeholder="Home" ariaLabel="Folder" onCreate={(v) => api.createFolder({ name: v })} />
            </div>
            <div className="field">
              <label>Tags</label>
              <SuggestInput value={tagStr} onChange={setTagStr} kind="tag" multi placeholder="media, infra" ariaLabel="Tags" onCreate={async (v) => { const r = await api.createTag(v); if (r.created) onToast?.('Tag created') }} />
            </div>
          </div>
          <div className="field">
            <label>Note</label>
            <textarea className="inp" value={desc} onChange={e => setDesc(e.target.value)} aria-label="Note" placeholder="Short note" />
          </div>

          <div className="field links-field">
            <div className="links-head">
              <label>Links</label>
              <span className="opt">{links.length}</span>
            </div>

            <div className="link-list">
              {links.map((l, i) => (
                <div key={l.id} className="link-card">
                  <span className="link-ic"><Icon name={l.icon || 'external'} size={14} /></span>
                  <span className="link-info">
                    <span className="link-top">
                      <span className="link-label">{l.label || hostOf(l.url)}</span>
                      {i === 0 && <span className="mini">Primary</span>}
                    </span>
                    <span className="link-url">{l.url}</span>
                    {l.tags.some(t => t.toLowerCase() !== (l.label || '').toLowerCase()) && (
                      <span className="link-tags">
                        {l.tags
                          .filter(t => t.toLowerCase() !== (l.label || '').toLowerCase())
                          .map(t => <span key={t} className="tag">{t}</span>)}
                      </span>
                    )}
                  </span>
                  <button className="link-remove" onClick={() => removeLink(l.id)} aria-label={`Remove ${l.label || l.url}`}>
                    <Icon name="trash" size={14} />
                  </button>
                </div>
              ))}
              {links.length === 0 && <div className="link-empty">No links</div>}
            </div>

            {!addOpen && (
              <button className="link-add-trigger" onClick={() => setAddOpen(true)}>
                <span className="plus"><Icon name="plus" size={14} /></span>
                Add link
              </button>
            )}

            {addOpen && (
              <div className="link-add-panel">
                <input
                  ref={urlRef}
                  className="inp"
                  value={newUrl}
                  onChange={e => setNewUrl(e.target.value)}
                  onKeyDown={e => {
                    if (e.key === 'Enter') { e.preventDefault(); addLink() }
                    else if (e.key === 'Escape') { e.preventDefault(); closeAdd() }
                  }}
                  placeholder="https:// or 192.168.1.10"
                  aria-label="Link URL"
                  autoComplete="off"
                  autoCapitalize="off"
                  spellCheck={false}
                />
                {linkErr && <div className="error-line" style={{ textAlign: 'left' }}>{linkErr}</div>}
                <div className="link-add-actions">
                  <button className="btn ghost" onClick={closeAdd} disabled={adding}>Cancel</button>
                  <button className="btn primary" onClick={addLink} disabled={adding || !newUrl.trim()}>{adding ? 'Adding' : 'Add'}</button>
                </div>
                <div className="pair">
                  <input className="inp" value={newLabel} onChange={e => setNewLabel(e.target.value)} aria-label="Link label" placeholder="Label" />
                  <input className="inp" value={newTags} onChange={e => setNewTags(e.target.value)} aria-label="Link tags" placeholder="Tags" />
                </div>
              </div>
            )}
          </div>
        </div>

        <div className="sheet-foot">
          <button
            className="btn danger"
            onClick={async () => { if (confirm(`Delete ${item.title}?`)) { await api.remove(item.id); onDeleted(item.id) } }}
          >
            Delete
          </button>
          <button className="btn primary" onClick={save} disabled={busy}>{busy ? 'Saving' : 'Save'}</button>
        </div>
      </div>
    </div>
  )
}
