import { execFileSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('../', import.meta.url))
const semver = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/

// Cargo, not a website constant, owns the public Ebo version.
export function releaseInfo() {
  const call = (program, args) => execFileSync(program, args, { cwd: root, encoding: 'utf8' }).trim()
  const metadata = JSON.parse(call('cargo', ['metadata', '--no-deps', '--format-version', '1', '--locked', '--offline']))
  const cli = metadata.packages.find((pkg) => pkg.name === 'ebo-cli')
  if (!cli || !semver.test(cli.version)) throw Error('Missing valid Ebo workspace version')
  if (metadata.packages.some((pkg) => metadata.workspace_members.includes(pkg.id) && pkg.version !== cli.version))
    throw Error('Ebo workspace package versions disagree')
  const revision = call('git', ['rev-parse', 'HEAD'])
  if (!/^[0-9a-f]{40}$/.test(revision)) throw Error('Invalid Ebo source revision')
  const dirty = call('git', ['status', '--porcelain', '--untracked-files=normal']) !== ''
  const tags = call('git', ['tag', '--points-at', 'HEAD']).split('\n')
  const tagged = tags.includes('v' + cli.version) && !dirty
  if (process.env.GITHUB_REF_TYPE === 'tag' && process.env.GITHUB_REF_NAME !== 'v' + cli.version)
    throw Error('Ebo tag must match workspace version')
  return { version: cli.version, revision, channel: tagged ? 'tagged' : 'development', dirty }
}
