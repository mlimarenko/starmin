import { describe, expect, it } from 'vitest'

import type { Folder } from './mail-api'
import { buildFolderForest, folderPathLabel, localizedFolders } from './mail-folder-tree'
import { translate } from '@/i18n'

function folder(id: string, name: string, parent_id: string | null = null, unread = 0): Folder {
  return { id, name, parent_id, unread, total: 0 }
}

describe('folder forest', () => {
  it('localizes system roles without renaming custom folders or mutating server data', () => {
    const source: Folder[] = [
      { ...folder('i', 'INBOX'), role: 'inbox' },
      { ...folder('s', 'Server sent'), role: 'sent' },
      folder('c', 'My project', 'i', 3),
      { ...folder('u', 'Unknown role'), role: 'future-role' },
    ]
    const localized = localizedFolders(source, (key) => translate('ru', key))
    expect(localized.map((item) => item.name)).toEqual([
      'Входящие',
      'Отправленные',
      'My project',
      'Unknown role',
    ])
    expect(localized.map((item) => item.id)).toEqual(source.map((item) => item.id))
    expect(folderPathLabel(buildFolderForest(localized).byId.get('c')!)).toBe(
      'Входящие / My project',
    )
    expect(source[0].name).toBe('INBOX')
    expect(localized[2]).toEqual(source[2])
  })
  it('nests an opaque-id child presented before its parent and keeps input order stable', () => {
    const forest = buildFolderForest([
      folder('b2', 'Child', 'z9'),
      folder('z9', 'Parent'),
      folder('b2', 'Duplicate ignored'),
    ])
    expect(forest.roots.map((node) => node.folder.id)).toEqual(['z9'])
    expect(forest.nodes.map((node) => node.folder.id)).toEqual(['z9', 'b2'])
    expect(forest.byId.get('b2')!.ancestors).toEqual(['z9'])
    expect(folderPathLabel(forest.byId.get('b2')!)).toBe('Parent / Child')
    expect(forest.byId.get('b2')!.folder.name).toBe('Child')
  })

  it('preserves every unread count and never rewrites the native folder', () => {
    const parent = folder('p', 'Parent', null, 4)
    const child = folder('c', 'Child', 'p', 9)
    const forest = buildFolderForest([parent, child])
    expect(forest.byId.get('p')!.folder).toBe(parent)
    expect(forest.byId.get('c')!.folder).toBe(child)
    expect(forest.nodes.map((node) => node.folder.unread)).toEqual([4, 9])
  })

  it('shows a missing parent as a detached root without hiding the folder', () => {
    const forest = buildFolderForest([folder('a', 'Orphan', 'gone'), folder('b', 'Sibling')])
    expect(forest.roots.map((node) => node.folder.id)).toEqual(['a', 'b'])
    expect(forest.byId.get('a')!.orphan).toBe(true)
    expect(forest.byId.get('b')!.orphan).toBe(false)
    expect(forest.nodes).toHaveLength(2)
  })

  it('terminates a multi-node parent cycle and surfaces each member once as a root', () => {
    const forest = buildFolderForest([
      folder('a', 'A', 'b'),
      folder('b', 'B', 'a'),
      folder('c', 'C', 'a'),
    ])
    expect(forest.roots.map((node) => node.folder.id)).toEqual(['a', 'b'])
    expect(forest.nodes.map((node) => node.folder.id)).toEqual(['a', 'c', 'b'])
    expect(forest.byId.get('a')!.cycle).toBe(true)
    expect(forest.byId.get('b')!.cycle).toBe(true)
    expect(forest.byId.get('c')!.cycle).toBe(false)
    expect(folderPathLabel(forest.byId.get('c')!)).toBe('A / C')
  })

  it('treats a self-link as a detached root rather than a cycle that hides it', () => {
    const forest = buildFolderForest([folder('a', 'Self', 'a')])
    expect(forest.roots.map((node) => node.folder.id)).toEqual(['a'])
    expect(forest.nodes).toHaveLength(1)
    expect(forest.byId.get('a')!.cycle).toBe(true)
    expect(forest.byId.get('a')!.orphan).toBe(false)
  })

  it('chains a deep child-before-parent input into one path and one node per id', () => {
    const forest = buildFolderForest([
      folder('c', 'C', 'b'),
      folder('b', 'B', 'a'),
      folder('a', 'A'),
    ])
    expect(forest.nodes.map((node) => node.folder.id)).toEqual(['a', 'b', 'c'])
    expect(forest.nodes.map((node) => node.depth)).toEqual([0, 1, 2])
    expect(folderPathLabel(forest.byId.get('c')!)).toBe('A / B / C')
    expect(new Set(forest.nodes.map((node) => node.folder.id)).size).toBe(forest.nodes.length)
  })

  it('keeps equal names in stable order and returns an empty forest for no folders', () => {
    const names = buildFolderForest([folder('a', 'Same'), folder('b', 'Same')])
    expect(names.nodes.map((node) => node.folder.name)).toEqual(['Same', 'Same'])
    const empty = buildFolderForest([])
    expect(empty.roots).toEqual([])
    expect(empty.nodes).toEqual([])
  })
})
