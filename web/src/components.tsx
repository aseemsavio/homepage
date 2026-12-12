import React, { useEffect, useMemo, useRef, useState } from 'react'
import { api, hostOf, detectType, type Item, type Folder } from './api'
import { Icon, ICON_NAMES, COLOR_SWATCHES } from './icons'

export function tileBg(color: string) {
  const map: Record<string,string> = {
    '#0a0a0a': '#26262a', '#2563eb': '#2563eb', '#0d9488': '#0d9488', '#16a34a': '#16a34a',
    '#d97706': '#d97706', '#ea580c': '#ea580c', '#e11d48': '#e11d48', '#7c3aed': '#7c3aed',
    '#475569': '#475569', '#0891b2': '#0891b2',
  }
  return map[color] || color || '#111111'
}

export function FolderDot({ color }: { color?: string | null }) {
  return <span style={{ width: 8, height: 8, borderRadius: 99, background: color || '#a8a8a8', display: 'inline-block' }} />
}

export function SearchBar({ q, setQ, results, searching, onPick, inputRef }: {
  q: string; setQ: (s: string) => void; results: { score: number; item: Item }[]; searching: boolean;
  onPick: (it: Item) => void; inputRef: React.Ref<HTMLInputElement>
}) {
  const [open, setOpen] = useState(false)
  const [active, setActive] = useState(0)
  const showDrop = open && q.trim().length > 0
  useEffect(() => { setActive(0); if (q.trim()) setOpen(true) }, [q])
  const openItem = (it: Item) => { setOpen(false); onPick(it) }
  return (
    <div className="searchzone">
      <div className="searchbox">
        <Icon name="search" size={20} />
        <input ref={inputRef} value={q} onChange={e => setQ(e.target.value)}
          onFocus={() => setOpen(true)} onBlur={() => setTimeout(() => setOpen(false), 140)}
          onKeyDown={e => {
            if (e.key === 'ArrowDown') { e.preventDefault(); setActive(a => Math.min(a + 1, results.length - 1)) }
            else if (e.key === 'ArrowUp') { e.preventDefault(); setActive(a => Math.max(a - 1, 0)) }
            else if (e.key === 'Enter' && results[active]) { e.preventDefault(); openItem(results[active].item) }
            else if (e.key === 'Escape') { setOpen(false) }
          }}
          placeholder="Search apps and links…  (typos ok)" aria-label="Search" />
        <span className="kbd">⌘K</span>
      </div>
      {showDrop && (
        <div className="autocomplete" role="listbox">
          <div className="head">{searching ? 'Searching…' : results.length ? `${results.length} result${results.length > 1 ? 's' : ''} — Enter opens` : 'No matches'}</div>
          {searching && !results.length && <div className="acempty">Looking through your apps and links…</div>}
          {!searching && results.length === 0 && <div className="acempty">No matches for “{q}”. Try fewer letters, or add it with + Add.</div>}
          {results.map((r, i) => (
            <button key={r.item.id} className={`acrow ${i === active ? 'active' : ''}`} onMouseDown={e => { e.preventDefault(); openItem(r.item) }} onMouseEnter={() => setActive(i)}>
              <span className="tile" style={{ width: 38, height: 38, borderRadius: 11, background: tileBg(r.item.color) }}><Icon name={r.item.icon} size={18} /></span>
              <span style={{ minWidth: 0, flex: 1 }}>
                <span className="t">{r.item.title} <span className="tagpill" style={{ marginLeft: 4 }}>{r.item.type}</span></span>
                <span className="s">{r.item.links[0]?.url || r.item.description || (r.item.folder_name ? `Folder: ${r.item.folder_name}` : '')}</span>
              </span>
              <span style={{ color: 'var(--ink-3)', flex: 'none' }}><Icon name="chevron" size={16} /></span>
            </button>
          ))}
        </div>
      )}
    </div>
  )
}

