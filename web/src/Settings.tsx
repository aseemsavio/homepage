import React, { useCallback, useEffect, useRef, useState } from 'react'
import { api, type ImportDetail, type ImportRow } from './api'
import { Icon } from './icons'

const FORMAT_LABEL: Record<string, string> = {
  netscape_html: 'Netscape HTML',
  pocket_csv: 'Pocket CSV',
  raindrop_csv: 'Raindrop CSV',
  pinboard_json: 'Pinboard JSON',
  linq_json: 'linq archive',
}

const ACTION_OPTIONS: { value: string; label: string }[] = [
  { value: 'skip', label: 'Skip duplicate' },
  { value: 'replace', label: 'Replace existing' },
  { value: 'merge', label: 'Merge with existing' },
  { value: 'import_anyway', label: 'Import anyway' },
]

const DEFAULT_ACTIONS: { value: string; label: string }[] = [
  { value: 'skip', label: 'Skip duplicates' },
  { value: 'replace', label: 'Replace existing' },
  { value: 'merge', label: 'Merge with existing' },
  { value: 'import_anyway', label: 'Import anyway' },
]

function formatLabel(format: string) {
  return FORMAT_LABEL[format] || format
}

function duplicateLabel(kind: string) {
  if (kind === 'exact') return 'Exact URL'
  if (kind === 'normalized') return 'Duplicate URL'
  return 'Earlier in file'
}

function rowStateLabel(row: ImportRow) {
  if (row.status === 'imported') return 'Imported'
  if (row.status === 'skipped') return 'Skipped'
  if (row.status === 'replaced') return 'Replaced'
  if (row.status === 'merged') return 'Merged'
  if (row.status === 'error') return 'Error'
  return ''
}

function RowBadges({ row }: { row: ImportRow }) {
  const state = rowStateLabel(row)
  return (
    <>
      {row.duplicate && <span className="import-badge dup">{duplicateLabel(row.duplicate.kind)}</span>}
      {row.error && <span className="import-badge err">Error</span>}
      {state && <span className="import-badge state">{state}</span>}
      {row.is_unread && <span className="import-badge">Unread</span>}
      {row.is_archived && <span className="import-badge">Archived</span>}
      {row.is_favorite && <span className="import-badge">Favorite</span>}
    </>
  )
}

function Switch({ checked, label, onChange }: { checked: boolean; label: string; onChange: () => void }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      className={`switch ${checked ? 'on' : ''}`}
      onClick={onChange}
    >
      <i />
    </button>
  )
}

