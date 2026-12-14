import React, { useEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { api, type AdminUser, type User } from './api'
import { Icon } from './icons'

function initials(name: string) {
  const base = name.trim() || '?'
  const parts = base.split(/\s+/).filter(Boolean)
  if (parts.length === 0) return '?'
  if (parts.length === 1) return parts[0].slice(0, 2).toUpperCase()
  return (parts[0][0] + parts[parts.length - 1][0]).toUpperCase()
}

function formatWhen(iso: string | null) {
  if (!iso) return 'Never'
  const d = new Date(iso)
  if (Number.isNaN(d.getTime())) return 'Unknown'
  try {
    return d.toLocaleString(undefined, {
      year: 'numeric', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit',
    })
  } catch {
    return d.toLocaleDateString()
  }
}

function UserDetail({ u, self, active, canImpersonate, onImpersonate, onClose }: {
  u: AdminUser
  self: boolean
  active: boolean
  canImpersonate: boolean
  onImpersonate: (email: string) => void
  onClose: () => void
}) {
  const sheetRef = useRef<HTMLDivElement | null>(null)
  useEffect(() => { sheetRef.current?.focus() }, [])
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => { if (e.key === 'Escape') onClose() }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onClose])

  const name = u.display_name || u.email
  const canAct = canImpersonate && !self && !active
  return createPortal(
    <div className="overlay" onMouseDown={onClose} role="dialog" aria-modal="true" aria-label={name}>
      <div className="sheet user-sheet" tabIndex={-1} ref={sheetRef} onMouseDown={e => e.stopPropagation()}>
        <div className="sheet-head detail-head user-detail-head">
          <span className="user-avatar user-avatar-lg">{initials(name)}</span>
          <div className="detail-head-txt">
            <h2>{name}</h2>
            <span className="detail-sub">{u.email}</span>
          </div>
          <button className="iconbtn" onClick={onClose} aria-label="Close"><Icon name="x" size={18} /></button>
        </div>

        <div className="sheet-body user-detail-body">
          <div className="user-detail-badges">
            <span className={`role-badge ${u.is_admin ? 'admin' : ''}`}>{u.is_admin ? 'Admin' : 'User'}</span>
            {self && <span className="role-badge">You</span>}
            {active && <span className="badge-active">Impersonating</span>}
          </div>
          <div className="user-info-grid">
            <div className="user-info-cell">
              <span className="k">Email</span>
              <span className="v">{u.email}</span>
            </div>
            <div className="user-info-cell">
              <span className="k">Role</span>
              <span className="v">{u.is_admin ? 'Admin' : 'User'}</span>
            </div>
            <div className="user-info-cell">
              <span className="k">User ID</span>
              <span className="v mono">{u.id}</span>
            </div>
            <div className="user-info-cell">
              <span className="k">Sign-in ID</span>
              <span className="v mono">{u.oidc_sub}</span>
            </div>
            <div className="user-info-cell">
              <span className="k">Joined</span>
              <span className="v">{formatWhen(u.created_at)}</span>
            </div>
            <div className="user-info-cell">
              <span className="k">Last seen</span>
              <span className="v">{formatWhen(u.last_seen_at)}</span>
            </div>
            <div className="user-info-cell">
              <span className="k">Items</span>
              <span className="v">{u.item_count}</span>
            </div>
            <div className="user-info-cell">
              <span className="k">Links</span>
              <span className="v">{u.link_count}</span>
            </div>
          </div>
        </div>

        <div className="sheet-foot">
          <button className="btn ghost" onClick={onClose}>Close</button>
          {canAct && (
            <button className="btn primary" onClick={() => onImpersonate(u.email)}>
              <Icon name="eye" size={14} /> Impersonate
            </button>
          )}
        </div>
      </div>
    </div>,
    document.body
  )
}

