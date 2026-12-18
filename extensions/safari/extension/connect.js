'use strict'

// Injected into the linq /extension/connect page by background.js. Waits for
// the SPA to render the hidden token element, then hands the token to the
// background service worker. Idempotent per page load.

;(() => {
  if (globalThis.__linqConnectBridge) return
  globalThis.__linqConnectBridge = true

  const EXT = globalThis.browser
  if (!EXT || !EXT.runtime) return

  const SELECTOR = '[data-linq-extension-token]'
  let sent = false
  let observer = null

  function readAttributes(el) {
    return {
      token: el.getAttribute('data-linq-extension-token') || '',
      state: el.getAttribute('data-linq-extension-state') || '',
      email: el.getAttribute('data-linq-extension-email') || '',
      account: el.getAttribute('data-linq-extension-account') || ''
    }
  }

  function trySend() {
    if (sent) return
    const el = document.querySelector(SELECTOR)
    if (!el) return
    const data = readAttributes(el)
    if (!data.token) return
    sent = true
    Promise.resolve(
      EXT.runtime.sendMessage({ type: 'linq:auth-result', ...data })
    )
      .then(result => {
        if (result && result.ok) {
          if (observer) observer.disconnect()
        } else {
          sent = false
        }
      })
      .catch(() => { sent = false })
  }

  observer = new MutationObserver(trySend)
  observer.observe(document.documentElement, {
    childList: true,
    subtree: true,
    attributes: true,
    attributeFilter: ['data-linq-extension-token']
  })
  trySend()
  setTimeout(() => { if (observer) observer.disconnect() }, 180000)
})()
