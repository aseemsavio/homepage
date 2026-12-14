import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { api, hostOf, type Item, type ItemLink, type RecentGroups, type User } from './api'
import { Icon } from './icons'
import { Palette, AddWizard, EditSheet } from './components'
import { Library } from './Library'
import { Admin } from './Admin'

function useTheme() {
  const [theme, setTheme] = useState<'light' | 'dark'>(() => {
    const saved = localStorage.getItem('theme')
    if (saved === 'light' || saved === 'dark') return saved
    return 'dark'
  })
  useEffect(() => {
    document.documentElement.dataset.theme = theme
    localStorage.setItem('theme', theme)
  }, [theme])
  return [theme, setTheme] as const
}

function useRoute() {
  const [path, setPath] = useState(() => window.location.pathname)
  useEffect(() => {
    const onPop = () => setPath(window.location.pathname)
    window.addEventListener('popstate', onPop)
    return () => window.removeEventListener('popstate', onPop)
  }, [])
  const go = useCallback((to: string) => {
    if (to !== window.location.pathname) window.history.pushState({}, '', to)
    setPath(to)
  }, [])
  return { path, go }
}

export default function App() {
  const [theme, setTheme] = useTheme()
  const { path, go } = useRoute()
  const [user, setUser] = useState<User | null>(null)
  const [authLoading, setAuthLoading] = useState(true)
  const [items, setItems] = useState<Item[]>([])
  const [itemsLoaded, setItemsLoaded] = useState(false)
  const [recent, setRecent] = useState<RecentGroups>({ frequent: [], recent: [], count: 0 })
  const [err, setErr] = useState('')
  const [addOpen, setAddOpen] = useState(false)
  const [addUrl, setAddUrl] = useState('')
  const [editItem, setEditItem] = useState<Item | null>(null)
  const [toast, setToast] = useState('')
  const [toastOut, setToastOut] = useState(false)
  const [menu, setMenu] = useState(false)
  const [paletteActive, setPaletteActive] = useState(false)
  const [version, setVersion] = useState('')
  const inputRef = useRef<HTMLInputElement>(null)
  const toastTimer = useRef<number | undefined>(undefined)

  const flash = (m: string) => {
    setToast(m); setToastOut(false)
    window.clearTimeout(toastTimer.current)
    toastTimer.current = window.setTimeout(() => {
      setToastOut(true)
      toastTimer.current = window.setTimeout(() => { setToast(''); setToastOut(false) }, 220)
    }, 2100)
  }

  const loadItems = useCallback(async () => {
    try {
      const it = await api.items()
      setItems(it.items)
    } catch (e: any) {
      if (e.status !== 401) setErr(e.message)
    } finally {
      setItemsLoaded(true)
    }
  }, [])

  const loadRecent = useCallback(async () => {
    try {
      const rec = await api.recent()
      setRecent(rec)
    } catch (e: any) {
      if (e.status !== 401) setErr(e.message)
    }
  }, [])

  const load = useCallback(async () => {
    await Promise.all([loadItems(), loadRecent()])
  }, [loadItems, loadRecent])

  useEffect(() => {
    (async () => {
      let signedIn = false
      try {
        const m = await api.me()
        setUser(m.user)
        if (!m.user.impersonating) localStorage.removeItem('imp_email')
        signedIn = true
        await loadRecent()
      } catch (e: any) {
        if (e.status !== 401) setErr(e.message)
      } finally { setAuthLoading(false) }
      // The palette searches server-side and only needs recents, so the whole
      // library payload no longer blocks the first paint.
      if (signedIn) loadItems()
    })()
  }, [loadRecent, loadItems])

  useEffect(() => {
    document.title = path.startsWith('/admin') ? 'Users' : path.startsWith('/library') ? 'Library' : 'linq'
  }, [path])

  useEffect(() => {
    if (!user) return
    let live = true
    api.version().then(r => { if (live) setVersion(r.version) }).catch(() => {})
    return () => { live = false }
  }, [user])

  useEffect(() => {
    if (user && path.startsWith('/admin') && !user.can_impersonate) go('/')
  }, [user, path, go])

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const el = document.activeElement
      const typing = el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault()
        if (user) { go('/'); setTimeout(() => inputRef.current?.focus(), 30) }
      }
      if (e.key === '/' && !typing && user) {
        e.preventDefault(); go('/'); setTimeout(() => inputRef.current?.focus(), 30)
      }
      if (e.key === 'Escape') { setAddOpen(false); setEditItem(null); setMenu(false) }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [user, go])

  const remember = (item: Item, link: ItemLink) => {
    api.recordRecent(item.id, link.id)
      .then(() => api.recent())
      .then(r => setRecent(r))
      .catch(() => {})
  }

  const openItem = (it: Item, link?: ItemLink) => {
    const chosen = link || it.links[0]
    if (!chosen) { setEditItem(it); return }
    window.open(chosen.url, '_blank', 'noopener')
    remember(it, chosen)
  }

  const recordLink = (it: Item, link: ItemLink) => { remember(it, link) }

  const copyItem = (it: Item) => {
    const url = it.links[0]?.url
    if (!url) return
    let done = false
    const ok = () => { if (!done) { done = true; flash('Copied') } }
    const fail = () => { if (!done) { done = true; flash('Copy failed') } }
    // Synchronous path keeps the user gesture and always gives feedback
    try {
      const ta = document.createElement('textarea')
      ta.value = url
      ta.setAttribute('readonly', '')
      ta.style.position = 'fixed'
      ta.style.top = '-1000px'
      ta.style.opacity = '0'
      document.body.appendChild(ta)
      ta.select()
      const copied = document.execCommand('copy')
      ta.remove()
      if (copied) { ok(); return }
    } catch { /* fall through */ }
    if (navigator.clipboard?.writeText) {
      navigator.clipboard.writeText(url).then(ok).catch(fail)
      window.setTimeout(fail, 900)
    } else {
      fail()
    }
  }

  const toggleFav = async (it: Item) => {
    setItems(prev => prev.map(x => x.id === it.id ? { ...x, is_favorite: !x.is_favorite } : x))
    try {
      const r = await api.update(it.id, { is_favorite: !it.is_favorite })
      setItems(prev => prev.map(x => x.id === it.id ? r.item : x))
    } catch { load() }
  }

  const doDelete = (it: Item) => {
    api.remove(it.id)
      .then(() => { setItems(prev => prev.filter(x => x.id !== it.id)); flash('Deleted') })
      .catch(load)
  }

  const impersonate = (email: string) => {
    localStorage.setItem('imp_email', email)
    window.location.href = '/'
  }
  const exitImpersonate = () => {
    localStorage.removeItem('imp_email')
    window.location.reload()
  }

  if (authLoading) return <div className="loading">Loading</div>

  if (!user) {
    return (
      <main className="signin">
        <div className="signin-inner">
          <span className="signin-mark"><Icon name="home" size={24} /></span>
          <a className="btn primary" href="/auth/login">Sign in with SSO</a>
          {err && <div className="error-line">{err}</div>}
        </div>
        <div className="signin-foot">
          <button className="iconbtn" onClick={() => setTheme(t => t === 'dark' ? 'light' : 'dark')} aria-label="Theme">
            <Icon name={theme === 'dark' ? 'sun' : 'moon'} size={17} />
          </button>
        </div>
      </main>
    )
  }

  const onLibrary = path.startsWith('/library')
  const onAdmin = path.startsWith('/admin')

  return (
    <div>
      <header className="topbar">
        <a
          className="brand"
          href="/"
          onClick={e => { e.preventDefault(); go('/') }}
          aria-label="linq"
        >
          <span className="brand-dot"><Icon name="home" size={14} /></span>
          <span className="lbl">linq</span>
        </a>
        <div className="spacer" />
        <button
          className={`iconbtn ${onLibrary ? 'on' : ''}`}
          onClick={() => go(onLibrary ? '/' : '/library')}
          aria-label="Library"
          title="Library"
        >
          <Icon name="grid" size={18} />
        </button>
        <button className="iconbtn" onClick={() => setTheme(t => t === 'dark' ? 'light' : 'dark')} aria-label="Theme">
          <Icon name={theme === 'dark' ? 'sun' : 'moon'} size={18} />
        </button>
        {!onAdmin && (
          <button className="btn primary labeled" onClick={() => { setAddUrl(''); setAddOpen(true) }}>
            <Icon name="plus" size={15} />
            <span className="txt">Add</span>
          </button>
        )}
        <div style={{ position: 'relative' }}>
          <button className="iconbtn" onClick={() => setMenu(m => !m)} aria-label="Account">
            <Icon name="user" size={18} />
          </button>
          {menu && (
            <>
              <div className="menu-backdrop" onClick={() => setMenu(false)} />
              <div className="menu" style={{ top: 42, right: 0 }}>
                <div className="mhead">
                  <b>{user.display_name || user.email}</b>
                  <span>{user.email}</span>
                </div>
                {user.can_impersonate && (
                  <button onClick={() => { setMenu(false); go('/admin') }}>
                    <Icon name="users" size={15} /> Users
                  </button>
                )}
                <button onClick={() => { window.location.href = '/auth/logout' }}>
                  <Icon name="logout" size={15} /> Sign out
                </button>
                <a
                  className="menu-foot"
                  href="https://github.com/aseemsavio/linq"
                  target="_blank"
                  rel="noreferrer"
                  onClick={() => setMenu(false)}
                >
                  <Icon name="github" size={14} />
                  <span>{version ? `linq v${version}` : 'linq'}</span>
                  <Icon name="external" size={11} />
                </a>
              </div>
            </>
          )}
        </div>
      </header>

      {user.impersonating && (
        <div className="page" style={{ paddingBottom: 0 }}>
          <div className="impbanner">
            <Icon name="eye" size={15} />
            <span>{user.impersonating}</span>
            <button className="btn ghost" onClick={exitImpersonate}>Exit</button>
          </div>
        </div>
      )}

      {onAdmin && user.can_impersonate ? (
        <Admin user={user} onImpersonate={impersonate} />
      ) : onLibrary ? (
        <Library
          items={items}
          loading={!itemsLoaded}
          version={version}
          onOpen={openItem}
          onEdit={setEditItem}
          onDelete={doDelete}
          onToggleFav={toggleFav}
          onCopy={copyItem}
          onRecordLink={recordLink}
          onAdd={() => { setAddUrl(''); setAddOpen(true) }}
        />
      ) : (
        <Home
          items={items}
          recent={recent}
          inputRef={inputRef}
          onOpen={openItem}
          onAdd={(q) => { setAddUrl(q); setAddOpen(true) }}
          onPaletteChange={setPaletteActive}
        />
      )}

      {!paletteActive && !onAdmin && (
        <button className="fab" onClick={() => { setAddUrl(''); setAddOpen(true) }} aria-label="Add">
          <Icon name="plus" size={20} />
        </button>
      )}

      {addOpen && (
        <AddWizard
          initialUrl={addUrl}
          onToast={flash}
          onClose={() => setAddOpen(false)}
          onCreated={(it) => {
            setItems(p => [it, ...p])
            setAddOpen(false)
            flash('Added')
          }}
        />
      )}

      {editItem && (
        <EditSheet
          item={editItem}
          onToast={flash}
          onClose={() => setEditItem(null)}
          onSaved={(it) => {
            setItems(p => p.map(x => x.id === it.id ? it : x))
            setEditItem(null)
            flash('Saved')
          }}
          onDeleted={(id) => {
            setItems(p => p.filter(x => x.id !== id))
            setEditItem(null)
            flash('Deleted')
          }}
        />
      )}

      {toast && <div className={`toast ${toastOut ? 'out' : ''}`}><Icon name="check" size={14} />{toast}</div>}
    </div>
  )
}

function Home({ items, recent, inputRef, onOpen, onAdd, onPaletteChange }: {
  items: Item[]
  recent: RecentGroups
  inputRef: React.Ref<HTMLInputElement>
  onOpen: (it: Item, link?: ItemLink) => void
  onAdd: (q: string) => void
  onPaletteChange?: (active: boolean) => void
}) {
  const ref = useRef<HTMLDivElement>(null)
  const onMove = (e: React.PointerEvent) => {
    const el = ref.current
    if (!el) return
    const r = el.getBoundingClientRect()
    el.style.setProperty('--mx', `${e.clientX - r.left}px`)
    el.style.setProperty('--my', `${e.clientY - r.top}px`)
  }
  return (
    <main className="home" onPointerMove={onMove} ref={ref}>
      <div className="spotlight" />
      <Palette items={items} recent={recent} onOpenItem={onOpen} onAdd={onAdd} inputRef={inputRef} onActiveChange={onPaletteChange} />
    </main>
  )
}