export function Admin({ user, onImpersonate }: { user: User; onImpersonate: (email: string) => void }) {
  const [q, setQ] = useState('')
  const [users, setUsers] = useState<AdminUser[]>([])
  const [loading, setLoading] = useState(true)
  const [err, setErr] = useState('')
  const [selected, setSelected] = useState<AdminUser | null>(null)
  const inputRef = useRef<HTMLInputElement | null>(null)

  useEffect(() => {
    if (window.matchMedia('(min-width: 721px)').matches) inputRef.current?.focus()
  }, [])

  useEffect(() => {
    setLoading(true)
    setErr('')
    const t = setTimeout(() => {
      api.users(q)
        .then(r => setUsers(r.users))
        .catch((e: any) => setErr(e.message || 'Could not load users'))
        .finally(() => setLoading(false))
    }, 170)
    return () => clearTimeout(t)
  }, [q])

  const count = useMemo(() => users.length, [users])
  const canImpersonate = user.can_impersonate

  return (
    <main className="page">
      <div className="lib-head">
        <h1 className="lib-title">Users</h1>
        <div className="lib-tools">
          <label className="lib-search user-search">
            <Icon name="search" size={15} />
            <input
              ref={inputRef}
              value={q}
              onChange={e => setQ(e.target.value)}
              placeholder="Search users"
              aria-label="Search users"
              autoComplete="off"
            />
            {q && (
              <button className="iconbtn" style={{ width: 20, height: 20 }} onClick={() => setQ('')} aria-label="Clear">
                <Icon name="x" size={12} />
              </button>
            )}
          </label>
        </div>
      </div>

      <div className="admin-meta">
        <span>{q ? `${count} found` : `${count} ${count === 1 ? 'user' : 'users'}`}</span>
      </div>

      {err && <div className="error-line" style={{ textAlign: 'left' }}>{err}</div>}

      <div className="user-list">
        {loading && [0, 1, 2].map(i => (
          <div className="user-row user-skeleton" key={i} aria-hidden="true">
            <span className="user-avatar shimmer-circle" />
            <span className="user-info">
              <span className="sbar" style={{ width: `${120 - i * 12}px` }} />
              <span className="sbar short" style={{ width: `${180 - i * 10}px` }} />
            </span>
          </div>
        ))}

        {!loading && users.map((u, i) => {
          const self = u.email === user.email
          const active = user.impersonating === u.email
          const name = u.display_name || u.email
          return (
            <div
              key={u.id}
              className={`user-row ${self ? 'self' : ''} ${active ? 'active' : ''}`}
              style={{ animationDelay: `${Math.min(i, 12) * 24}ms` }}
            >
              <button
                className="user-row-main"
                onClick={() => setSelected(u)}
                aria-label={`View ${name}`}
              >
                <span className="user-avatar">{initials(name)}</span>
                <span className="user-info">
                  <span className="user-name">
                    {name}
                    {u.is_admin && <span className="badge-admin">Admin</span>}
                    {active && <span className="badge-active">Active</span>}
                  </span>
                  <span className="user-email">{u.email}</span>
                </span>
              </button>
              {self ? (
                <span className="user-act">You</span>
              ) : active ? (
                <span className="user-act">Active</span>
              ) : canImpersonate ? (
                <button className="impersonate-btn" onClick={() => onImpersonate(u.email)}>
                  <span className="ua-label">Impersonate</span>
                  <Icon name="chevron" size={14} />
                </button>
              ) : (
                <span className="user-row-chev" aria-hidden="true"><Icon name="chevron" size={15} /></span>
              )}
            </div>
          )
        })}

        {!loading && users.length === 0 && (
          <div className="user-empty">
            <span className="ring"><Icon name="users" size={20} /></span>
            <span>No users found</span>
          </div>
        )}
      </div>

      {selected && (
        <UserDetail
          u={selected}
          self={selected.email === user.email}
          active={user.impersonating === selected.email}
          canImpersonate={canImpersonate}
          onImpersonate={onImpersonate}
          onClose={() => setSelected(null)}
        />
      )}
    </main>
  )
}
