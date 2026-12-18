'use strict'

// Popup for the linq Safari extension. It only saves the current page: title,
// link, optional folder and tags. No search or library browsing. Network calls
// go through the background service worker, which owns the granted host
// permission and the Bearer token.

;(() => {
  const EXT = globalThis.browser
  const $ = id => document.getElementById(id)

  const views = ['connect-view', 'waiting-view', 'save-view', 'saved-view']
  const el = {
    disconnectBtn: $('disconnect-btn'),
    connectForm: $('connect-form'),
    originInput: $('origin'),
    signinBtn: $('signin-btn'),
    connectError: $('connect-error'),
    cancelAuthBtn: $('cancel-auth-btn'),
    saveForm: $('save-form'),
    titleInput: $('title'),
    urlInput: $('url'),
    folderInput: $('folder'),
    folderList: $('folder-list'),
    savedDetail: $('saved-detail'),
    doneBtn: $('done-btn'),
    tagsWrap: $('tags-wrap'),
    tagChips: $('tag-chips'),
    tagInput: $('tag-input'),
    tagList: $('tag-list'),
    saveError: $('save-error'),
    saveBtn: $('save-btn')
  }

  let store = { origin: '', auth: null, pending: null }
  let currentView = ''

  let folderOpen = false
  let folderItems = []
  let folderOpts = []
  let folderActive = -1
  let folderSeq = 0
  let folderTimer = 0

  let tagFocused = false
  let tagItems = []
  let tagOpts = []
  let tagActive = -1
  let tagSeq = 0
  let tagTimer = 0
  let tags = []

  let closeTimer = 0

  function normalizeOrigin(raw) {
    let s = String(raw || '').trim()
    if (!s) return ''
    if (!/^[a-z][a-z0-9+.-]*:\/\//i.test(s)) {
      s = s.replace(/^\/+/, '')
      const authority = s.split(/[/?#]/)[0]
      let hostPort = authority
      if (authority.startsWith('[')) {
        const close = authority.indexOf(']')
        hostPort = close >= 0 ? authority.slice(0, close + 1) : authority
      } else {
        hostPort = authority.split(':')[0]
      }
      const bare = hostPort.replace(/^\[|\]$/g, '')
      const isIpv4 = /^\d{1,3}(\.\d{1,3}){3}$/.test(bare)
      const isIpv6 = hostPort.startsWith('[') || (bare.match(/:/g) || []).length >= 2
      const isLocalhost = bare.toLowerCase() === 'localhost'
      const scheme = isIpv4 || isIpv6 || isLocalhost ? 'http' : 'https'
      s = scheme + '://' + s
    }
    let u
    try { u = new URL(s) } catch { return '' }
    if (u.protocol !== 'http:' && u.protocol !== 'https:') return ''
    if (!u.hostname || u.hostname.includes('*')) return ''
    if (u.username || u.password) return ''
    return u.origin
  }

  function setError(node, message) {
    if (message) {
      node.textContent = message
      node.hidden = false
    } else {
      node.textContent = ''
      node.hidden = true
    }
  }

  function showView(name) {
    currentView = name
    for (const id of views) $(id).hidden = id !== name
    const connected = !!(store.auth && store.auth.token)
    el.disconnectBtn.hidden = !connected
    if (connected) {
      const who = store.auth.account || store.auth.email || ''
      const label = who ? 'Disconnect from ' + who : 'Disconnect from linq'
      el.disconnectBtn.title = label
      el.disconnectBtn.setAttribute('aria-label', label)
    }
    if (name !== 'saved-view') {
      window.clearTimeout(closeTimer)
      closeTimer = 0
    }
  }

  function closePopup() {
    try { window.close() } catch { /* not a script-closeable window */ }
  }

  async function loadStore() {
    store = await EXT.storage.local.get({ origin: '', auth: null, pending: null })
    return store
  }

  function showConnect(message) {
    setError(el.connectError, message || '')
    el.signinBtn.disabled = false
    el.signinBtn.textContent = 'Sign in'
    if (!el.originInput.value.trim() && store.origin) el.originInput.value = store.origin
    showView('connect-view')
    window.setTimeout(() => {
      el.originInput.focus()
      if (el.originInput.value) el.originInput.select()
    }, 20)
  }

  function showWaiting() {
    showView('waiting-view')
    el.cancelAuthBtn.disabled = false
  }

  async function openSave() {
    setError(el.saveError, '')
    el.saveBtn.disabled = false
    el.saveBtn.textContent = 'Save'
    tags = []
    renderChips()
    el.tagInput.value = ''
    el.folderInput.value = ''
    closeFolderList()
    closeTagList()
    el.titleInput.value = ''
    el.urlInput.value = ''

    let url = ''
    let title = ''
    try {
      const tabs = await EXT.tabs.query({ active: true, currentWindow: true })
      const tab = tabs && tabs[0]
      if (tab) {
        if (typeof tab.url === 'string' && /^https?:\/\//i.test(tab.url)) url = tab.url
        if (url && typeof tab.title === 'string') title = tab.title
      }
    } catch { /* active tab unavailable */ }

    el.urlInput.value = url
    el.titleInput.value = title
    showView('save-view')
    window.setTimeout(() => {
      if (url) {
        el.titleInput.focus()
        el.titleInput.select()
      } else {
        el.urlInput.focus()
      }
    }, 20)
  }

  function apiError(message, flags) {
    const err = new Error(message)
    if (flags) Object.assign(err, flags)
    return err
  }

  async function api(path, opts) {
    const options = opts || {}
    const auth = store.auth
    if (!auth || !auth.token || !auth.origin) throw apiError('Not signed in', { authExpired: true })
    let res
    try {
      res = await EXT.runtime.sendMessage({
        type: 'linq:api',
        path,
        method: options.method || 'GET',
        body: options.body
      })
    } catch {
      throw apiError('Cannot reach ' + auth.origin, { network: true })
    }
    if (!res || typeof res !== 'object') throw apiError('No response from the extension', { network: true })
    if (!res.ok) {
      throw apiError(res.error || 'Request failed', {
        authExpired: !!res.authExpired,
        status: res.status,
        network: !!res.network
      })
    }
    return res.data
  }

  async function onAuthExpired() {
    try { await EXT.storage.local.remove(['auth']) } catch { /* ignore */ }
    store.auth = null
    showConnect('Your session expired. Sign in again.')
  }

  // ---------- connect ----------

  async function onConnectSubmit(event) {
    event.preventDefault()
    setError(el.connectError, '')
    const origin = normalizeOrigin(el.originInput.value)
    if (!origin) {
      setError(el.connectError, 'Enter a valid http or https server URL')
      el.originInput.focus()
      return
    }
    el.originInput.value = origin
    el.signinBtn.disabled = true
    el.signinBtn.textContent = 'Opening'
    try {
      let granted = false
      try {
        granted = await EXT.permissions.request({ origins: [origin + '/*'] })
      } catch {
        granted = false
      }
      if (!granted) {
        setError(el.connectError, 'Safari needs permission to reach ' + origin)
        return
      }
      const res = await EXT.runtime.sendMessage({ type: 'linq:start-auth', origin })
      if (!res || !res.ok) {
        setError(el.connectError, (res && res.error) || 'Could not start sign in')
        return
      }
      store.pending = { origin }
      showWaiting()
    } catch (err) {
      setError(el.connectError, (err && err.message) || 'Could not start sign in')
    } finally {
      el.signinBtn.disabled = false
      el.signinBtn.textContent = 'Sign in'
    }
  }

  async function onCancelAuth() {
    el.cancelAuthBtn.disabled = true
    try {
      await EXT.runtime.sendMessage({ type: 'linq:cancel-auth' })
      await loadStore()
      showConnect()
    } finally {
      el.cancelAuthBtn.disabled = false
    }
  }

  async function onDisconnect() {
    el.disconnectBtn.disabled = true
    try {
      await EXT.runtime.sendMessage({ type: 'linq:disconnect' })
      await loadStore()
      showConnect()
    } finally {
      el.disconnectBtn.disabled = false
    }
  }

  // ---------- folder autocomplete ----------

  function closeFolderList() {
    folderOpen = false
    folderActive = -1
    folderOpts = []
    el.folderList.hidden = true
    el.folderInput.setAttribute('aria-expanded', 'false')
  }

  function folderOptions() {
    const query = el.folderInput.value.trim()
    const lower = query.toLowerCase()
    const seen = new Set()
    const opts = []
    for (const name of folderItems) {
      if (typeof name !== 'string' || !name) continue
      const key = name.toLowerCase()
      if (seen.has(key)) continue
      seen.add(key)
      opts.push({ kind: 'item', value: name })
    }
    if (query && !seen.has(lower)) opts.push({ kind: 'create', value: query })
    return opts
  }

  function renderFolderList() {
    folderOpts = folderOptions()
    el.folderList.textContent = ''
    if (!folderOpen || folderOpts.length === 0) {
      el.folderList.hidden = true
      el.folderInput.setAttribute('aria-expanded', 'false')
      return
    }
    folderOpts.forEach((opt, index) => {
      const btn = document.createElement('button')
      btn.type = 'button'
      btn.setAttribute('role', 'option')
      if (opt.kind === 'create') {
        btn.className = 'suggest-create'
        btn.textContent = 'Create "' + opt.value + '"'
      } else {
        btn.textContent = opt.value
      }
      if (index === folderActive) {
        btn.classList.add('active')
        btn.setAttribute('aria-selected', 'true')
      }
      btn.addEventListener('mousedown', event => {
        event.preventDefault()
        chooseFolderOption(index)
      })
      el.folderList.appendChild(btn)
    })
    el.folderList.hidden = false
    el.folderInput.setAttribute('aria-expanded', 'true')
  }

  function chooseFolderOption(index) {
    const opt = folderOpts[index]
    if (!opt) return
    el.folderInput.value = opt.value
    closeFolderList()
    el.folderInput.focus()
  }

  async function fetchFolderSuggestions(query) {
    const seq = ++folderSeq
    try {
      const r = await api('/api/autocomplete?kind=folder&q=' + encodeURIComponent(query))
      if (seq !== folderSeq) return
      folderItems = r && Array.isArray(r.suggestions) ? r.suggestions.filter(x => typeof x === 'string') : []
    } catch (err) {
      if (seq !== folderSeq) return
      if (err && err.authExpired) {
        await onAuthExpired()
        return
      }
      folderItems = []
    }
    if (currentView !== 'save-view' || !folderOpen) return
    folderActive = -1
    renderFolderList()
  }

  function scheduleFolderSuggestions(query) {
    window.clearTimeout(folderTimer)
    folderTimer = window.setTimeout(() => { fetchFolderSuggestions(query) }, query ? 120 : 0)
  }

  function onFolderFocus() {
    folderOpen = true
    scheduleFolderSuggestions(el.folderInput.value.trim())
  }

  function onFolderBlur() {
    window.setTimeout(() => {
      if (document.activeElement !== el.folderInput) closeFolderList()
    }, 120)
  }

  function onFolderInput() {
    folderOpen = true
    folderActive = -1
    scheduleFolderSuggestions(el.folderInput.value.trim())
  }

  function onFolderKeyDown(event) {
    if (event.key === 'ArrowDown') {
      event.preventDefault()
      if (!folderOpen) {
        folderOpen = true
        scheduleFolderSuggestions(el.folderInput.value.trim())
        return
      }
      if (!folderOpts.length) return
      folderActive = (folderActive + 1) % folderOpts.length
      renderFolderList()
    } else if (event.key === 'ArrowUp') {
      if (!folderOpen || !folderOpts.length) return
      event.preventDefault()
      folderActive = folderActive <= 0 ? folderOpts.length - 1 : folderActive - 1
      renderFolderList()
    } else if (event.key === 'Enter') {
      if (folderOpen && folderActive >= 0 && folderOpts[folderActive]) {
        event.preventDefault()
        chooseFolderOption(folderActive)
      } else if (folderOpen) {
        closeFolderList()
      }
    } else if (event.key === 'Escape') {
      if (folderOpen) {
        event.preventDefault()
        closeFolderList()
      }
    } else if (event.key === 'Tab') {
      closeFolderList()
    }
  }

  // ---------- tags ----------

  function closeTagList() {
    tagActive = -1
    tagOpts = []
    el.tagList.hidden = true
    el.tagInput.setAttribute('aria-expanded', 'false')
  }

  function renderChips() {
    el.tagChips.textContent = ''
    tags.forEach((name, index) => {
      const chip = document.createElement('span')
      chip.className = 'chip'
      const label = document.createElement('span')
      label.textContent = name
      const remove = document.createElement('button')
      remove.type = 'button'
      remove.textContent = '×'
      remove.setAttribute('aria-label', 'Remove ' + name)
      remove.addEventListener('click', event => {
        event.preventDefault()
        event.stopPropagation()
        tags.splice(index, 1)
        renderChips()
        scheduleTagSuggestions(el.tagInput.value.trim())
        el.tagInput.focus()
      })
      chip.appendChild(label)
      chip.appendChild(remove)
      el.tagChips.appendChild(chip)
    })
  }

  function tagOptions() {
    const query = el.tagInput.value.trim()
    const lower = query.toLowerCase()
    const added = new Set(tags.map(t => t.toLowerCase()))
    const seen = new Set()
    const opts = []
    for (const name of tagItems) {
      if (typeof name !== 'string' || !name) continue
      const key = name.toLowerCase()
      if (added.has(key) || seen.has(key)) continue
      seen.add(key)
      opts.push({ kind: 'item', value: name })
    }
    if (query && !added.has(lower) && !seen.has(lower)) opts.push({ kind: 'create', value: query })
    return opts
  }

  function renderTagOptions() {
    tagOpts = tagOptions()
    el.tagList.textContent = ''
    if (!tagFocused || tagOpts.length === 0) {
      el.tagList.hidden = true
      el.tagInput.setAttribute('aria-expanded', 'false')
      return
    }
    tagOpts.forEach((opt, index) => {
      const btn = document.createElement('button')
      btn.type = 'button'
      btn.setAttribute('role', 'option')
      if (opt.kind === 'create') {
        btn.className = 'suggest-create'
        btn.textContent = 'Create "' + opt.value + '"'
      } else {
        btn.textContent = opt.value
      }
      if (index === tagActive) {
        btn.classList.add('active')
        btn.setAttribute('aria-selected', 'true')
      }
      btn.addEventListener('mousedown', event => {
        event.preventDefault()
        chooseTagOption(index)
      })
      el.tagList.appendChild(btn)
    })
    el.tagList.hidden = false
    el.tagInput.setAttribute('aria-expanded', 'true')
  }

  function addTag(raw) {
    const name = String(raw || '').trim().replace(/\s+/g, ' ')
    el.tagInput.value = ''
    if (!name) return
    if (tags.some(t => t.toLowerCase() === name.toLowerCase())) {
      scheduleTagSuggestions('')
      return
    }
    tags.push(name)
    renderChips()
    tagActive = -1
    scheduleTagSuggestions('')
  }

  function chooseTagOption(index) {
    const opt = tagOpts[index]
    if (!opt) return
    addTag(opt.value)
    el.tagInput.focus()
  }

  async function fetchTagSuggestions(query) {
    const seq = ++tagSeq
    try {
      const r = await api('/api/autocomplete?kind=tag&q=' + encodeURIComponent(query))
      if (seq !== tagSeq) return
      tagItems = r && Array.isArray(r.suggestions) ? r.suggestions.filter(x => typeof x === 'string') : []
    } catch (err) {
      if (seq !== tagSeq) return
      if (err && err.authExpired) {
        await onAuthExpired()
        return
      }
      tagItems = []
    }
    if (currentView !== 'save-view') return
    tagActive = -1
    renderTagOptions()
  }

  function scheduleTagSuggestions(query) {
    window.clearTimeout(tagTimer)
    tagTimer = window.setTimeout(() => { fetchTagSuggestions(query) }, query ? 120 : 0)
  }

  function onTagFocus() {
    tagFocused = true
    scheduleTagSuggestions(el.tagInput.value.trim())
  }

  function onTagBlur() {
    window.setTimeout(() => {
      if (document.activeElement !== el.tagInput) {
        tagFocused = false
        closeTagList()
      }
    }, 120)
  }

  function onTagInput() {
    tagFocused = true
    let value = el.tagInput.value
    if (/[,，]/.test(value)) {
      const parts = value.split(/[,，]/)
      const rest = parts.pop()
      for (const part of parts) addTag(part)
      el.tagInput.value = rest.replace(/^\s+/, '')
      value = el.tagInput.value
    }
    tagActive = -1
    scheduleTagSuggestions(value.trim())
  }

  function onTagKeyDown(event) {
    if (event.key === 'ArrowDown') {
      event.preventDefault()
      if (!tagOpts.length) {
        scheduleTagSuggestions(el.tagInput.value.trim())
        return
      }
      tagActive = (tagActive + 1) % tagOpts.length
      renderTagOptions()
    } else if (event.key === 'ArrowUp') {
      if (!tagOpts.length) return
      event.preventDefault()
      tagActive = tagActive <= 0 ? tagOpts.length - 1 : tagActive - 1
      renderTagOptions()
    } else if (event.key === 'Enter') {
      event.preventDefault()
      if (tagActive >= 0 && tagOpts[tagActive]) {
        addTag(tagOpts[tagActive].value)
        return
      }
      const raw = el.tagInput.value.trim()
      if (raw) {
        addTag(raw)
        return
      }
      if (typeof el.saveForm.requestSubmit === 'function') el.saveForm.requestSubmit()
      else submitSave()
    } else if (event.key === 'Backspace' && el.tagInput.value === '' && tags.length) {
      event.preventDefault()
      tags.pop()
      renderChips()
      renderTagOptions()
    } else if (event.key === 'Escape') {
      if (!el.tagList.hidden) {
        event.preventDefault()
        closeTagList()
      }
    } else if (event.key === 'Tab') {
      closeTagList()
    }
  }

  // ---------- save ----------

  function collectTagsForSave() {
    const out = tags.slice()
    const parts = el.tagInput.value.split(/[,，]/)
    for (const part of parts) {
      const name = part.trim().replace(/\s+/g, ' ')
      if (!name) continue
      if (out.some(t => t.toLowerCase() === name.toLowerCase())) continue
      out.push(name)
    }
    return out
  }

  async function submitSave() {
    if (el.saveBtn.disabled) return
    setError(el.saveError, '')
    const url = el.urlInput.value.trim()
    if (!url) {
      setError(el.saveError, 'Enter a link')
      el.urlInput.focus()
      return
    }
    const title = el.titleInput.value.trim()
    const folder = el.folderInput.value.trim()
    const body = { url, tags: collectTagsForSave() }
    if (title) body.title = title
    if (folder) body.folder_name = folder

    el.saveBtn.disabled = true
    el.saveBtn.textContent = 'Saving'
    closeFolderList()
    closeTagList()
    try {
      const r = await api('/api/items/quick', { method: 'POST', body: JSON.stringify(body) })
      const item = r && r.item
      const folderName = item && item.folder_name ? item.folder_name : (folder || 'Home')
      const itemTitle = item && item.title ? item.title : (title || url)
      el.savedDetail.textContent = itemTitle + ' · ' + folderName
      showView('saved-view')
      window.clearTimeout(closeTimer)
      closeTimer = window.setTimeout(closePopup, 1400)
    } catch (err) {
      if (err && err.authExpired) {
        await onAuthExpired()
        return
      }
      setError(el.saveError, (err && err.message) || 'Failed to save')
    } finally {
      el.saveBtn.disabled = false
      el.saveBtn.textContent = 'Save'
    }
  }

  // ---------- storage / wiring ----------

  async function onStorageChanged(changes, area) {
    if (area !== 'local') return
    if (!('auth' in changes) && !('pending' in changes) && !('origin' in changes)) return
    await loadStore()
    if (store.auth && store.auth.token) {
      if (currentView !== 'save-view' && currentView !== 'saved-view') await openSave()
    } else if (store.pending) {
      if (currentView !== 'waiting-view') showWaiting()
    } else if (currentView !== 'connect-view') {
      showConnect()
    }
    el.disconnectBtn.hidden = !(store.auth && store.auth.token)
  }

  function bindEvents() {
    el.connectForm.addEventListener('submit', onConnectSubmit)
    el.originInput.addEventListener('blur', () => {
      const norm = normalizeOrigin(el.originInput.value)
      if (norm) el.originInput.value = norm
    })
    el.cancelAuthBtn.addEventListener('click', onCancelAuth)
    el.disconnectBtn.addEventListener('click', onDisconnect)
    el.saveForm.addEventListener('submit', event => {
      event.preventDefault()
      submitSave()
    })
    el.saveForm.addEventListener('keydown', event => {
      if (event.key === 'Enter' && (event.metaKey || event.ctrlKey)) {
        event.preventDefault()
        submitSave()
      }
    })
    el.doneBtn.addEventListener('click', closePopup)

    el.folderInput.addEventListener('focus', onFolderFocus)
    el.folderInput.addEventListener('blur', onFolderBlur)
    el.folderInput.addEventListener('input', onFolderInput)
    el.folderInput.addEventListener('keydown', onFolderKeyDown)

    el.tagInput.addEventListener('focus', onTagFocus)
    el.tagInput.addEventListener('blur', onTagBlur)
    el.tagInput.addEventListener('input', onTagInput)
    el.tagInput.addEventListener('keydown', onTagKeyDown)
    el.tagsWrap.addEventListener('mousedown', event => {
      if (event.target === el.tagsWrap || event.target === el.tagChips) {
        event.preventDefault()
        el.tagInput.focus()
      }
    })
  }

  async function init() {
    bindEvents()
    await loadStore()
    EXT.storage.onChanged.addListener(onStorageChanged)
    if (store.auth && store.auth.token) await openSave()
    else if (store.pending) showWaiting()
    else showConnect()
  }

  init()
})()
