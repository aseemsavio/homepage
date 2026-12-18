import { useEffect, useRef, useState } from 'react'
import { api } from './api'
import { Icon } from './icons'

type Phase = 'working' | 'done' | 'error'

// Browser handoff page for the Safari extension. The extension opens this route
// with a random `state`; after the normal linq login it mints a Bearer token,
// places it on a hidden element for the extension to read, then removes it.
export function ConnectExtension() {
  const query = window.location.search
  const state = new URLSearchParams(query).get('state') || ''
  const [phase, setPhase] = useState<Phase>('working')
  const [email, setEmail] = useState('')
  const [token, setToken] = useState('')
  const [err, setErr] = useState('')
  const started = useRef(false)

  useEffect(() => {
    if (started.current) return
    started.current = true
    api.extensionConnect()
      .then(r => {
        setEmail(r.user.display_name || r.user.email)
        setToken(r.token)
        setPhase('done')
      })
      .catch((e: any) => {
        setErr(e?.status === 401 ? 'Sign in with your linq account to connect.' : (e?.message || 'Could not connect the extension'))
        setPhase('error')
      })
  }, [])

  useEffect(() => {
    if (!token) return
    // The extension reads the element and closes the tab; clear it anyway.
    const t = window.setTimeout(() => setToken(''), 8000)
    return () => window.clearTimeout(t)
  }, [token])

  const loginHref = `/auth/login?return_to=${encodeURIComponent(window.location.pathname + query)}`

  return (
    <main className="ext-connect">
      <div className="ext-connect-card" role="status" aria-live="polite">
        <span className={`ext-connect-mark ${phase === 'done' ? 'on' : ''} ${phase === 'error' ? 'bad' : ''}`}>
          <Icon name={phase === 'done' ? 'check' : phase === 'error' ? 'x' : 'linkicon'} size={22} />
        </span>
        {phase === 'working' && (
          <>
            <h1>Connecting extension</h1>
            <p>Finishing sign in with your linq account.</p>
          </>
        )}
        {phase === 'done' && (
          <>
            <h1>Extension connected</h1>
            <p>Signed in as {email}. You can close this tab and save links from Safari.</p>
            <button className="btn ghost" onClick={() => window.close()}>Close tab</button>
          </>
        )}
        {phase === 'error' && (
          <>
            <h1>Connection failed</h1>
            <p>{err}</p>
            <a className="btn primary" href={loginHref}>Sign in</a>
          </>
        )}
        {token && (
          <span
            hidden
            data-linq-extension-token={token}
            data-linq-extension-state={state}
            data-linq-extension-email={email}
          />
        )}
      </div>
    </main>
  )
}
