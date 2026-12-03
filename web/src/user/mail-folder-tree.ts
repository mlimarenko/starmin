import type { Folder } from './mail-api'

/** Separator between folder names on a rendered ancestry path. */
const PATH_SEPARATOR = ' / '
const STANDARD_FOLDER_ROLES = new Set(['inbox', 'sent', 'drafts', 'trash', 'junk', 'archive'])

/** Translate system roles for display without changing ids or custom folder names. */
export function localizedFolders(folders: readonly Folder[], t: (key: string) => string): Folder[] {
  return folders.map((folder) => ({
    ...folder,
    name:
      folder.role && STANDARD_FOLDER_ROLES.has(folder.role)
        ? t(`personalMail.folders.${folder.role}`)
        : folder.name,
  }))
}

/**
 * One native folder in the rendered hierarchy. The folder itself, its native id
 * and its unread count are never rewritten; only the tree position is derived.
 */
export interface FolderNode {
  folder: Folder
  /** Zero for a root, one more per real ancestor. */
  depth: number
  /** Native ids from the topmost real ancestor to the direct parent. */
  ancestors: string[]
  /** Names from the topmost real ancestor to this folder. */
  path: string[]
  /** The declared parent_id names no folder in the input. */
  orphan: boolean
  /** The folder lies on a parent cycle (including a self-link) and is shown detached. */
  cycle: boolean
  children: FolderNode[]
}

export interface FolderForest {
  /** Nodes with no usable native parent, in input order, each expanded depth-first. */
  roots: FolderNode[]
  /** Every distinct native folder exactly once, parents before their children. */
  nodes: FolderNode[]
  byId: Map<string, FolderNode>
}

/** Human-readable ancestry for a picker, so same-name children stay unambiguous. */
export function folderPathLabel(node: FolderNode): string {
  return node.path.join(PATH_SEPARATOR)
}

/**
 * Project the flat native folder list into one hierarchy for every caller.
 *
 * A folder whose `parent_id` names another folder in the set is nested under it,
 * regardless of input order. A folder whose parent is missing, absent, itself or
 * caught in a multi-node cycle becomes a detached root: the folder and its mail
 * stay reachable rather than being silently hidden, and no ancestry is invented.
 * Duplicate native ids collapse to the first occurrence so every id renders once.
 */
export function buildFolderForest(folders: readonly Folder[]): FolderForest {
  const byId = new Map<string, FolderNode>()
  const order: FolderNode[] = []
  for (const folder of folders) {
    if (byId.has(folder.id)) continue
    const node: FolderNode = {
      folder,
      depth: 0,
      ancestors: [],
      path: [folder.name],
      orphan: false,
      // A folder that names itself as its parent is a detached root, not a child.
      cycle: folder.parent_id === folder.id,
      children: [],
    }
    byId.set(folder.id, node)
    order.push(node)
  }

  // A declared parent is usable only when it names a different folder in this set.
  const parentOf = (node: FolderNode): string | null => {
    const parent = node.folder.parent_id
    if (!parent || parent === node.folder.id || !byId.has(parent)) return null
    return parent
  }

  // Detect multi-node cycles iteratively. State 1 marks the current walk, state 2
  // a finished chain, so shared ancestors are never re-walked and a cycle cannot
  // loop forever. Cycle members are surfaced as roots instead of an invented order.
  const state = new Map<string, 1 | 2>()
  for (const start of order) {
    if (state.has(start.folder.id)) continue
    const walk: FolderNode[] = []
    let node: FolderNode | undefined = start
    while (node && !state.has(node.folder.id)) {
      state.set(node.folder.id, 1)
      walk.push(node)
      const parent = parentOf(node)
      const next = parent ? byId.get(parent) : undefined
      if (next && state.get(next.folder.id) === 1) {
        // `next` is on the current walk; everything from it onward forms a cycle.
        const target = next.folder.id
        const from = walk.findIndex((item) => item.folder.id === target)
        for (let index = from; index < walk.length; index += 1) walk[index].cycle = true
        node = undefined
      } else {
        node = next
      }
    }
    for (const item of walk) state.set(item.folder.id, 2)
  }

  const roots: FolderNode[] = []
  const childrenOf = new Map<string, FolderNode[]>()
  for (const node of order) {
    const parent = node.cycle ? null : parentOf(node)
    if (!parent) {
      const declared = node.folder.parent_id
      node.orphan =
        !node.cycle && declared != null && declared !== node.folder.id && !byId.has(declared)
      roots.push(node)
      continue
    }
    const siblings = childrenOf.get(parent)
    if (siblings) siblings.push(node)
    else childrenOf.set(parent, [node])
  }

  // Depth-first pre-order without recursion: arbitrary depth cannot overflow the
  // stack, and every node is appended exactly once.
  const nodes: FolderNode[] = []
  const stack: { node: FolderNode; depth: number; ancestors: string[] }[] = []
  for (let index = roots.length - 1; index >= 0; index -= 1)
    stack.push({ node: roots[index], depth: 0, ancestors: [] })
  while (stack.length > 0) {
    const { node, depth, ancestors } = stack.pop()!
    node.depth = depth
    node.ancestors = ancestors
    node.path = ancestors.map((id) => byId.get(id)!.folder.name).concat(node.folder.name)
    node.children = childrenOf.get(node.folder.id) ?? []
    nodes.push(node)
    for (let index = node.children.length - 1; index >= 0; index -= 1)
      stack.push({
        node: node.children[index],
        depth: depth + 1,
        ancestors: [...ancestors, node.folder.id],
      })
  }

  return { roots, nodes, byId }
}
