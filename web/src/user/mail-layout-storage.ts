import type { LayoutStorage } from 'react-resizable-panels'

const PANEL_IDS = ['mail-folders', 'mail-messages', 'mail-reader']

/** Browser-only layout preferences; storage denial must never block access to mail. */
export const mailLayoutStorage: LayoutStorage = {
  getItem(key) {
    try {
      const raw = localStorage.getItem(key)
      if (!raw) return null
      const value: unknown = JSON.parse(raw)
      if (!value || typeof value !== 'object' || Array.isArray(value)) return null
      const layout = value as Record<string, unknown>
      if (Object.keys(layout).length !== PANEL_IDS.length) return null
      let total = 0
      for (const id of PANEL_IDS) {
        const size = layout[id]
        if (typeof size !== 'number' || !Number.isFinite(size) || size < 0 || size > 100)
          return null
        total += size
      }
      return Math.abs(total - 100) < 0.1 ? raw : null
    } catch {
      return null
    }
  },
  setItem(key, value) {
    try {
      localStorage.setItem(key, value)
    } catch {
      // Resizing remains usable when browser storage is unavailable or full.
    }
  },
}
