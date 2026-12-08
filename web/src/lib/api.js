// Access token lives only in memory; the refresh token is an httpOnly cookie the page cannot read.
let accessToken = null
let expiresAt = 0
let refreshing = null
let onExpired = () => {}

export function setExpiredHandler(fn) {
  onExpired = fn
}

export function setAuth(data) {
  accessToken = data.accessToken
  expiresAt = Date.now() + data.expiresIn * 1000
}

export function clearAuth() {
  accessToken = null
  expiresAt = 0
}

async function call(method, path, body) {
  const headers = { 'Content-Type': 'application/json' }
  if (accessToken) headers.Authorization = `Bearer ${accessToken}`
  return fetch(path, { method, headers, credentials: 'same-origin', body: body === undefined ? undefined : JSON.stringify(body) })
}

async function parse(res) {
  if (res.status === 204) return null
  const data = await res.json().catch(() => ({}))
  if (!res.ok) throw new Error(data.error || `Request failed (${res.status})`)
  return data
}

/** Rotates the refresh cookie and returns a fresh access token. Concurrent callers share one request. */
export function refresh() {
  refreshing ??= call('POST', '/api/auth/refresh')
    .then(parse)
    .then((data) => {
      setAuth(data)
      return data
    })
    .finally(() => (refreshing = null))
  return refreshing
}

/** Authenticated request. Refreshes only when used, so an idle session expires on the server. */
export async function api(method, path, body) {
  try {
    if (accessToken && Date.now() > expiresAt - 15000) await refresh()
    let res = await call(method, path, body)
    if (res.status === 401 && accessToken) {
      await refresh()
      res = await call(method, path, body)
    }
    if (res.status === 401) throw new Error('Session expired')
    return parse(res)
  } catch (err) {
    if (err.message === 'Session expired' || err.message === 'session expired' || err.message === 'no session') {
      clearAuth()
      onExpired()
    }
    throw err
  }
}

/** Unauthenticated request (login, setup, reset). */
export async function publicApi(method, path, body) {
  return parse(await call(method, path, body))
}
