import { publicApi, refresh, setAuth, clearAuth, setExpiredHandler } from './api.js'

export const app = $state({ phase: 'loading', needsSetup: false, user: null, toast: null, confirm: null })

/** Styled confirm popup. Resolves true when the user confirms. */
export function ask({ title, message, confirmLabel, danger = false }) {
  app.confirm?.resolve(false)
  return new Promise((resolve) => {
    app.confirm = { title, message, confirmLabel, danger, resolve: (v) => { app.confirm = null; resolve(v) } }
  })
}

let toastTimer
export function toast(message, kind = 'ok') {
  app.toast = { message, kind }
  clearTimeout(toastTimer)
  toastTimer = setTimeout(() => (app.toast = null), 3500)
}

setExpiredHandler(() => {
  if (app.phase === 'app') {
    Object.assign(app, { phase: 'login', user: null })
    toast('Session expired, please sign in again', 'warn')
  }
})

export async function boot() {
  try {
    app.needsSetup = (await publicApi('GET', '/api/auth/status')).needsSetup
  } catch { /* offline */ }
  try {
    app.user = (await refresh()).user
    app.phase = 'app'
  } catch {
    app.phase = 'login'
  }
}

export async function login(username, password, remember) {
  const data = await publicApi('POST', '/api/auth/login', { username, password, remember })
  setAuth(data)
  app.user = data.user
  app.phase = 'app'
}

export async function logout() {
  await publicApi('POST', '/api/auth/logout').catch(() => {})
  clearAuth()
  Object.assign(app, { phase: 'login', user: null })
}

export async function copyText(text) {
  await navigator.clipboard.writeText(text)
  toast('Copied')
}

export async function act(fn) {
  try {
    return await fn()
  } catch (e) {
    toast(e.message, 'error')
  }
}

export const fmt = (ts) => (ts ? new Date(ts * 1000).toLocaleString() : '—')
export const genPassword = () => {
  const a = 'ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789'
  return Array.from(crypto.getRandomValues(new Uint32Array(24)), (n) => a[n % a.length]).join('')
}
