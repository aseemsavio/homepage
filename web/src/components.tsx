import React, { useEffect, useMemo, useRef, useState } from 'react'
import { api, hostOf, detectType, type Item, type Folder } from './api'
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

export function Palette({ items, onOpenItem, onAdd, inputRef, autoFocus, onActiveChange }: {
  items: Item[]
  onOpenItem: (it: Item) => void
  onAdd: (q: string) => void
  inputRef: React.Ref<HTMLInputElement>
  autoFocus?: boolean
  onActiveChange?: (active: boolean) => void
}) {
  const [q, setQ] = useState('')
  const [open, setOpen] = useState(false)
  const [focused, setFocused] = useState(false)
  const [active, setActive] = useState(0)
  const [closing, setClosing] = useState(false)
  const localRef = useRef<HTMLInputElement | null>(null)
  const bindRef = (el: HTMLInputElement | null) => {
    localRef.current = el
    if (typeof inputRef === 'function') inputRef(el)
    else if (inputRef) (inputRef as any).current = el
  }
  const clear = () => { setQ(''); localRef.current?.focus(); setOpen(true) }
  const isMac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform || '')
  const { raw, loading } = useDebouncedSearch(q)
  const searching = q.trim().length > 0

  const apps = useMemo(() => items.filter(i => i.type === 'app').sort(sortItems), [items])
  const links = useMemo(() => items.filter(i => i.type !== 'app').sort(sortItems), [items])
  const list: Item[] = searching ? (raw ?? []).map(r => r.item) : [...apps, ...links]

  useEffect(() => { setActive(0) }, [q])
  useEffect(() => { if (open) setActive(0) }, [open])
  useEffect(() => { onActiveChange?.(open) }, [open, onActiveChange])
  useEffect(() => () => { onActiveChange?.(false) }, [onActiveChange])

  const close = () => { setClosing(true); setTimeout(() => { setOpen(false); setClosing(false) }, 130) }

  const pick = (it: Item) => {
    if (closing) return
    close()
    onOpenItem(it)
    setFocused(false)
  }
  const create = () => { close(); onAdd(q.trim()); setFocused(false) }

  const onKey = (e: React.KeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'ArrowDown') { e.preventDefault(); if (!open) { setOpen(true); return } setActive(a => Math.min(a + 1, Math.max(list.length - 1, 0))) }
    else if (e.key === 'ArrowUp') { e.preventDefault(); setActive(a => Math.max(a - 1, 0)) }
    else if (e.key === 'Enter') {
      e.preventDefault()
      if (list[active]) pick(list[active])
      else if (searching) create()
    } else if (e.key === 'Escape') { e.preventDefault(); close(); (e.target as HTMLInputElement).blur(); setFocused(false) }
  }

  const row = (it: Item, i: number) => {
    const tags = it.tags.slice(0, 2)
    return (
      <button
        key={it.id}
        className={`prow ${i === active ? 'active' : ''}`}
        style={{ animationDelay: `${Math.min(i, 10) * 18}ms` }}
        onMouseEnter={() => setActive(i)}
        onMouseDown={e => { e.preventDefault(); pick(it) }}
        role="option"
        aria-selected={i === active}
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
            {it.links.length > 1 && <> · {it.links.length} links</>}
          </span>
        </span>
        <span className="prow-enter"><Icon name="enter" size={14} /></span>
      </button>
    )
  }

  const showPanel = open && (focused || closing)

  return (
    <div className="palette-wrap">
      <div className={`palette ${focused ? 'focused' : ''}`} onClick={() => setOpen(true)}>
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
          <div style={{ position: 'fixed', inset: 0, zIndex: 10 }} onMouseDown={() => { close(); setFocused(false) }} />
          <div
            className={`palette-panel ${closing ? 'closing' : ''}`}
            role="listbox"
            onMouseDown={e => e.preventDefault()}
            style={{ position: 'absolute', zIndex: 20 }}
          >
            {!searching && list.length > 0 && (
              <>
                {apps.length > 0 && <div className="pgroup-label">Apps <span>{apps.length}</span></div>}
                {apps.map((it, i) => row(it, i))}
                {links.length > 0 && <div className="pgroup-label">Links <span>{links.length}</span></div>}
                {links.map((it, i) => row(it, apps.length + i))}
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

            {!searching && list.length === 0 && (
              <div className="pempty">Nothing yet</div>
            )}
          </div>
        </>
      )}
      <div className={`keyhints ${focused ? 'show' : ''}`}>
        <span><b>↑</b><b>↓</b> Navigate</span>
        <span><b>↵</b> Open</span>
        <span><b>esc</b> Close</span>
      </div>
    </div>
  )
}

