import { useCallback, useEffect, useRef, useState } from 'react'
import { api, type Folder, type Item, type ItemLink, type RecentGroups, type User } from './api'
import { Icon } from './icons'
import { AddWizard, EditSheet } from './components'
import { SearchStage } from './Search'
import { Library } from './Library'
import { Admin } from './Admin'
import { Settings } from './Settings'
import { ConnectExtension } from './ConnectExtension'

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
  const [loc, setLoc] = useState(() => ({ path: window.location.pathname, seq: 0 }))
  useEffect(() => {
    const onPop = () => setLoc(l => ({ ...l, path: window.location.pathname }))
    window.addEventListener('popstate', onPop)
    return () => window.removeEventListener('popstate', onPop)
  }, [])
  const go = useCallback((to: string) => {
    const current = window.location.pathname + window.location.search
    if (to !== current) window.history.pushState({}, '', to)
    const path = new URL(to, window.location.origin).pathname
    setLoc(l => ({ path, seq: l.seq + 1 }))
  }, [])
  return { path: loc.path, navSignal: loc.seq, go }
}

export default function App() {
  const [theme, setTheme] = useTheme()
  const { path, navSignal, go } = useRoute()
  const [user, setUser] = useState<User | null>(null)
  const [authLoading, setAuthLoading] = useState(true)
  const [items, setItems] = useState<Item[]>([])
  const [folders, setFolders] = useState<Folder[]>([])
  const [itemsLoaded, setItemsLoaded] = useState(false)
  const [recent, setRecent] = useState<RecentGroups>({ frequent: [], recent: [], count: 0 })
  const [err, setErr] = useState('')
  const [addOpen, setAddOpen] = useState(false)
  const [addUrl, setAddUrl] = useState('')
  const [editItem, setEditItem] = useState<Item | null>(null)
  const [toast, setToast] = useState('')
  const [toastOut, setToastOut] = useState(false)
  const [menu, setMenu] = useState(false)
  const [searchOpen, setSearchOpen] = useState(false)
  const [version, setVersion] = useState('')
  const inputRef = useRef<HTMLInputElement>(null)
  const toastTimer = useRef<number | undefined>(undefined)
  const readOnOpenRef = useRef(false)
  const readOnOpenQueue = useRef<Promise<void>>(Promise.resolve())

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

  const loadFolders = useCallback(async () => {
    try {
      const r = await api.folders()
      setFolders(r.folders)
    } catch (e: any) {
      if (e.status !== 401) setErr(e.message)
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

  const reloadAll = useCallback(async () => {
    await Promise.all([loadItems(), loadFolders(), loadRecent()])
  }, [loadItems, loadFolders, loadRecent])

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
      // Search and recents load independently, so the library payload never
      // blocks the first paint of the search stage.
      if (signedIn) { loadItems(); loadFolders() }
    })()
  }, [loadRecent, loadItems, loadFolders])

  useEffect(() => {
    document.title = path.startsWith('/extension/connect') ? 'Connect extension' : path.startsWith('/admin') ? 'Users' : path.startsWith('/settings') ? 'Settings' : path.startsWith('/library') ? 'Library' : 'linq'
  }, [path])

  useEffect(() => {
    readOnOpenRef.current = !!user?.settings?.mark_read_on_open
  }, [user?.settings?.mark_read_on_open])

  useEffect(() => {
    if (!user) return
    let live = true
    api.version().then(r => { if (live) setVersion(r.version) }).catch(() => {})
    return () => { live = false }
  }, [user])

  useEffect(() => {
    if (user && path.startsWith('/admin') && !user.is_admin) go('/')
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

  const markReadOnOpen = (it: Item) => {
    if (!user?.settings?.mark_read_on_open || !it.is_unread) return
    setItems(prev => prev.map(x => x.id === it.id ? { ...x, is_unread: false } : x))
    api.update(it.id, { is_unread: false })
      .then(r => setItems(prev => prev.map(x => x.id === it.id ? r.item : x)))
      .catch(() => { load() })
  }

  const openItem = (it: Item, link?: ItemLink) => {
    const chosen = link || it.links[0]
    if (!chosen) { setEditItem(it); return }
    window.open(chosen.url, '_blank', 'noopener')
    remember(it, chosen)
    markReadOnOpen(it)
  }

  const recordLink = (it: Item, link: ItemLink) => {
    remember(it, link)
    markReadOnOpen(it)
  }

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

  const toggleRead = async (it: Item) => {
    const next = !it.is_unread
    setItems(prev => prev.map(x => x.id === it.id ? { ...x, is_unread: next } : x))
    try {
      const r = await api.update(it.id, { is_unread: next })
      setItems(prev => prev.map(x => x.id === it.id ? r.item : x))
    } catch { load() }
  }

  const toggleArchive = async (it: Item) => {
    const next = !it.is_archived
    setItems(prev => prev.map(x => x.id === it.id ? { ...x, is_archived: next } : x))
    try {
      const r = await api.update(it.id, { is_archived: next })
      setItems(prev => prev.map(x => x.id === it.id ? r.item : x))
    } catch { load() }
  }

  const toggleReadingList = async (it: Item) => {
    const next = !it.is_reading_list
    setItems(prev => prev.map(x => x.id === it.id ? { ...x, is_reading_list: next } : x))
    try {
      const r = await api.update(it.id, { is_reading_list: next })
      setItems(prev => prev.map(x => x.id === it.id ? r.item : x))
    } catch { load() }
  }

  const toggleReadOnOpen = () => {
    const next = !readOnOpenRef.current
    readOnOpenRef.current = next
    setUser(u => u ? { ...u, settings: { mark_read_on_open: next } } : u)
    // Serialize writes so rapid toggles cannot land out of order.
    readOnOpenQueue.current = readOnOpenQueue.current.then(async () => {
      try {
        const r = await api.updateMe({ mark_read_on_open: next })
        if (readOnOpenRef.current === next) {
          readOnOpenRef.current = !!r.user.settings?.mark_read_on_open
          setUser(r.user)
        }
      } catch {
        if (readOnOpenRef.current === next) {
          readOnOpenRef.current = !next
          setUser(u => u ? { ...u, settings: { mark_read_on_open: !next } } : u)
        }
      }
    })
  }

  const moveItems = async (ids: string[], folderId: string | null) => {
    await api.moveItems(ids, folderId)
    await Promise.all([loadItems(), loadFolders()])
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
    const here = window.location.pathname + window.location.search
    const loginHref = here === '/' ? '/auth/login' : `/auth/login?return_to=${encodeURIComponent(here)}`
    return (
      <main className="signin">
        <div className="signin-inner">
          <span className="signin-mark"><Icon name="home" size={24} /></span>
          <a className="btn primary" href={loginHref}>Sign in with SSO</a>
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
  const onSettings = path.startsWith('/settings')
  const onConnect = path.startsWith('/extension/connect')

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
        {!onAdmin && !onSettings && !onConnect && (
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
                {user.is_admin && (
                  <button onClick={() => { setMenu(false); go('/admin') }}>
                    <Icon name="users" size={15} /> Users
                  </button>
                )}
                <button onClick={() => { setMenu(false); go('/settings') }}>
                  <Icon name="settings" size={15} /> Settings
                </button>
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

      {onConnect ? (
        <ConnectExtension />
      ) : onAdmin && user.is_admin ? (
        <Admin user={user} onImpersonate={impersonate} />
      ) : onSettings ? (
        <Settings
          markReadOnOpen={!!user.settings?.mark_read_on_open}
          onToggleReadOnOpen={toggleReadOnOpen}
          onLibraryChanged={reloadAll}
          onToast={flash}
        />
      ) : onLibrary ? (
        <Library
          items={items}
          folders={folders}
          onFoldersChange={setFolders}
          onMoveItems={moveItems}
          onToast={flash}
          loading={!itemsLoaded}
          version={version}
          onOpen={openItem}
          onEdit={setEditItem}
          onDelete={doDelete}
          onToggleFav={toggleFav}
          onToggleRead={toggleRead}
          onToggleArchive={toggleArchive}
          onToggleReadingList={toggleReadingList}
          onCopy={copyItem}
          onRecordLink={recordLink}
          onAdd={() => { setAddUrl(''); setAddOpen(true) }}
        />
      ) : (
        <SearchStage
          recent={recent}
          inputRef={inputRef}
          onOpen={openItem}
          onAdd={(q) => { setAddUrl(q); setAddOpen(true) }}
          onEdit={setEditItem}
          onDelete={doDelete}
          onToggleFav={toggleFav}
          onToggleRead={toggleRead}
          onToggleArchive={toggleArchive}
          onToggleReadingList={toggleReadingList}
          onCopy={copyItem}
          onActiveChange={setSearchOpen}
          navSignal={navSignal}
        />
      )}

      {!searchOpen && !onAdmin && !onSettings && !onConnect && (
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
            loadFolders()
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
            loadFolders()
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


