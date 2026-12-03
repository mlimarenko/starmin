import { useState } from 'react'

import type { SpamDraft } from './spam-editor'

export interface SpamDraftState {
  value: SpamDraft
  set: (value: SpamDraft) => void
}

/** Drafts belong to the visited tab, not to a sheet that disappears when closed. */
export function useSpamDrafts() {
  const [drafts, setDrafts] = useState<Record<string, SpamDraft>>({})
  return (id: string): SpamDraftState => ({
    value: drafts[id] ?? {},
    set: (draft) =>
      setDrafts((previous) => {
        const next = { ...previous }
        if (Object.keys(draft).length) next[id] = draft
        else delete next[id]
        return next
      }),
  })
}
