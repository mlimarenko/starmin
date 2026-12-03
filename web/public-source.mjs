// Public-source policy: report locations only, never the matching private value.
import { execFileSync } from 'node:child_process'
import { readFileSync, realpathSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

const root = realpathSync(fileURLToPath(new URL('../', import.meta.url)))
const gitConfig = ['-c', `safe.directory=${root}`]
const rules = [
  /https?:\/\/[^\s/"']+\.(?:space|internal|local)(?:[/:]|$)/i,
  /\b(?!(?:SHA|RFC|RUSTSEC|CVE|ISO|PKCS)-)[A-Z]{2,8}-[1-9][0-9]+\b/,
  /\b(?:10\.[0-9]+\.[0-9]+\.[0-9]+|192\.168\.[0-9]+\.[0-9]+|172\.(?:1[6-9]|2[0-9]|3[01])\.[0-9]+\.[0-9]+)\b/,
]

function violations(text, label) {
  const failures = []
  for (const [line, value] of text.split('\n').entries()) {
    if (rules.some((rule) => rule.test(value))) failures.push(`${label}:${line + 1}`)
  }
  return failures
}

let failures = []
if (process.argv.includes('--stdin')) {
  failures = violations(readFileSync(0, 'utf8'), 'stdin')
} else {
  const paths = execFileSync(
    'git',
    [...gitConfig, 'ls-files', '--cached', '--others', '--exclude-standard', '-z'],
    { cwd: root },
  )
    .toString()
    .split('\0')
    .filter(Boolean)
  const deleted = new Set(
    execFileSync('git', [...gitConfig, 'ls-files', '--deleted', '-z'], { cwd: root })
      .toString()
      .split('\0')
      .filter(Boolean),
  )
  for (const path of paths) {
    // A tracked removal is part of the checked working-tree change, not unreadable content.
    if (deleted.has(path)) continue
    const bytes = readFileSync(new URL(path, new URL('../', import.meta.url)))
    if (bytes.includes(0)) continue
    failures.push(...violations(bytes.toString('utf8'), path))
  }
  const defaultRef = execFileSync(
    'git',
    [...gitConfig, 'symbolic-ref', '--quiet', 'refs/remotes/origin/HEAD'],
    { cwd: root },
  )
    .toString()
    .trim()
  const commits = execFileSync(
    'git',
    [...gitConfig, 'log', '--format=%s%n%b', `${defaultRef}..HEAD`],
    {
      cwd: root,
    },
  ).toString()
  failures.push(...violations(commits, 'outgoing-commit-message'))
}

if (failures.length) {
  console.error(
    `Public-source policy rejected ${failures.length} location(s):\n${failures.join('\n')}`,
  )
  process.exitCode = 1
} else {
  console.log('Public-source policy passed')
}
