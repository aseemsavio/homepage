import React, { useEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { api, hostOf, detectType, normalizeUrl, type Item, type ItemLink } from './api'
import { Icon, ICON_NAMES } from './icons'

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

/** A deliberate confirmation for destructive actions. */
export function ConfirmDialog({ title, body, confirmLabel = 'Delete', onConfirm, onCancel }: {
  title: string
  body?: string
  confirmLabel?: string
  onConfirm: () => void
  onCancel: () => void
}) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => { if (e.key === 'Escape') onCancel() }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onCancel])
  return createPortal(
    <div className="overlay confirm-overlay" onMouseDown={onCancel} role="dialog" aria-modal="true" aria-label={title}>
      <div className="confirm" onMouseDown={e => e.stopPropagation()}>
        <span className="confirm-icon"><Icon name="trash" size={22} /></span>
        <h3>{title}</h3>
        {body && <p>{body}</p>}
        <div className="confirm-actions">
          <button className="btn ghost" onClick={onCancel}>Cancel</button>
          <button className="btn danger-solid" onClick={onConfirm}>{confirmLabel}</button>
        </div>
      </div>
    </div>,
    document.body
  )
}

export function ItemCard({ item, onOpen, onDetail, onEdit, onDelete, onToggleFav, onToggleRead, onToggleArchive, onToggleReadingList, onCopy, onPreview, onPreviewEnd, index = 0, selectable = false, selected = false, onSelect, onDragStartItem }: {
  item: Item
  onOpen: (it: Item) => void
  onDetail: (it: Item) => void
  onEdit: (it: Item) => void
  onDelete: (it: Item) => void
  onToggleFav: (it: Item) => void
  onToggleRead: (it: Item) => void
  onToggleArchive: (it: Item) => void
  onToggleReadingList: (it: Item) => void
  onCopy: (it: Item) => void
  onPreview?: (it: Item, rect: DOMRect) => void
  onPreviewEnd?: () => void
  index?: number
  selectable?: boolean
  selected?: boolean
  onSelect?: (it: Item) => void
  onDragStartItem?: (it: Item) => void
}) {
  const [menuPos, setMenuPos] = useState<{ x: number; y: number } | null>(null)
  const [removing, setRemoving] = useState(false)
  const [askDelete, setAskDelete] = useState(false)
  const previewTimer = useRef<number | undefined>(undefined)

  // Desktop only: a short dwell before anything is fetched, so sweeping the
  // mouse across the grid does not fire a request per card.
  const startPreview = (e: React.MouseEvent<HTMLElement>) => {
    if (!onPreview) return
    if (!window.matchMedia?.('(hover: hover) and (pointer: fine)').matches) return
    const el = e.currentTarget
    window.clearTimeout(previewTimer.current)
    previewTimer.current = window.setTimeout(() => onPreview(item, el.getBoundingClientRect()), 350)
  }
  const stopPreview = () => {
    window.clearTimeout(previewTimer.current)
    onPreviewEnd?.()
  }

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
    const height = 340
    let x = Math.min(r.right - width, window.innerWidth - width - 10)
    x = Math.max(10, x)
    let y = r.bottom + 6
    if (y + height > window.innerHeight - 10) y = Math.max(10, r.top - height - 6)
    setMenuPos({ x, y })
  }

  return (
    <article
      className={`card ${item.is_favorite ? 'fav' : ''} ${item.is_unread ? 'unread' : ''} ${item.is_archived ? 'archived' : ''} ${removing ? 'removing' : ''} ${selectable ? 'selectable' : ''} ${selected ? 'selected' : ''}`}
      style={{ animationDelay: `${Math.min(index, 14) * 26}ms` }}
      onMouseEnter={startPreview}
      onMouseLeave={stopPreview}
      draggable={!!onDragStartItem}
      onDragStart={e => {
        if (!onDragStartItem) return
        e.dataTransfer.setData('text/linq-item', item.id)
        e.dataTransfer.setData('text/plain', item.id)
        e.dataTransfer.effectAllowed = 'move'
        onDragStartItem(item)
      }}
    >
      {selectable && (
        <button
          type="button"
          className={`card-select ${selected ? 'on' : ''}`}
          aria-label={selected ? `Deselect ${item.title}` : `Select ${item.title}`}
          aria-pressed={selected}
          onClick={e => { e.stopPropagation(); onSelect?.(item) }}
        >
          <span>{selected && <Icon name="check" size={12} />}</span>
        </button>
      )}
      <button
        className="card-hit"
        onClick={() => (selectable ? onSelect?.(item) : onOpen(item))}
        onKeyDown={e => {
          // Click and Enter open the item; Space keeps the Quick Look detail.
          if (selectable && (e.key === 'Enter' || e.key === ' ')) { e.preventDefault(); onSelect?.(item) }
          else if (e.key === 'Enter') { e.preventDefault(); onOpen(item) }
          else if (e.key === ' ') { e.preventDefault(); onDetail(item) }
        }}
      >
        <span className="tile"><Icon name={item.icon} size={20} /></span>
        <span className="card-txt">
          <span className="card-title">{item.title}</span>
          <span className="card-sub">{cardSubtitle(item)}</span>
          {(item.is_unread || item.is_archived || item.is_reading_list) && (
            <span className="card-state">
              {item.is_reading_list && <span className="state-chip reading">Reading list</span>}
              {item.is_unread && <span className="state-chip">Unread</span>}
              {item.is_archived && <span className="state-chip archived">Archived</span>}
            </span>
          )}
        </span>
      </button>

      <div className={`card-tools ${menuPos ? 'pinned' : ''}`}>
        <button
          className={`iconbtn bookmark ${item.is_reading_list ? 'on' : ''}`}
          onClick={() => onToggleReadingList(item)}
          aria-label={item.is_reading_list ? 'Remove from reading list' : 'Add to reading list'}
          title={item.is_reading_list ? 'Remove from reading list' : 'Add to reading list'}
        >
          <Icon name="bookmark" size={14} />
        </button>
        <button
          className={`iconbtn read ${!item.is_unread ? 'on' : ''}`}
          onClick={() => onToggleRead(item)}
          aria-label={item.is_unread ? 'Mark read' : 'Mark unread'}
          title={item.is_unread ? 'Mark read' : 'Mark unread'}
        >
          <Icon name={item.is_unread ? 'check' : 'bookopen'} size={14} />
        </button>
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
            <button onClick={() => { setMenuPos(null); onDetail(item) }}><Icon name="eye" size={15} /> Details</button>
            <button onClick={() => { setMenuPos(null); onCopy(item) }}><Icon name="copy" size={15} /> Copy link</button>
            <button onClick={() => { setMenuPos(null); onToggleReadingList(item) }}>
              <Icon name="bookmark" size={15} /> {item.is_reading_list ? 'Remove from reading list' : 'Add to reading list'}
            </button>
            <button onClick={() => { setMenuPos(null); onToggleRead(item) }}>
              <Icon name={item.is_unread ? 'check' : 'bookopen'} size={15} /> {item.is_unread ? 'Mark read' : 'Mark unread'}
            </button>
            <button onClick={() => { setMenuPos(null); onToggleArchive(item) }}>
              <Icon name={item.is_archived ? 'unarchive' : 'archive'} size={15} /> {item.is_archived ? 'Unarchive' : 'Archive'}
            </button>
            <button onClick={() => { setMenuPos(null); onEdit(item) }}><Icon name="edit" size={15} /> Edit</button>
            <button
              className="danger"
              onClick={() => { setMenuPos(null); setAskDelete(true) }}
            >
              <Icon name="trash" size={15} /> Delete
            </button>
          </div>
        </>,
        document.body
      )}

      {askDelete && (
        <ConfirmDialog
          title={`Delete ${item.title}?`}
          body="This cannot be undone."
          onCancel={() => setAskDelete(false)}
          onConfirm={() => {
            setAskDelete(false)
            setRemoving(true)
            window.setTimeout(() => onDelete(item), 160)
          }}
        />
      )}
    </article>
  )
}

