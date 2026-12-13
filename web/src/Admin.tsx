import React, { useEffect, useMemo, useRef, useState } from 'react'
import { api, type User } from './api'
import { Icon } from './icons'

type AdminUser = { id: string; oidc_sub: string; email: string; display_name: string | null; is_admin: boolean; can_impersonate: boolean }

function initials(name: string) {
  const base = name.trim() || '?'
  const parts = base.split(/\s+/).filter(Boolean)
  if (parts.length === 0) return '?'
  if (parts.length === 1) return parts[0].slice(0, 2).toUpperCase()
  return (parts[0][0] + parts[parts.length - 1][0]).toUpperCase()
}

export function Admin({ user, onImpersonate }: { user: User; onImpersonate: (email: string) => void }) {
  const [q, setQ] = useState('')
  const [users, setUsers] = useState<AdminUser[]>([])
  const [loading, setLoading] = useState(true)
  const [err, setErr] = useState('')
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
          return (
            <button
              key={u.id}
              className={`user-row ${self ? 'self' : ''} ${active ? 'active' : ''}`}
              style={{ animationDelay: `${Math.min(i, 12) * 24}ms` }}
              onClick={() => { if (!self && !active) onImpersonate(u.email) }}
              disabled={self || active}
            >
              <span className="user-avatar">{initials(u.display_name || u.email)}</span>
              <span className="user-info">
                <span className="user-name">
                  {u.display_name || u.email}
                  {u.is_admin && <span className="badge-admin">Admin</span>}
                  {active && <span className="badge-active">Active</span>}
                </span>
                <span className="user-email">{u.email}</span>
              </span>
              <span className="user-act">
                {self ? 'You' : active ? 'Active' : (
                  <>
                    <span className="ua-label">Impersonate</span>
                    <Icon name="chevron" size={14} />
                  </>
                )}
              </span>
            </button>
          )
        })}

        {!loading && users.length === 0 && (
          <div className="user-empty">
            <span className="ring"><Icon name="users" size={20} /></span>
            <span>No users found</span>
          </div>
        )}
      </div>
    </main>
  )
}
