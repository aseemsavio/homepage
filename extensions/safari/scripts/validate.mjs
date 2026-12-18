#!/usr/bin/env node
// Dependency-free validation for the Safari Web Extension source.
// Checks the MV3 manifest, referenced files, icons, inline/remote script
// restrictions, and JavaScript syntax before the Xcode wrapper is built.

import { existsSync, readFileSync, readdirSync, statSync } from 'node:fs'
import { spawnSync } from 'node:child_process'
import { dirname, join, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const ext = join(root, 'extension')
const errors = []
const notes = []

function check(cond, message) {
  if (!cond) errors.push(message)
}

function read(path, label) {
  if (!existsSync(path) || !statSync(path).isFile()) {
    errors.push(`${label || path} is missing`)
    return null
  }
  return readFileSync(path)
}

function extensionPath(rel, label) {
  check(typeof rel === 'string' && rel.length > 0, `${label}: expected a non-empty path`)
  if (typeof rel !== 'string' || !rel) return null
  const full = resolve(ext, rel)
  check(full === ext || full.startsWith(ext + sep), `${label}: path escapes extension/: ${rel}`)
  return full
}

// ---------- manifest ----------
let manifest = null
try {
  manifest = JSON.parse(readFileSync(join(ext, 'manifest.json'), 'utf8'))
} catch (err) {
  errors.push(`manifest.json is missing or invalid JSON: ${err.message}`)
}

if (manifest) {
  check(manifest.manifest_version === 3, 'manifest_version must be 3')
  check(manifest.name === 'linq', 'name must be "linq"')
  check(/^\d+\.\d+\.\d+$/.test(manifest.version || ''), 'version must be semver (x.y.z)')
  check(
    typeof manifest.description === 'string' && manifest.description.length > 0 && manifest.description.length <= 132,
    'description must be 1..132 characters'
  )
  check(manifest.default_locale === undefined, 'default_locale is unused')

  const requiredPermissions = ['storage', 'tabs', 'scripting']
  const permissions = Array.isArray(manifest.permissions) ? manifest.permissions : []
  for (const p of requiredPermissions) check(permissions.includes(p), `permissions missing ${p}`)
  const allowedPermissions = new Set(requiredPermissions)
  for (const p of permissions) check(allowedPermissions.has(p), `unexpected permission: ${p}`)
  check(manifest.host_permissions === undefined, 'host permissions must stay optional (use optional_host_permissions)')
  const optionalHosts = Array.isArray(manifest.optional_host_permissions) ? manifest.optional_host_permissions : []
  check(optionalHosts.includes('http://*/*'), 'optional_host_permissions must include http://*/*')
  check(optionalHosts.includes('https://*/*'), 'optional_host_permissions must include https://*/*')
  check(
    optionalHosts.every(h => h === 'http://*/*' || h === 'https://*/*'),
    'optional_host_permissions must only contain http://*/* and https://*/*'
  )

  const safari = manifest.browser_specific_settings && manifest.browser_specific_settings.safari
  check(!!safari, 'browser_specific_settings.safari is required')
  if (safari) {
    const min = String(safari.strict_min_version || '')
    const [maj, minr] = min.split('.').map(Number)
    const atLeast = maj > 16 || (maj === 16 && minr >= 4)
    check(atLeast, `safari.strict_min_version must be >= 16.4 (got ${min || 'none'})`)
  }

  const csp = manifest.content_security_policy && manifest.content_security_policy.extension_pages
  check(typeof csp === 'string' && csp.includes("script-src 'self'"), 'extension_pages CSP must restrict script-src to self')
  check(!/unsafe-eval|unsafe-inline/.test(csp || ''), 'extension_pages CSP must not allow unsafe-eval/unsafe-inline')

  // Icons
  const expectedIcons = { 16: null, 32: null, 48: null, 64: null, 96: null, 128: null, 256: null, 512: null }
  const iconFiles = existsSync(join(ext, 'icons'))
    ? readdirSync(join(ext, 'icons')).filter(f => f.endsWith('.png'))
    : []
  check(iconFiles.length === Object.keys(expectedIcons).length, `icons/: expected ${Object.keys(expectedIcons).length} PNGs, found ${iconFiles.length}`)
  for (const size of Object.keys(expectedIcons)) {
    const rel = `icons/icon-${size}.png`
    const full = extensionPath(rel, `icon ${size}`)
    const buf = full ? read(full, `icon ${size}`) : null
    if (!buf) continue
    check(buf.length > 24, `${rel} is too small to be a PNG`)
    check(
      buf[0] === 0x89 && buf[1] === 0x50 && buf[2] === 0x4e && buf[3] === 0x47 &&
      buf[4] === 0x0d && buf[5] === 0x0a && buf[6] === 0x1a && buf[7] === 0x0a,
      `${rel} has no PNG signature`
    )
    check(buf.subarray(12, 16).toString('ascii') === 'IHDR', `${rel} missing IHDR chunk`)
    const width = buf.readUInt32BE(16)
    const height = buf.readUInt32BE(20)
    check(width === Number(size) && height === Number(size), `${rel} is ${width}x${height}, expected ${size}x${size}`)
    check(width <= 1024 && height <= 1024, `${rel} exceeds 1024px`)
    check(buf.length <= 512 * 1024, `${rel} is unexpectedly large (${buf.length} bytes)`)
  }

  for (const [k, rel] of Object.entries(manifest.icons || {})) {
    check(/^\d+$/.test(k) && Number(k) >= 16 && Number(k) <= 512, `manifest.icons has invalid size key ${k}`)
    const full = extensionPath(rel, `manifest.icons[${k}]`)
    if (full) read(full, `manifest.icons[${k}] ${rel}`)
  }
  check(manifest.icons && Object.keys(manifest.icons).length >= 4, 'manifest.icons needs multiple sizes')

  const action = manifest.action || {}
  check(typeof action.default_title === 'string' && action.default_title.length > 0, 'action.default_title is required')
  const popupRel = action.default_popup
  const popupFull = extensionPath(popupRel, 'action.default_popup')
  const popupBuf = popupFull ? read(popupFull, `action.default_popup ${popupRel}`) : null
  check(popupRel === 'popup.html', 'action.default_popup should be popup.html')
  for (const [k, rel] of Object.entries(action.default_icon || {})) {
    check(/^\d+$/.test(k), `action.default_icon has invalid size key ${k}`)
    const full = extensionPath(rel, `action.default_icon[${k}]`)
    if (full) read(full, `action.default_icon[${k}] ${rel}`)
  }
  check(action.default_icon && [16, 32, 48, 64].every(s => action.default_icon[String(s)]), 'action.default_icon needs 16/32/48/64')

  const bg = manifest.background || {}
  check(typeof bg.service_worker === 'string' && bg.service_worker.endsWith('.js'), 'background.service_worker must be a JS file')
  check(bg.scripts === undefined, 'MV3 background must use service_worker, not scripts')
  if (bg.service_worker) {
    const full = extensionPath(bg.service_worker, 'background.service_worker')
    if (full) read(full, 'background.service_worker')
  }
  check(manifest.content_scripts === undefined, 'connect.js is injected on demand; content_scripts should stay empty')

  const command = manifest.commands && manifest.commands._execute_action
  check(!!command, 'commands._execute_action is required for the keyboard shortcut')
  if (command) {
    const key = command.suggested_key && command.suggested_key.default
    check(typeof key === 'string' && /Alt\+Shift\+L$/i.test(key), `_execute_action shortcut should end with Alt+Shift+L (got ${key || 'none'})`)
    const mac = command.suggested_key && command.suggested_key.mac
    check(typeof mac === 'string' && /(MacCtrl|Command|Alt|Ctrl)/.test(mac), '_execute_action mac shortcut is missing')
  }

  // ---------- popup.html ----------
  if (popupBuf) {
    const html = popupBuf.toString('utf8')
    check(/<script\s+[^>]*src="popup\.js"/.test(html), 'popup.html must load popup.js')
    check(/<link\s+[^>]*rel="stylesheet"[^>]*href="popup\.css"/.test(html), 'popup.html must load popup.css')
    check(!/<script(?![^>]*\bsrc=)[^>]*>/i.test(html), 'popup.html must not contain inline scripts')
    check(!/\son[a-z]+\s*=/i.test(html), 'popup.html must not contain inline event handlers')
    check(!/<(?:script|link|img|iframe|object|embed)\b[^>]*(?:src|href)=["']https?:\/\//i.test(html), 'popup.html must not reference remote URLs')
    for (const m of html.matchAll(/(?:src|href)="([^"]+)"/g)) {
      const ref = m[1]
      if (/^(#|data:|https?:)/i.test(ref)) continue
      const full = extensionPath(ref.replace(/^\.\//, ''), `popup.html reference ${ref}`)
      if (full) read(full, `popup.html reference ${ref}`)
    }
    const ids = new Set([...html.matchAll(/\bid="([^"]+)"/g)].map(m => m[1]))
    const js = readFileSync(join(ext, 'popup.js'), 'utf8')
    for (const m of js.matchAll(/\$\('([^']+)'\)/g)) {
      check(ids.has(m[1]), `popup.js references missing element id="${m[1]}"`)
    }
  }

  // ---------- JS syntax / constraints ----------
  const jsFiles = ['background.js', 'connect.js', 'popup.js']
  for (const file of jsFiles) {
    const full = join(ext, file)
    const buf = read(full, file)
    if (!buf) continue
    const src = buf.toString('utf8')
    check(!src.includes('\u2014'), `${file} contains an em dash (not allowed in UI copy)`)
    check(!/\beval\s*\(|new\s+Function\s*\(/.test(src), `${file} uses eval/new Function`)
    const res = spawnSync(process.execPath, ['--check', full], { encoding: 'utf8' })
    check(res.status === 0, `${file} failed syntax check: ${(res.stderr || '').trim()}`)
  }
  for (const file of ['popup.html', 'popup.css']) {
    const buf = read(join(ext, file), file)
    if (buf) check(!buf.toString('utf8').includes('\u2014'), `${file} contains an em dash (not allowed in UI copy)`)
  }

  // popup.css should stay local and avoid remote asset loads.
  const css = read(join(ext, 'popup.css'), 'popup.css')
  if (css) {
    const src = css.toString('utf8')
    check(!/@import\b/i.test(src), 'popup.css must not @import remote styles')
    check(!/url\(\s*['"]?https?:/i.test(src), 'popup.css must not load remote URLs')
    check(!/expression\s*\(/i.test(src), 'popup.css must not use expression()')
  }

  notes.push(`extension ${manifest.name} ${manifest.version}`)
  notes.push(`${Object.keys(expectedIcons).length} icons, ${jsFiles.length} scripts`)
}

if (errors.length) {
  console.error(`Safari extension validation failed (${errors.length}):`)
  for (const e of errors) console.error(`  - ${e}`)
  process.exit(1)
}
console.log(`Safari extension validation passed: ${notes.join(', ')}`)