function sortItems(a: Item, b: Item) {
  return Number(b.is_favorite) - Number(a.is_favorite) || a.title.localeCompare(b.title)
}

export function ItemCard({ item, onOpen, onEdit, onDelete, onToggleFav, onCopy, index = 0 }: {
  item: Item
  onOpen: (it: Item) => void
  onEdit: (it: Item) => void
  onDelete: (it: Item) => void
  onToggleFav: (it: Item) => void
  onCopy: (it: Item) => void
  index?: number
}) {
  const [menu, setMenu] = useState(false)
  const [removing, setRemoving] = useState(false)
  return (
    <article className={`card ${removing ? 'removing' : ''}`} style={{ animationDelay: `${Math.min(index, 14) * 26}ms` }}>
      <button className="card-hit" onClick={() => onOpen(item)}>
        <span className="tile"><Icon name={item.icon} size={20} /></span>
        <span className="card-txt">
          <span className="card-title">{item.title}</span>
          <span className="card-sub">{item.description || hostOf(item.links[0]?.url || '')}</span>
        </span>
      </button>

      <div className={`card-tools ${menu ? 'pinned' : ''}`}>
        <button
          className={`iconbtn star ${item.is_favorite ? 'on' : ''}`}
          onClick={() => onToggleFav(item)}
          aria-label={item.is_favorite ? 'Unfavorite' : 'Favorite'}
        >
          <Icon name="star" size={14} />
        </button>
        <button className="iconbtn" onClick={() => setMenu(m => !m)} aria-label="More">
          <Icon name="more" size={15} />
        </button>
      </div>

      {menu && (
        <>
          <div className="menu-backdrop" onClick={() => setMenu(false)} />
          <div className="menu card-menu">
            <button onClick={() => { setMenu(false); onOpen(item) }}><Icon name="external" size={15} /> Open</button>
            <button onClick={() => { setMenu(false); onCopy(item) }}><Icon name="copy" size={15} /> Copy link</button>
            <button onClick={() => { setMenu(false); onEdit(item) }}><Icon name="edit" size={15} /> Edit</button>
            <button
              className="danger"
              onClick={() => {
                setMenu(false)
                if (!confirm(`Delete ${item.title}?`)) return
                setRemoving(true)
                setTimeout(() => onDelete(item), 160)
              }}
            >
              <Icon name="trash" size={15} /> Delete
            </button>
          </div>
        </>
      )}

      {item.tags.length > 0 && (
        <div className="chips">
          {item.tags.map(t => <span key={t} className="tag">{t}</span>)}
        </div>
      )}

      {item.links.length > 0 && (
        <div className="chips">
          {item.links.map(l => (
            <a key={l.id} className="chip-link" href={l.url} target="_blank" rel="noreferrer">
              <Icon name="external" size={11} />
              <span className="cl">{l.label || hostOf(l.url)}</span>
              {l.tags[0] && l.tags[0].toLowerCase() !== (l.label || '').toLowerCase() && <span className="ct">{l.tags[0]}</span>}
            </a>
          ))}
        </div>
      )}
    </article>
  )
}

export function SuggestInput({ value, onChange, kind, placeholder, multi }: {
  value: string
  onChange: (s: string) => void
  kind: string
  placeholder?: string
  multi?: boolean
}) {
  const [opts, setOpts] = useState<string[]>([])
  const [open, setOpen] = useState(false)
  useEffect(() => {
    let live = true
    api.suggest(kind, value).then(r => { if (live) setOpts(r.suggestions.filter(s => s !== value)) }).catch(() => {})
    return () => { live = false }
  }, [value, kind])
  const accept = (o: string) => {
    if (multi) { const parts = value.split(','); parts[parts.length - 1] = o; onChange(parts.join(', ')) }
    else onChange(o)
    setOpen(false)
  }
  return (
    <div className="suggest">
      <input
        className="inp"
        value={value}
        placeholder={placeholder}
        onChange={e => onChange(e.target.value)}
        onFocus={() => setOpen(true)}
        onBlur={() => setTimeout(() => setOpen(false), 140)}
      />
      {open && opts.length > 0 && (
        <div className="suggest-list">
          {opts.slice(0, 8).map(o => (
            <button key={o} type="button" onMouseDown={e => { e.preventDefault(); accept(o) }}>{o}</button>
          ))}
        </div>
      )}
    </div>
  )
}