export function Settings({ markReadOnOpen, onToggleReadOnOpen, onLibraryChanged, onToast }: {
  markReadOnOpen: boolean
  onToggleReadOnOpen: () => void
  onLibraryChanged: () => Promise<unknown> | void
  onToast?: (message: string) => void
}) {
  const [detail, setDetail] = useState<ImportDetail | null>(null)
  const [loading, setLoading] = useState(true)
  const [busy, setBusy] = useState(false)
  const [dragging, setDragging] = useState(false)
  const [err, setErr] = useState('')
  const [filter, setFilter] = useState<'all' | 'duplicates' | 'errors'>('all')
  const [page, setPage] = useState(1)
  const [defaultAction, setDefaultAction] = useState('skip')
  const [decisions, setDecisions] = useState<Record<string, string>>({})
  const [includeArchived, setIncludeArchived] = useState(true)
  const fileRef = useRef<HTMLInputElement | null>(null)
  const pageSize = 25

  const loadView = useCallback(async (id: string, nextPage: number, nextFilter: 'all' | 'duplicates' | 'errors') => {
    const d = await api.importGet(id, nextPage, pageSize, nextFilter)
    setDetail(d)
    setPage(nextPage)
    setFilter(nextFilter)
  }, [])

  useEffect(() => {
    let live = true
    api.importCurrent()
      .then(r => {
        if (!r.import) return null
        return api.importGet(r.import.id, 1, pageSize, 'all')
      })
      .then(d => {
        if (!live || !d) return
        const active = d.import.status === 'pending_review' || d.import.status === 'processing'
        if (!active) return
        setDetail(d)
        setPage(1)
        setFilter('all')
        if (d.import.status === 'pending_review' && d.import.default_duplicate_action) {
          setDefaultAction(d.import.default_duplicate_action)
        }
      })
      .catch((e: any) => { if (live) setErr(e.message || 'Could not load import state') })
      .finally(() => { if (live) setLoading(false) })
    return () => { live = false }
  }, [])

  const importId = detail?.import.id
  const importStatus = detail?.import.status

  useEffect(() => {
    if (!importId || importStatus !== 'processing') return
    let live = true
    let wasProcessing = true
    const tick = () => {
      api.importGet(importId, page, pageSize, filter)
        .then(d => {
          if (!live) return
          setDetail(d)
          if (d.import.status !== 'processing' && wasProcessing) {
            wasProcessing = false
            onLibraryChanged()
            if (d.import.status === 'completed') onToast?.('Import complete')
            else if (d.import.status === 'failed') onToast?.('Import failed')
          }
        })
        .catch(() => {})
    }
    const timer = window.setInterval(tick, 800)
    return () => { live = false; window.clearInterval(timer) }
  }, [importId, importStatus, page, filter, onLibraryChanged, onToast])

  const uploadFile = async (file: File) => {
    setBusy(true); setErr('')
    try {
      const r = await api.importUpload(file)
      const d = await api.importGet(r.import.id, 1, pageSize, 'all')
      setDetail(d)
      setPage(1)
      setFilter('all')
      setDefaultAction('skip')
      setDecisions({})
    } catch (e: any) {
      setErr(e.message || 'Upload failed')
      if (e.body?.import_id) {
        try {
          const d = await api.importGet(e.body.import_id, 1, pageSize, 'all')
          setDetail(d)
        } catch { /* keep the error visible */ }
      }
    } finally {
      setBusy(false)
      if (fileRef.current) fileRef.current.value = ''
    }
  }

  const startImport = async () => {
    if (!detail) return
    setBusy(true); setErr('')
    try {
      const decisionList = Object.entries(decisions).map(([row_id, action]) => ({ row_id, action }))
      const r = await api.importCommit(detail.import.id, {
        default_duplicate_action: defaultAction,
        decisions: decisionList,
      })
      const d = await api.importGet(r.import.id, page, pageSize, filter)
      setDetail(d)
      setDecisions({})
      onToast?.('Import started')
    } catch (e: any) {
      setErr(e.message || 'Could not start import')
    } finally {
      setBusy(false)
    }
  }

  const cancelImport = async () => {
    if (!detail) return
    setBusy(true); setErr('')
    try {
      await api.importCancel(detail.import.id)
      setDetail(null)
      setDecisions({})
      setPage(1)
      setFilter('all')
    } catch (e: any) {
      setErr(e.message || 'Could not cancel import')
    } finally {
      setBusy(false)
    }
  }

  const resetImport = () => {
    setDetail(null)
    setDecisions({})
    setErr('')
    setPage(1)
    setFilter('all')
  }

  const changeFilter = (next: 'all' | 'duplicates' | 'errors') => {
    if (!detail) return
    loadView(detail.import.id, 1, next).catch((e: any) => setErr(e.message || 'Could not load rows'))
  }

  const changePage = (next: number) => {
    if (!detail) return
    loadView(detail.import.id, next, filter).catch((e: any) => setErr(e.message || 'Could not load rows'))
  }

  const imp = detail?.import
  const isPreview = imp?.status === 'pending_review'

  return (
    <main className="page settings-page">
      <div className="lib-head">
        <h1 className="lib-title">Settings</h1>
      </div>

      <section className="settings-section">
        <h2 className="settings-section-title">Reading</h2>
        <div className="settings-row">
          <span className="settings-row-title">Mark read on open</span>
          <Switch checked={markReadOnOpen} label="Mark read on open" onChange={onToggleReadOnOpen} />
        </div>
      </section>

      <section className="settings-section">
        <h2 className="settings-section-title">Import</h2>

        {!detail && (
          <>
            <input
              ref={fileRef}
              id="import-file"
              aria-label="Import file"
              className="sr-only"
              type="file"
              accept=".html,.htm,.csv,.json,text/html,text/csv,application/json"
              onChange={e => {
                const f = e.target.files?.[0]
                if (f) uploadFile(f)
              }}
            />
            <div
              className={`dropzone ${dragging ? 'over' : ''} ${busy ? 'busy' : ''}`}
              role="button"
              tabIndex={0}
              aria-label="Import file drop zone"
              onClick={() => { if (!busy) fileRef.current?.click() }}
              onKeyDown={e => {
                if ((e.key === 'Enter' || e.key === ' ') && !busy) {
                  e.preventDefault()
                  fileRef.current?.click()
                }
              }}
              onDragOver={e => { e.preventDefault(); if (!busy) setDragging(true) }}
              onDragLeave={e => { if (!e.currentTarget.contains(e.relatedTarget as Node)) setDragging(false) }}
              onDrop={e => {
                e.preventDefault()
                setDragging(false)
                const f = e.dataTransfer.files?.[0]
                if (f && !busy) uploadFile(f)
              }}
            >
              <span className="dropzone-ic"><Icon name="upload" size={20} /></span>
              <span className="dropzone-title">{busy ? 'Reading file' : 'Drop a bookmarks file'}</span>
              <span className="dropzone-sub">HTML, CSV or JSON</span>
            </div>
          </>
        )}

        {err && <div className="error-line" style={{ textAlign: 'left' }}>{err}</div>}
        {loading && <div className="import-loading">Loading</div>}

        {detail && imp && (
          <div className="import-view">
            <div className="import-summary">
              <div className="import-summary-main">
                <b>{imp.filename || 'Imported file'}</b>
                <span>{formatLabel(imp.format)} · {imp.total_rows} rows · {imp.status.replace('_', ' ')}</span>
              </div>
              <div className="import-stats">
                <span><b>{imp.valid_rows}</b> valid</span>
                <span><b>{imp.duplicate_count}</b> duplicates</span>
                <span><b>{imp.error_count}</b> errors</span>
              </div>
            </div>

            {imp.status === 'pending_review' && (
              <div className="import-actions-row">
                <div className="field import-default-action">
                  <label>Duplicates</label>
                  <select
                    className="inp"
                    value={defaultAction}
                    onChange={e => { setDefaultAction(e.target.value); setDecisions({}) }}
                    aria-label="Default duplicate action"
                  >
                    {DEFAULT_ACTIONS.map(o => <option key={o.value} value={o.value}>{o.label}</option>)}
                  </select>
                </div>
                <div className="import-start">
                  <button className="btn primary" onClick={startImport} disabled={busy || imp.valid_rows === 0}>
                    {busy ? 'Starting' : 'Start import'}
                  </button>
                  <button className="btn ghost" onClick={cancelImport} disabled={busy}>Cancel</button>
                </div>
              </div>
            )}

            {imp.status === 'processing' && (
              <div className="import-note">
                <Icon name="activity" size={14} />
                <span>Importing</span>
              </div>
            )}

            {imp.status === 'failed' && (
              <div className="error-line" style={{ textAlign: 'left' }}>
                {imp.last_error || 'Import failed'}
              </div>
            )}

            {imp.status === 'completed' && (
              <div className="import-result">
                <div className="import-stats">
                  <span><b>{imp.imported_count}</b> imported</span>
                  <span><b>{imp.replaced_count}</b> replaced</span>
                  <span><b>{imp.merged_count}</b> merged</span>
                  <span><b>{imp.skipped_count}</b> skipped</span>
                  <span><b>{imp.error_count}</b> errors</span>
                </div>
                <div className="import-result-actions">
                  <button className="btn ghost" onClick={resetImport}>Import another</button>
                  <a className="btn primary" href="/library"><Icon name="grid" size={14} /> Open library</a>
                </div>
              </div>
            )}

            {imp.status === 'cancelled' && (
              <button className="btn ghost" onClick={resetImport}>Back to import</button>
            )}

            {imp.status === 'completed' && imp.error_count > 0 && filter !== 'errors' && (
              <button className="btn ghost import-errors-btn" onClick={() => changeFilter('errors')}>
                Show row errors
              </button>
            )}

            {(isPreview || imp.status === 'processing') && (
              <>
                <div className="import-tabs" role="tablist" aria-label="Preview filter">
                  {(['all', 'duplicates', 'errors'] as const).map(f => (
                    <button
                      key={f}
                      role="tab"
                      aria-selected={filter === f}
                      className={filter === f ? 'on' : ''}
                      onClick={() => changeFilter(f)}
                    >
                      {f === 'all' ? 'All' : f === 'duplicates' ? 'Duplicates' : 'Errors'}
                    </button>
                  ))}
                </div>

                <div className="import-rows" role="table" aria-label="Import preview">
                  <div className="import-row import-row-head" role="row">
                    <span>#</span>
                    <span>Bookmark</span>
                    <span>Folder</span>
                    {isPreview && <span>Action</span>}
                  </div>
                  {detail.rows.map(row => (
                    <div className="import-row" role="row" key={row.id}>
                      <span className="import-row-num">{row.row_number}</span>
                      <div className="import-row-main">
                        <b>{row.title || row.url || 'Untitled'}</b>
                        <span className="import-row-url">{row.url || row.raw_url || ''}</span>
                        <div className="import-row-meta">
                          <RowBadges row={row} />
                          {row.tags.slice(0, 4).map(t => <span className="tag" key={t}>{t}</span>)}
                        </div>
                        {row.duplicate?.title && (
                          <span className="import-dup-title">Matches {row.duplicate.title}</span>
                        )}
                        {row.error && <span className="import-row-error">{row.error}</span>}
                      </div>
                      <span className="import-row-folder">{row.folder_path || 'Home'}</span>
                      {isPreview && (
                        <div className="import-row-action">
                          {row.duplicate ? (
                            <select
                              className="inp"
                              aria-label={`Action for row ${row.row_number}`}
                              value={decisions[row.id] ?? defaultAction}
                              onChange={e => setDecisions(prev => ({ ...prev, [row.id]: e.target.value }))}
                            >
                              {ACTION_OPTIONS.map(o => <option key={o.value} value={o.value}>{o.label}</option>)}
                            </select>
                          ) : (
                            <span className="import-row-state">{row.error ? 'Skipped' : 'Import'}</span>
                          )}
                        </div>
                      )}
                    </div>
                  ))}
                  {detail.rows.length === 0 && <div className="empty-line">No rows</div>}
                </div>

                {(page > 1 || detail.has_more) && (
                  <div className="import-pager">
                    <button className="btn ghost" disabled={page <= 1} onClick={() => changePage(page - 1)}>Previous</button>
                    <span>Page {page} · {detail.total} rows</span>
                    <button className="btn ghost" disabled={!detail.has_more} onClick={() => changePage(page + 1)}>Next</button>
                  </div>
                )}
              </>
            )}
          </div>
        )}
      </section>

      <section className="settings-section">
        <h2 className="settings-section-title">Export</h2>
        <div className="settings-row">
          <span className="settings-row-title">Include archived</span>
          <Switch
            checked={includeArchived}
            label="Include archived"
            onChange={() => setIncludeArchived(v => !v)}
          />
        </div>
        <div className="export-actions">
          <a className="btn" href={api.exportNetscapeUrl(includeArchived)} download>
            <Icon name="bookmark" size={15} /> Bookmarks HTML
          </a>
          <a className="btn" href={api.exportArchiveUrl(includeArchived)} download>
            <Icon name="database" size={15} /> JSON archive
          </a>
        </div>
      </section>
    </main>
  )
}