export function Card({ item, onOpen, onEdit, onDelete, onToggleFav, onAddLink, onCopy }: {
  item: Item; onOpen: (it: Item) => void; onEdit: (it: Item) => void; onDelete: (it: Item) => void;
  onToggleFav: (it: Item) => void; onAddLink: (it: Item) => void; onCopy: (it: Item) => void;
}) {
  const [open, setOpen] = useState(false)
  return (
    <article className="card">
      <div className="top">
        <button className="tile" style={{ background: tileBg(item.color) }} onClick={() => onOpen(item)} aria-label={`Open ${item.title}`}><Icon name={item.icon} size={22} /></button>
        <div style={{ minWidth: 0, flex: 1 }}>
          <div className="title">{item.title} {item.is_favorite && <span style={{ color: '#eab308' }}><Icon name="star" size={14} /></span>}</div>
          {item.description && <div className="desc">{item.description}</div>}
        </div>
        <button className="morebtn" onClick={() => setOpen(o => !o)} aria-label="More actions"><Icon name="more" size={18} /></button>
      </div>
      {item.links.length > 0 && (
        <div className="links">
          {item.links.map(l => (
            <a key={l.id} className="linkchip" href={l.url} target="_blank" rel="noreferrer">
              <Icon name={l.icon || 'external'} size={13} />
              <span style={{ maxWidth: 170, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{l.label || hostOf(l.url)}</span>
              {l.tags.length > 0 && <span className="ltag">{l.tags[0]}</span>}
            </a>
          ))}
        </div>
      )}
      {(item.tags.length > 0 || item.folder_name) && (
        <div className="tagrow">
          {item.tags.map(t => <span key={t} className="tagpill">#{t}</span>)}
          {item.folder_name && <span className="foldtag"><Icon name="folder" size={12} /> {item.folder_name}</span>}
        </div>
      )}
      {open && (
        <div className="menu">
          <button onClick={() => { onOpen(item); setOpen(false) }}><Icon name="external" size={16} /> Open</button>
          <button onClick={() => { onCopy(item); setOpen(false) }}><Icon name="copy" size={16} /> Copy link</button>
          <button onClick={() => { onToggleFav(item); setOpen(false) }}><Icon name="star" size={16} /> {item.is_favorite ? 'Unfavorite' : 'Favorite'}</button>
          <button onClick={() => { onAddLink(item); setOpen(false) }}><Icon name="plus" size={16} /> Add link</button>
          <button onClick={() => { onEdit(item); setOpen(false) }}><Icon name="edit" size={16} /> Edit</button>
          <button className="danger" onClick={() => { onDelete(item); setOpen(false) }}><Icon name="trash" size={16} /> Delete</button>
        </div>
      )}
    </article>
  )
}

export function IconPicker({ value, onChange }: { value: string; onChange: (s: string) => void }) {
  const [q, setQ] = useState('')
  const list = useMemo(() => ICON_NAMES.filter(n => n.includes(q.toLowerCase())).slice(0, 60), [q])
  return (
    <div className="field">
      <label>Icon</label>
      <div className="suggest" style={{ marginBottom: 8 }}>
        <input className="inp" placeholder="Search icons…" value={q} onChange={e => setQ(e.target.value)} />
      </div>
      <div className="iconpick">
        {list.map(n => <button key={n} type="button" className={n === value ? 'on' : ''} onClick={() => onChange(n)} aria-label={n}><Icon name={n} size={18} /></button>)}
      </div>
      <div className="hint">Selected: {value}</div>
    </div>
  )
}

export function SuggestInput({ value, onChange, kind, placeholder, multi }: {
  value: string; onChange: (s: string) => void; kind: string; placeholder?: string; multi?: boolean
}) {
  const [opts, setOpts] = useState<string[]>([])
  const [open, setOpen] = useState(false)
  useEffect(() => {
    let live = true
    api.suggest(kind, value).then(r => { if (live) setOpts(r.suggestions.filter(s => s !== value)) }).catch(() => {})
    return () => { live = false }
  }, [value, kind])
  // for multi, value is comma-separated; suggest against last token
  const last = multi ? (value.split(',').pop() || '') : value
  useEffect(() => { setOpen(opts.length > 0) }, [opts])
  return (
    <div className="suggest">
      <input className="inp" value={value} placeholder={placeholder} onChange={e => onChange(e.target.value)} onFocus={() => setOpen(true)} onBlur={() => setTimeout(() => setOpen(false), 140)} />
      {open && opts.length > 0 && (
        <div className="suggestlist">
          {opts.map(o => (
            <button key={o} type="button" onMouseDown={e => { e.preventDefault(); if (multi) { const parts = value.split(','); parts[parts.length - 1] = o; onChange(parts.join(',')); } else onChange(o); setOpen(false) }}>{o}</button>
          ))}
        </div>
      )}
    </div>
  )
}

export function AddWizard({ folders, tags, onClose, onCreated, initialUrl, existingItem }: {
  folders: Folder[]; tags: string[]; onClose: () => void; onCreated: (it: Item) => void; initialUrl?: string; existingItem?: Item | null
}) {
  const [step, setStep] = useState(0)
  const [url, setUrl] = useState(initialUrl || '')
  const [title, setTitle] = useState(existingItem?.title || '')
  const [icon, setIcon] = useState(existingItem?.icon || 'globe')
  const [color, setColor] = useState(existingItem?.color || '#0a0a0a')
  const [desc, setDesc] = useState(existingItem?.description || '')
  const [folder, setFolder] = useState(existingItem?.folder_name || '')
  const [tagStr, setTagStr] = useState((existingItem?.tags || []).join(', '))
  const [linkLabel, setLinkLabel] = useState('')
  const [linkIcon, setLinkIcon] = useState('external')
  const [linkTags, setLinkTags] = useState('')
  const [busy, setBusy] = useState(false)
  const [err, setErr] = useState('')
  const urlRef = useRef<HTMLInputElement>(null)
  useEffect(() => { urlRef.current?.focus() }, [])
  const type = detectType(url || 'https://x')
  const parseTags = (s: string) => s.split(',').map(x => x.trim()).filter(Boolean)
  const doCreate = async (full: boolean) => {
    setBusy(true); setErr('')
    try {
      const body: any = {
        url: url.trim(), title: title.trim() || hostOf(url.trim()), icon, color,
        description: full ? (desc || undefined) : undefined,
        folder_name: full && folder ? folder : undefined,
        tags: full ? parseTags(tagStr) : undefined,
        link_label: linkLabel || undefined, link_icon: linkIcon || undefined,
        link_tags: linkTags ? parseTags(linkTags) : undefined,
      }
      const r = await api.quick(body)
      onCreated(r.item)
    } catch (e: any) { setErr(e.message || 'Could not save') } finally { setBusy(false) }
  }
  const guessIconLocal = (u: string) => {
    const t = u.toLowerCase()
    if (/(plex|jellyfin|sonarr|radarr|jellyseerr)/.test(t)) return 'play'
    if (/github/.test(t)) return 'github'
    if (/youtube/.test(t)) return 'youtube'
    if (/grafana|prometheus|uptime/.test(t)) return 'activity'
    if (/tailscale|vault|authentik|zitadel/.test(t)) return 'shield'
    if (/nextcloud/.test(t)) return 'cloud'
    if (/immich|photos/.test(t)) return 'image'
    if (/spotify|music/.test(t)) return 'music'
    if (/ollama|openai|claude/.test(t)) return 'cpu'
    return icon
  }
  const next1 = () => {
    setErr('')
    const u = url.trim()
    if (!u) { setErr('Paste a link first'); return }
    // allow bare host
    let norm = u
    if (!/^https?:\/\//i.test(norm)) norm = 'https://' + norm
    try { new URL(norm) } catch { setErr('That does not look like a link'); return }
    setUrl(norm)
    if (!title.trim()) setTitle(hostOf(norm))
    if (icon === 'globe') setIcon(guessIconLocal(norm))
    setStep(1)
  }
  return (
    <div className="overlay" onClick={onClose} role="dialog" aria-modal="true" aria-label="Add link">
      <div className="sheet" onClick={e => e.stopPropagation()}>
        <div className="sheethead">
          <div style={{ flex: 1 }}>
            <h2>{existingItem ? 'Edit' : 'Add a link'}</h2>
            <div style={{ color: 'var(--ink-2)', fontSize: 13, marginTop: 2 }}>{['Paste the link', 'Name it & pick an icon', 'Folder, tags & details (optional)'][step]}</div>
          </div>
          <button className="iconbtn" onClick={onClose} aria-label="Close"><Icon name="x" size={20} /></button>
        </div>
        <div className="steps">{[0,1,2].map(i => <span key={i} className={`stepdot ${i <= step ? 'on' : ''}`} />)}</div>
        <div className="sheetbody">
          {err && <div style={{ background: 'var(--bg-soft)', border: '1px solid var(--line)', borderRadius: 10, padding: '10px 12px', fontSize: 13.5, marginBottom: 12 }}>{err}</div>}
          {step === 0 && (
            <div className="field">
              <label>Link</label>
              <input ref={urlRef} className="inp" value={url} onChange={e => setUrl(e.target.value)} placeholder="https://plex.example.com  or  tailscale ip…" onKeyDown={e => e.key === 'Enter' && next1()} inputMode="url" autoCapitalize="off" autoCorrect="off" spellCheck={false} />
              <div className="hint">Tip: one URL is enough to create. You can add more later (VPN, direct IP, public).</div>
              <div style={{ marginTop: 10, display: 'flex', gap: 8 }}>
                <span className="tagpill">Auto-type: {type === 'app' ? 'App (home / single path)' : 'Link (has endpoints)'}</span>
              </div>
            </div>
          )}
          {step === 1 && (
            <>
              <div className="field">
                <label>Title</label>
                <SuggestInput value={title} onChange={setTitle} kind="title" placeholder="e.g. Plex, Grafana, Docs" />
                <div className="hint">Only the title is required once you have a link.</div>
              </div>
              <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 10 }}>
                <div className="field">
                  <label>Link label</label>
                  <input className="inp" value={linkLabel} onChange={e => setLinkLabel(e.target.value)} placeholder="Home, VPN, Public…" />
                </div>
                <div className="field">
                  <label>Connection tags</label>
                  <SuggestInput value={linkTags} onChange={setLinkTags} kind="tag" multi placeholder="tailscale, lan, public" />
                </div>
              </div>
              <IconPicker value={icon} onChange={setIcon} />
              <div className="field">
                <label>Link icon</label>
                <SuggestInput value={linkIcon} onChange={setLinkIcon} kind="tag" placeholder="external" />
              </div>
            </>
          )}
          {step === 2 && (
            <>
              <div className="field">
                <label>Description <span style={{ fontWeight: 400, color: 'var(--ink-3)' }}>(optional)</span></label>
                <textarea className="inp" value={desc} onChange={e => setDesc(e.target.value)} placeholder="What is this for?" />
              </div>
              <div className="field">
                <label>Folder <span style={{ fontWeight: 400, color: 'var(--ink-3)' }}>(optional — defaults to Home)</span></label>
                <SuggestInput value={folder} onChange={setFolder} kind="folder" placeholder="Home, Media, Infra…" />
                <div className="hint">Type to search existing folders, or type a new name to create it.</div>
              </div>
              <div className="field">
                <label>Tags <span style={{ fontWeight: 400, color: 'var(--ink-3)' }}>(optional, comma separated)</span></label>
                <SuggestInput value={tagStr} onChange={setTagStr} kind="tag" multi placeholder="media, infra, urgent" />
              </div>
              <div className="field">
                <label>Color</label>
                <div className="swatches">
                  {COLOR_SWATCHES.map(c => <button key={c.value} type="button" className={color === c.value ? 'on' : ''} style={{ background: c.value }} onClick={() => setColor(c.value)} aria-label={c.name} />)}
                </div>
              </div>
            </>
          )}
        </div>
        <div className="sheetfoot">
          {step > 0 && <button className="pillbtn secondary" onClick={() => setStep(s => s - 1)}>Back</button>}
          {step === 0 && <button className="pillbtn" onClick={next1} disabled={busy}>Continue</button>}
          {step === 1 && <button className="pillbtn" onClick={() => setStep(2)} disabled={busy}>Continue → details</button>}
          {step === 2 && <button className="pillbtn" onClick={() => doCreate(true)} disabled={busy}>{busy ? 'Saving…' : 'Create'}</button>}
          {step === 1 && <button className="pillbtn" onClick={() => doCreate(false)} disabled={busy} style={{ flex: 1.4 }}>Create now</button>}
        </div>
        {step === 0 && <div style={{ textAlign: 'center', paddingBottom: 18, fontSize: 12.5, color: 'var(--ink-3)' }}>Press Enter or tap Continue</div>}
      </div>
    </div>
  )
}

export function EditSheet({ item, folders, onClose, onSaved, onDeleted }: {
  item: Item; folders: Folder[]; onClose: () => void; onSaved: (it: Item) => void; onDeleted: (id: string) => void
}) {
  const [title, setTitle] = useState(item.title)
  const [desc, setDesc] = useState(item.description || '')
  const [icon, setIcon] = useState(item.icon)
  const [color, setColor] = useState(item.color)
  const [folder, setFolder] = useState(item.folder_name || '')
  const [tagStr, setTagStr] = useState(item.tags.join(', '))
  const [links, setLinks] = useState(item.links)
  const [newUrl, setNewUrl] = useState(''); const [newLabel, setNewLabel] = useState(''); const [newTags, setNewTags] = useState('')
  const [busy, setBusy] = useState(false)
  const parse = (s: string) => s.split(',').map(x => x.trim()).filter(Boolean)
  const save = async () => {
    setBusy(true)
    try {
      const r = await api.update(item.id, { title, description: desc || null, icon, color, folder_name: folder || undefined, tags: parse(tagStr), type: item.type })
      onSaved(r.item)
    } finally { setBusy(false) }
  }
  const addLink = async () => {
    if (!newUrl.trim()) return
    const r = await api.addLink(item.id, { url: newUrl, label: newLabel || undefined, tags: parse(newTags) })
    setLinks(r.item.links); setNewUrl(''); setNewLabel(''); setNewTags('')
  }
  return (
    <div className="overlay" onClick={onClose}>
      <div className="sheet" onClick={e => e.stopPropagation()}>
        <div className="sheethead"><div style={{ flex: 1 }}><h2>Edit</h2><div style={{ color: 'var(--ink-2)', fontSize: 13 }}>{item.title}</div></div>
          <button className="iconbtn" onClick={onClose}><Icon name="x" size={20} /></button></div>
        <div className="sheetbody">
          <div className="field"><label>Title</label><input className="inp" value={title} onChange={e => setTitle(e.target.value)} /></div>
          <div className="field"><label>Description</label><textarea className="inp" value={desc} onChange={e => setDesc(e.target.value)} /></div>
          <IconPicker value={icon} onChange={setIcon} />
          <div className="field"><label>Folder</label><SuggestInput value={folder} onChange={setFolder} kind="folder" /></div>
          <div className="field"><label>Tags</label><SuggestInput value={tagStr} onChange={setTagStr} kind="tag" multi /></div>
          <div className="field"><label>Color</label><div className="swatches">{COLOR_SWATCHES.map(c => <button key={c.value} type="button" className={color === c.value ? 'on' : ''} style={{ background: c.value }} onClick={() => setColor(c.value)} />)}</div></div>
          <div className="field"><label>Links ({links.length})</label>
            {links.map(l => (
              <div key={l.id} style={{ display: 'flex', gap: 8, alignItems: 'center', padding: '8px 0', borderTop: '1px solid var(--line)' }}>
                <span style={{ minWidth: 0, flex: 1 }}><b>{l.label || hostOf(l.url)}</b><div style={{ fontSize: 12, color: 'var(--ink-2)', overflow: 'hidden', textOverflow: 'ellipsis' }}>{l.url}</div>{l.tags.length > 0 && <span className="tagpill">{l.tags.join(', ')}</span>}</span>
                <button className="iconbtn" onClick={async () => { const r = await api.removeLink(item.id, l.id); setLinks(r.item.links) }} aria-label="Remove link"><Icon name="trash" size={16} /></button>
              </div>
            ))}
            <div style={{ display: 'grid', gap: 8, marginTop: 10 }}>
              <input className="inp" value={newUrl} onChange={e => setNewUrl(e.target.value)} placeholder="Add another URL (VPN / IP / public)…" />
              <div style={{ display: 'flex', gap: 8 }}>
                <input className="inp" style={{ flex: 1 }} value={newLabel} onChange={e => setNewLabel(e.target.value)} placeholder="Label" />
                <input className="inp" style={{ flex: 1 }} value={newTags} onChange={e => setNewTags(e.target.value)} placeholder="tags: tailscale" />
                <button className="pillbtn secondary" onClick={addLink}><Icon name="plus" size={16} /> Add</button>
              </div>
            </div>
          </div>
        </div>
        <div className="sheetfoot">
          <button className="pillbtn ghost" style={{ color: '#dc2626', borderColor: '#fca5a5' }} onClick={async () => { if (confirm('Delete this item?')) { await api.remove(item.id); onDeleted(item.id) } }}>Delete</button>
          <button className="pillbtn" onClick={save} disabled={busy}>{busy ? 'Saving…' : 'Save'}</button>
        </div>
      </div>
    </div>
  )
}