function IconRow({ value, onChange }: { value: string; onChange: (s: string) => void }) {
  const selRef = useRef<HTMLButtonElement | null>(null)
  useEffect(() => {
    selRef.current?.scrollIntoView({ inline: 'center', block: 'nearest' })
  }, [value])
  return (
    <div className="icon-row">
      {ICON_NAMES.map(n => (
        <button
          key={n}
          ref={n === value ? selRef : undefined}
          type="button"
          className={n === value ? 'on' : ''}
          onClick={() => onChange(n)}
          aria-label={n}
        >
          <Icon name={n} size={16} />
        </button>
      ))}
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

export function AddWizard({ onClose, onCreated, initialUrl }: {
  onClose: () => void
  onCreated: (it: Item) => void
  initialUrl?: string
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
    const norm = /^https?:\/\//i.test(raw) ? raw : `https://${raw}`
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
                placeholder="https://"
                onKeyDown={e => e.key === 'Enter' && next()}
                inputMode="url"
                autoCapitalize="off"
                autoCorrect="off"
                spellCheck={false}
              />
              <div className="hint">Type: {detectType(url || 'https://x') === 'app' ? 'App' : 'Link'}</div>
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
                  <SuggestInput value={folder} onChange={setFolder} kind="folder" placeholder="Home" />
                </div>
                <div className="field">
                  <label>Tags <span className="opt">optional</span></label>
                  <SuggestInput value={tagStr} onChange={setTagStr} kind="tag" multi placeholder="media, infra" />
                </div>
              </div>
              <div className="field">
                <label>Note <span className="opt">optional</span></label>
                <textarea className="inp" value={desc} onChange={e => setDesc(e.target.value)} placeholder="Short note" />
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

export function EditSheet({ item, onClose, onSaved, onDeleted }: {
  item: Item
  onClose: () => void
  onSaved: (it: Item) => void
  onDeleted: (id: string) => void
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
  const parse = (s: string) => s.split(',').map(x => x.trim()).filter(Boolean)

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

  const addLink = async () => {
    if (!newUrl.trim()) return
    const url = /^https?:\/\//i.test(newUrl) ? newUrl : `https://${newUrl}`
    const r = await api.addLink(item.id, { url, label: newLabel || undefined, tags: parse(newTags) })
    setLinks(r.item.links); setNewUrl(''); setNewLabel(''); setNewTags('')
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
            <input className="inp" value={title} onChange={e => setTitle(e.target.value)} />
          </div>
          <div className="field">
            <label>Icon</label>
            <IconRow value={icon} onChange={setIcon} />
          </div>
          <div className="row2">
            <div className="field">
              <label>Folder</label>
              <SuggestInput value={folder} onChange={setFolder} kind="folder" placeholder="Home" />
            </div>
            <div className="field">
              <label>Tags</label>
              <SuggestInput value={tagStr} onChange={setTagStr} kind="tag" multi placeholder="media, infra" />
            </div>
          </div>
          <div className="field">
            <label>Note</label>
            <textarea className="inp" value={desc} onChange={e => setDesc(e.target.value)} placeholder="Short note" />
          </div>

          <div className="field">
            <label>Links <span className="opt">{links.length}</span></label>
            {links.map(l => (
              <div key={l.id} className="link-row">
                <span className="lm">
                  <div className="lt">{l.label || hostOf(l.url)}</div>
                  <div className="lu">{l.url}</div>
                </span>
                {l.tags.length > 0 && <span className="tag">{l.tags[0]}</span>}
                <button
                  className="iconbtn"
                  aria-label="Remove link"
                  onClick={async () => { const r = await api.removeLink(item.id, l.id); setLinks(r.item.links) }}
                >
                  <Icon name="x" size={15} />
                </button>
              </div>
            ))}
            <div className="link-add">
              <input className="inp" value={newUrl} onChange={e => setNewUrl(e.target.value)} placeholder="https://" />
              <div className="pair">
                <input className="inp" value={newLabel} onChange={e => setNewLabel(e.target.value)} placeholder="Label" />
                <input className="inp" value={newTags} onChange={e => setNewTags(e.target.value)} placeholder="Tags" />
              </div>
              <button className="btn ghost" onClick={addLink}><Icon name="plus" size={14} /> Add link</button>
            </div>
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
