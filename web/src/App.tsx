import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { api, type Item, type Folder, type User } from './api'
import { Icon } from './icons'
import { SearchBar, Card, AddWizard, EditSheet, tileBg } from './components'

function useTheme() {
  const [theme, setTheme] = useState<'light'|'dark'>(() => {
    const saved = localStorage.getItem('theme')
    if (saved === 'light' || saved === 'dark') return saved
    return window.matchMedia?.('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'
  })
  useEffect(() => { document.documentElement.dataset.theme = theme; localStorage.setItem('theme', theme) }, [theme])
  return [theme, setTheme] as const
}

export default function App() {
  const [theme, setTheme] = useTheme()
  const [user, setUser] = useState<User | null>(null)
  const [authLoading, setAuthLoading] = useState(true)
  const [items, setItems] = useState<Item[]>([])
  const [folders, setFolders] = useState<Folder[]>([])
  const [q, setQ] = useState('')
  const [results, setResults] = useState<{score:number; item: Item}[]>([])
  const [searching, setSearching] = useState(false)
  const [filter, setFilter] = useState<{ type?: string; folder?: string; fav?: boolean }>({})
  const [showAdd, setShowAdd] = useState(false)
  const [addUrl, setAddUrl] = useState('')
  const [editItem, setEditItem] = useState<Item | null>(null)
  const [toast, setToast] = useState('')
  const [err, setErr] = useState('')
  const [userMenu, setUserMenu] = useState(false)
  const [allUsers, setAllUsers] = useState<any[]>([])
  const inputRef = useRef<HTMLInputElement>(null)
  useEffect(() => {
    if (userMenu && user?.can_impersonate) { api.users().then(r => setAllUsers(r.users)).catch(() => {}) }
  }, [userMenu, user?.can_impersonate])

  const toast2 = (m: string) => { setToast(m); setTimeout(() => setToast(''), 2200) }

  const load = useCallback(async () => {
    try {
      const [it, fo] = await Promise.all([api.items(), api.folders()])
      setItems(it.items); setFolders(fo.folders)
    } catch (e: any) { if (e.status !== 401) setErr(e.message) }
  }, [])

  useEffect(() => {
    (async () => {
      try { const m = await api.me(); setUser(m.user); await load() }
      catch (e: any) { if (e.status !== 401) setErr(e.message) }
      finally { setAuthLoading(false) }
    })()
  }, [load])

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') { e.preventDefault(); inputRef.current?.focus(); inputRef.current?.select() }
      if (e.key === '/' && document.activeElement?.tagName !== 'INPUT' && document.activeElement?.tagName !== 'TEXTAREA') { e.preventDefault(); inputRef.current?.focus() }
      if (e.key === 'Escape') { setShowAdd(false); setEditItem(null) }
    }
    window.addEventListener('keydown', onKey); return () => window.removeEventListener('keydown', onKey)
  }, [])

  // debounced search
  useEffect(() => {
    if (!q.trim()) { setResults([]); setSearching(false); return }
    setSearching(true)
    const t = setTimeout(() => {
      api.search(q).then(r => setResults(r.items)).catch(() => setResults([])).finally(() => setSearching(false))
    }, 180)
    return () => clearTimeout(t)
  }, [q])

  const filtered = useMemo(() => {
    let list = items
    if (filter.fav) list = list.filter(i => i.is_favorite)
    if (filter.type) list = list.filter(i => i.type === filter.type)
    if (filter.folder) list = list.filter(i => i.folder_id === filter.folder)
    if (q.trim() && results.length === 0 && !searching) {
      // client-side fallback: show nothing (server already fuzzy); keep list as-is? Better hide grid while typing.
      return [] as Item[]
    }
    if (q.trim() && results.length) return results.map(r => r.item)
    return list
  }, [items, filter, q, results, searching])

  const groups = useMemo(() => {
    const map = new Map<string, { name: string; id: string | null; items: Item[] }>()
    for (const it of filtered) {
      const key = it.folder_id || '__default__'
      if (!map.has(key)) map.set(key, { name: it.folder_name || 'Home', id: it.folder_id, items: [] })
      map.get(key)!.items.push(it)
    }
    return Array.from(map.values())
  }, [filtered])

  const openItem = (it: Item) => {
    const url = it.links[0]?.url
    if (!url) { setEditItem(it); return }
    window.open(url, '_blank', 'noopener')
  }
  const copyItem = async (it: Item) => {
    const url = it.links[0]?.url
    if (url) { await navigator.clipboard.writeText(url); toast2('Link copied') }
  }
  const toggleFav = async (it: Item) => {
    const r = await api.update(it.id, { is_favorite: !it.is_favorite })
    setItems(prev => prev.map(x => x.id === it.id ? r.item : x))
  }
  const doDelete = async (it: Item) => {
    if (!confirm(`Delete “${it.title}”?`)) return
    await api.remove(it.id); setItems(prev => prev.filter(x => x.id !== it.id)); toast2('Deleted')
  }

  if (authLoading) return <div className="loginwrap"><div style={{ color: 'var(--ink-2)', fontSize: 15 }}>Loading…</div></div>

  if (!user) {
    return (
      <div className="loginwrap">
        <div className="logincard">
          <div className="wordmark" style={{ justifyContent: 'center', fontSize: 26 }}><span className="dot">H</span> Home</div>
          <h1>Your homelab, searchable.</h1>
          <p>Apps, links and services in one calm place. Sign in with your identity provider (Zitadel / OIDC).</p>
          {err && <div style={{ fontSize: 13, marginBottom: 12, color: '#b91c1c' }}>{err}</div>}
          <a className="pillbtn" href="/auth/login" style={{ display: 'flex', justifyContent: 'center', padding: 15, fontSize: 15 }}>Sign in</a>
          <div style={{ marginTop: 18, fontSize: 12.5, color: 'var(--ink-3)', textAlign: 'left', lineHeight: 1.6 }}>
            <b>MCP / Cursor:</b> point your client at <code>/mcp</code> — it will discover auth automatically. API: <code>/api</code> · OAuth bridge: <code>/oauth/*</code>
          </div>
          <button className="iconbtn" style={{ margin: '14px auto 0' }} onClick={() => setTheme(t => t === 'dark' ? 'light' : 'dark')} aria-label="Toggle theme"><Icon name={theme === 'dark' ? 'sun' : 'moon'} size={18} /></button>
        </div>
      </div>
    )
  }

  return (
    <div>
      <header className="topbar">
        <div className="wordmark"><span className="dot">H</span> Home</div>
        <div className="spacer" />
        <button className="iconbtn" onClick={() => setTheme(t => t === 'dark' ? 'light' : 'dark')} aria-label="Theme"><Icon name={theme === 'dark' ? 'sun' : 'moon'} size={19} /></button>
        <button className="pillbtn hide-m" onClick={() => { setAddUrl(''); setShowAdd(true) }}><Icon name="plus" size={16} /> Add</button>
        <div style={{ position: 'relative' }}>
          <button className="iconbtn" style={{ overflow: 'hidden', borderRadius: 99, width: 38 }} onClick={() => setUserMenu(o => !o)} aria-label="Account">
            {user.avatar_url ? <img src={user.avatar_url} alt="" style={{ width: 38, height: 38, objectFit: 'cover' }} /> : <Icon name="user" size={19} />}
          </button>
          {userMenu && (
            <div className="menu" style={{ top: 46 }}>
              <div style={{ padding: '8px 10px', fontSize: 13 }}><b>{user.display_name || user.email}</b><div style={{ color: 'var(--ink-3)', fontSize: 12 }}>{user.email}</div>{user.is_admin && <span className="tagpill">admin</span>}</div>
              <button onClick={() => { setTheme(t => t === 'dark' ? 'light' : 'dark') }}><Icon name={theme === 'dark' ? 'sun' : 'moon'} size={16} /> {theme === 'dark' ? 'Light mode' : 'Dark mode'}</button>
              {user.can_impersonate && allUsers.length > 1 && (
                <>
                  <div style={{ padding: '8px 10px 4px', fontSize: 11, color: 'var(--ink-3)', fontWeight: 700, textTransform: 'uppercase', letterSpacing: '.06em' }}>Impersonate</div>
                  {allUsers.filter(u => u.email !== user.email).slice(0, 6).map(u => (
                    <button key={u.id} onClick={() => { localStorage.setItem('imp_email', u.email); window.location.reload() }}><Icon name="eye" size={16} /> {u.email}</button>
                  ))}
                </>
              )}
              <button onClick={() => { window.location.href = '/auth/logout' }}><Icon name="logout" size={16} /> Sign out</button>
            </div>
          )}
        </div>
      </header>

      <main className="wrap">
        <div className="hero">
          <h1>{user.display_name ? `${user.display_name.split(' ')[0]}, ` : ''}what do you need?</h1>
          <p>Type to search — typos are fine. Enter opens the best match.</p>
          <SearchBar q={q} setQ={setQ} results={results} searching={searching} onPick={openItem} inputRef={inputRef} />
          {user.impersonating && (
            <div className="impbanner"><Icon name="eye" size={16} /><span>Impersonating <b>{user.impersonating}</b> (admin view)</span><button className="pillbtn secondary" style={{ marginLeft: 8, padding: '5px 12px' }} onClick={() => { localStorage.removeItem('imp_email'); window.location.reload() }}>Exit</button></div>
          )}
        </div>

        <div className="filters" role="tablist" aria-label="Filters">
          <button className={`chip ${!filter.type && !filter.fav && !filter.folder ? 'active' : ''}`} onClick={() => setFilter({})}>All</button>
          <button className={`chip ${filter.fav ? 'active' : ''}`} onClick={() => setFilter(f => ({ ...f, fav: !f.fav }))}><Icon name="star" size={14} /> Favorites</button>
          <button className={`chip ${filter.type === 'app' ? 'active' : ''}`} onClick={() => setFilter(f => ({ ...f, type: f.type === 'app' ? undefined : 'app' }))}><Icon name="app" size={14} /> Apps</button>
          <button className={`chip ${filter.type === 'link' ? 'active' : ''}`} onClick={() => setFilter(f => ({ ...f, type: f.type === 'link' ? undefined : 'link' }))}><Icon name="link" size={14} /> Links</button>
          {folders.map(f => (
            <button key={f.id} className={`chip ${filter.folder === f.id ? 'active' : ''}`} onClick={() => setFilter(prev => ({ ...prev, folder: prev.folder === f.id ? undefined : f.id }))}><Icon name="folder" size={14} /> {f.name}</button>
          ))}
        </div>

        {err && <div style={{ marginTop: 16, fontSize: 13, color: '#b91c1c' }}>{err}</div>}

        {filtered.length === 0 ? (
          <div className="empty">
            <span className="tile" style={{ width: 64, height: 64, borderRadius: 20, background: 'var(--surface-2)', color: 'var(--ink-2)', display: 'inline-grid', placeItems: 'center' }}><Icon name="search" size={28} /></span>
            <h3>{q ? 'Nothing matched' : 'Nothing here yet'}</h3>
            <p>{q ? 'Check spelling, or add this one — it takes two fields.' : 'Paste a link and you are done. Title pre-fills from the hostname; everything else is optional.'}</p>
            <button className="pillbtn" onClick={() => { setAddUrl(q.trim().startsWith('http') ? q.trim() : ''); setShowAdd(true) }}><Icon name="plus" size={16} /> Add a link</button>
          </div>
        ) : (
          groups.map(g => (
            <section key={g.id || g.name} className="section">
              <div className="sectionhead">
                <h2>{g.name}</h2><span className="count">{g.items.length} item{g.items.length > 1 ? 's' : ''}</span>
              </div>
              <div className="grid">
                {g.items.map(it => <Card key={it.id} item={it} onOpen={openItem} onEdit={setEditItem} onDelete={doDelete} onToggleFav={toggleFav} onAddLink={async (it) => { setAddUrl(''); setEditItem(it) }} onCopy={copyItem} />)}
              </div>
            </section>
          ))
        )}
      </main>

      <button className="fab" onClick={() => { setAddUrl(''); setShowAdd(true) }}><Icon name="plus" size={18} /> Add</button>

      {showAdd && <AddWizard folders={folders} tags={[]} initialUrl={addUrl} onClose={() => setShowAdd(false)} onCreated={(it) => { setItems(p => [it, ...p]); setShowAdd(false); toast2('Added “' + it.title + '”') }} />}
      {editItem && <EditSheet item={editItem} folders={folders} onClose={() => { setEditItem(null); load() }} onSaved={(it) => { setItems(p => p.map(x => x.id === it.id ? it : x)); setEditItem(null); toast2('Saved') }} onDeleted={() => { setItems(p => p.filter(x => x.id !== editItem.id)); setEditItem(null); toast2('Deleted') }} />}
      {toast && <div className="toast">{toast}</div>}
    </div>
  )
}