/** Full detail for one item, reusing the existing overlay/sheet pattern. */
export function ItemDetail({ item, onClose, onOpen, onOpenLink, onEdit, onDelete, onToggleFav, onToggleRead, onToggleArchive, onToggleReadingList, onCopy }: {
  item: Item
  onClose: () => void
  onOpen: (it: Item) => void
  onOpenLink: (it: Item, link: ItemLink) => void
  onEdit: (it: Item) => void
  onDelete: (it: Item) => void
  onToggleFav: (it: Item) => void
  onToggleRead: (it: Item) => void
  onToggleArchive: (it: Item) => void
  onToggleReadingList: (it: Item) => void
  onCopy: (it: Item) => void
}) {
  const sheetRef = useRef<HTMLDivElement | null>(null)
  const [askDelete, setAskDelete] = useState(false)
  useEffect(() => { sheetRef.current?.focus() }, [])
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => { if (e.key === 'Escape') onClose() }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onClose])

  return createPortal(
    <div className="overlay" onMouseDown={onClose} role="dialog" aria-modal="true" aria-label={item.title}>
      <div className="sheet detail-sheet" tabIndex={-1} ref={sheetRef} onMouseDown={e => e.stopPropagation()}>
        <div className="sheet-head detail-head">
          <span className="tile detail-tile"><Icon name={item.icon} size={20} /></span>
          <div className="detail-head-txt">
            <h2>{item.title}</h2>
            <span className="detail-sub">
              {item.folder_name || 'Home'} · {item.type} · {item.is_archived ? 'Archived' : item.is_unread ? 'Unread' : 'Read'}
              {item.is_reading_list ? ' · Reading list' : ''}
            </span>
          </div>
          <button
            className={`iconbtn ${item.is_reading_list ? 'on' : ''}`}
            onClick={() => onToggleReadingList(item)}
            aria-label={item.is_reading_list ? 'Remove from reading list' : 'Add to reading list'}
            title={item.is_reading_list ? 'Remove from reading list' : 'Add to reading list'}
          >
            <Icon name="bookmark" size={16} />
          </button>
          <button
            className={`iconbtn read ${!item.is_unread ? 'on' : ''}`}
            onClick={() => onToggleRead(item)}
            aria-label={item.is_unread ? 'Mark read' : 'Mark unread'}
            title={item.is_unread ? 'Mark read' : 'Mark unread'}
          >
            <Icon name={item.is_unread ? 'check' : 'bookopen'} size={16} />
          </button>
          <button
            className={`iconbtn ${item.is_archived ? 'on' : ''}`}
            onClick={() => onToggleArchive(item)}
            aria-label={item.is_archived ? 'Unarchive' : 'Archive'}
            title={item.is_archived ? 'Unarchive' : 'Archive'}
          >
            <Icon name={item.is_archived ? 'unarchive' : 'archive'} size={16} />
          </button>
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
            onClick={() => setAskDelete(true)}
          >
            <Icon name="trash" size={16} />
          </button>
          <button className="iconbtn" onClick={onClose} aria-label="Close"><Icon name="x" size={18} /></button>
        </div>

        <div className="sheet-body detail-body">
          {item.description && <p className="detail-desc">{item.description}</p>}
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
      {askDelete && (
        <ConfirmDialog
          title={`Delete ${item.title}?`}
          body="This cannot be undone."
          onCancel={() => setAskDelete(false)}
          onConfirm={() => { setAskDelete(false); onClose(); onDelete(item) }}
        />
      )}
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

export function IconRow({ value, onChange }: { value: string; onChange: (s: string) => void }) {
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
  const titleReq = useRef<AbortController | null>(null)
  const titleTimer = useRef<number | undefined>(undefined)
  const titleEdited = useRef(false)
  const titleUrl = useRef('')
  useEffect(() => { urlRef.current?.focus() }, [])
  useEffect(() => () => {
    titleReq.current?.abort()
    if (titleTimer.current) window.clearTimeout(titleTimer.current)
  }, [])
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
    if (titleUrl.current !== norm) {
      titleUrl.current = norm
      titleEdited.current = false
    }
    if (!titleEdited.current || !title.trim()) setTitle(hostOf(norm))
    if (icon === 'globe') setIcon(guessIcon(norm))
    setStep(1)
    // Best-effort page title fetch. The hostname is shown immediately and the
    // title updates only if the user has not already typed their own.
    titleReq.current?.abort()
    if (titleTimer.current) window.clearTimeout(titleTimer.current)
    const ctrl = new AbortController()
    titleReq.current = ctrl
    titleTimer.current = window.setTimeout(() => ctrl.abort(), 5500)
    api.linkTitle(norm, ctrl.signal)
      .then(r => {
        if (ctrl.signal.aborted || titleEdited.current) return
        if (r.title) setTitle(r.title)
      })
      .catch(() => {})
      .finally(() => { if (titleTimer.current) window.clearTimeout(titleTimer.current) })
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
                  onChange={e => { titleEdited.current = true; setTitle(e.target.value) }}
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
  const [askDelete, setAskDelete] = useState(false)
  const urlRef = useRef<HTMLInputElement | null>(null)
  const labelReq = useRef<AbortController | null>(null)
  const labelTimer = useRef<number | undefined>(undefined)
  const labelEdited = useRef(false)
  const parse = (s: string) => s.split(',').map(x => x.trim()).filter(Boolean)

  useEffect(() => { if (addOpen) urlRef.current?.focus() }, [addOpen])

  // When adding another link to an existing item, pre-fill the label from the
  // page title after a short pause, only while the user has not typed a label.
  useEffect(() => {
    if (!addOpen) {
      labelReq.current?.abort()
      if (labelTimer.current) window.clearTimeout(labelTimer.current)
      return
    }
    const raw = newUrl.trim()
    if (!raw || labelEdited.current || newLabel.trim()) return
    let norm = ''
    try { norm = normalizeUrl(raw); new URL(norm) } catch { return }
    labelReq.current?.abort()
    if (labelTimer.current) window.clearTimeout(labelTimer.current)
    const ctrl = new AbortController()
    labelReq.current = ctrl
    labelTimer.current = window.setTimeout(() => {
      api.linkTitle(norm, ctrl.signal)
        .then(r => {
          if (ctrl.signal.aborted || labelEdited.current) return
          if (r.title) setNewLabel(prev => prev.trim() ? prev : r.title!)
        })
        .catch(() => {})
    }, 450)
    return () => {
      if (labelTimer.current) window.clearTimeout(labelTimer.current)
      ctrl.abort()
    }
  }, [addOpen, newUrl, newLabel])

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
    labelReq.current?.abort()
    if (labelTimer.current) window.clearTimeout(labelTimer.current)
    labelEdited.current = false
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
                  <input
                    className="inp"
                    value={newLabel}
                    onChange={e => { labelEdited.current = true; setNewLabel(e.target.value) }}
                    aria-label="Link label"
                    placeholder="Label"
                  />
                  <input className="inp" value={newTags} onChange={e => setNewTags(e.target.value)} aria-label="Link tags" placeholder="Tags" />
                </div>
              </div>
            )}
          </div>
        </div>

        <div className="sheet-foot">
          <button className="btn danger" onClick={() => setAskDelete(true)}>Delete</button>
          <button className="btn primary" onClick={save} disabled={busy}>{busy ? 'Saving' : 'Save'}</button>
        </div>
      </div>
      {askDelete && (
        <ConfirmDialog
          title={`Delete ${item.title}?`}
          body="This cannot be undone."
          onCancel={() => setAskDelete(false)}
          onConfirm={async () => {
            setAskDelete(false)
            await api.remove(item.id)
            onDeleted(item.id)
          }}
        />
      )}
    </div>
  )
}
