'use strict'

// Background service worker for the linq Safari extension.
//
// Auth handoff: the popup asks for host permission for the user's linq origin,
// then sends {type: 'linq:start-auth', origin}. We open
// <origin>/extension/connect?state=<random> in a tab. When that tab finishes
// loading, we inject connect.js into it. connect.js waits for the SPA to place
// the minted token on a hidden element and messages us back; we validate the
// state, tab id and origin, persist the token in storage.local and close the
// tab. Everything is event driven so a suspended service worker wakes up.

const EXT = globalThis.browser
const CONNECT_PATH = '/extension/connect'

function randomState() {
  const bytes = new Uint8Array(16)
  crypto.getRandomValues(bytes)
  return Array.from(bytes, b => b.toString(16).padStart(2, '0')).join('')
}

function isConnectUrl(rawUrl, origin) {
  if (typeof rawUrl !== 'string') return false
  try {
    const u = new URL(rawUrl)
    return u.origin === origin && u.pathname === CONNECT_PATH
  } catch {
    return false
  }
}

async function injectConnectScript(tabId, tabUrl, pending) {
  if (!pending || pending.tabId !== tabId) return
  if (!isConnectUrl(tabUrl, pending.origin)) return
  try {
    await EXT.scripting.executeScript({ target: { tabId }, files: ['connect.js'] })
  } catch {
    // Tab navigated away or permission missing; a later onUpdated retries.
  }
}

async function startAuth(origin) {
  const { pending } = await EXT.storage.local.get({ pending: null })
  if (pending && pending.tabId != null) {
    try { await EXT.tabs.remove(pending.tabId) } catch { /* already closed */ }
  }
  const state = randomState()
  const url = origin + CONNECT_PATH + '?state=' + encodeURIComponent(state)
  const tab = await EXT.tabs.create({ url, active: true })
  await EXT.storage.local.set({
    origin,
    pending: { state, tabId: tab.id, origin, createdAt: Date.now() }
  })
  // Local servers can finish loading before the pending record is written.
  try {
    const fresh = await EXT.tabs.get(tab.id)
    if (fresh && fresh.status === 'complete') {
      await injectConnectScript(tab.id, fresh.url || url, { tabId: tab.id, origin })
    }
  } catch { /* onUpdated will handle it */ }
  return { ok: true }
}

async function onAuthResult(message, sender) {
  const { pending } = await EXT.storage.local.get({ pending: null })
  if (!pending || !message || typeof message.token !== 'string' || !message.token) {
    return { ok: false }
  }
  const tabId = sender && sender.tab ? sender.tab.id : null
  if (tabId !== pending.tabId) return { ok: false }
  if (!message.state || message.state !== pending.state) return { ok: false }
  if (!isConnectUrl(sender.tab.url || sender.url || '', pending.origin)) return { ok: false }
  const tokenParts = message.token.split('.')
  if (tokenParts.length !== 3) return { ok: false }

  await EXT.storage.local.set({
    origin: pending.origin,
    auth: {
      token: message.token,
      origin: pending.origin,
      email: typeof message.email === 'string' ? message.email : '',
      account: typeof message.account === 'string' ? message.account : '',
      connectedAt: Date.now()
    },
    pending: null
  })
  try { await EXT.tabs.remove(pending.tabId) } catch { /* already closed */ }
  return { ok: true }
}

async function cancelAuth() {
  const { pending } = await EXT.storage.local.get({ pending: null })
  if (pending && pending.tabId != null) {
    try { await EXT.tabs.remove(pending.tabId) } catch { /* already closed */ }
  }
  await EXT.storage.local.remove(['pending'])
  return { ok: true }
}

async function apiRequest(message) {
  const path = message.path
  if (typeof path !== 'string' || !path.startsWith('/api/')) {
    return { ok: false, error: 'Invalid API path' }
  }
  const method = typeof message.method === 'string' ? message.method.toUpperCase() : 'GET'
  if (!['GET', 'POST', 'DELETE', 'PATCH'].includes(method)) {
    return { ok: false, error: 'Method not allowed' }
  }
  const { auth } = await EXT.storage.local.get({ auth: null })
  if (!auth || !auth.token || !auth.origin) {
    return { ok: false, status: 401, authExpired: true, error: 'Not signed in' }
  }
  const headers = { Authorization: 'Bearer ' + auth.token }
  const init = { method, headers }
  if (message.body !== undefined) {
    if (typeof message.body !== 'string') return { ok: false, error: 'Invalid body' }
    headers['Content-Type'] = 'application/json'
    init.body = message.body
  }
  let res
  try {
    res = await fetch(auth.origin + path, init)
  } catch {
    return { ok: false, network: true, error: 'Cannot reach ' + auth.origin }
  }
  const text = await res.text()
  let data = null
  if (text) {
    try { data = JSON.parse(text) } catch { data = null }
  }
  if (!res.ok) {
    const msg = data && (data.error_description || data.error)
    if (res.status === 401) {
      return { ok: false, status: 401, authExpired: true, error: msg || 'Session expired' }
    }
    return { ok: false, status: res.status, error: msg || ('Request failed (' + res.status + ')') }
  }
  return { ok: true, data }
}

async function disconnect() {
  const { auth, origin } = await EXT.storage.local.get({ auth: null, origin: '' })
  const activeOrigin = auth && auth.origin ? auth.origin : origin
  // Tokens are stateless like browser sessions; sign out by forgetting the
  // local copy and dropping the host permission.
  await EXT.storage.local.remove(['auth', 'pending'])
  if (activeOrigin) {
    try { await EXT.permissions.remove({ origins: [activeOrigin + '/*'] }) } catch { /* not granted */ }
  }
  return { ok: true }
}

EXT.runtime.onMessage.addListener((message, sender) => {
  if (!message || typeof message.type !== 'string') return undefined
  // Only the extension popup may ask for API access or auth control. Content
  // scripts run beside web pages and are limited to the auth handoff result.
  const fromTab = !!(sender && sender.tab)
  if (fromTab && message.type !== 'linq:auth-result') {
    return Promise.resolve({ ok: false, error: 'forbidden' })
  }
  switch (message.type) {
    case 'linq:start-auth':
      if (typeof message.origin !== 'string' || !/^https?:\/\/[^/]+$/i.test(message.origin)) {
        return Promise.resolve({ ok: false, error: 'invalid origin' })
      }
      return startAuth(message.origin)
    case 'linq:auth-result':
      return onAuthResult(message, sender)
    case 'linq:api':
      return apiRequest(message)
    case 'linq:cancel-auth':
      return cancelAuth()
    case 'linq:disconnect':
      return disconnect()
    default:
      return undefined
  }
})

EXT.tabs.onUpdated.addListener(async (tabId, changeInfo, tab) => {
  if (!changeInfo || (changeInfo.status !== 'complete' && changeInfo.url === undefined)) return
  const { pending } = await EXT.storage.local.get({ pending: null })
  if (!pending || pending.tabId !== tabId) return
  await injectConnectScript(tabId, (tab && tab.url) || changeInfo.url || '', pending)
})

EXT.tabs.onRemoved.addListener(async tabId => {
  const { pending } = await EXT.storage.local.get({ pending: null })
  if (pending && pending.tabId === tabId) {
    await EXT.storage.local.remove(['pending'])
  }
})
