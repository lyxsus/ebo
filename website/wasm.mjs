import { readFileSync, cpSync, mkdirSync, writeFileSync, copyFileSync } from 'node:fs'
import { execFileSync } from 'node:child_process'
import { releaseInfo } from './release.mjs'
const { version } = releaseInfo()
const prefix = 'ebo'
mkdirSync('.wasm', { recursive: true })
cpSync('../crates/ebo-cli/src/results', '.wasm/results', { recursive: true })
copyFileSync('../crates/ebo-cli/src/results.rs', '.wasm/results/mod.rs')
// Use the real server's private Session and document handlers, replacing
// threaded stdio with an in-process browser adapter in this build only.
cpSync('../crates/ebo-lsp/src', '.wasm/server', { recursive: true })
writeFileSync(
  '.wasm/server/lib.rs',
  readFileSync('../crates/ebo-lsp/src/lib.rs', 'utf8') + '\ninclude!("../../server.rs");\n',
)
copyFileSync('../Cargo.lock', '.wasm/Cargo.lock')
writeFileSync(
  '.wasm/Cargo.toml',
  `[workspace]
[package]
name="ebo-web"
version="${version}"
edition="2024"
[lib]
name="ebo_server"
path="server/lib.rs"
crate-type=["cdylib"]
[[bin]]
name="ebo-web"
path="../play.rs"
[profile.release]
strip=true
opt-level="s"
[dependencies]
serde_json="1"
lsp-types="0.97"
lsp-server="0.10"
url="2"
` +
    ['analysis', 'runtime', 'code', 'core', 'syntax', 'modules', 'data', 'skill', 'binary']
      .map((k) => `ebo_${k}={package="${prefix}-${k}",path="../../crates/${prefix}-${k}"}\n`)
      .join(''),
)
execFileSync(
  'cargo',
  ['build', '--manifest-path', '.wasm/Cargo.toml', '--target', 'wasm32-wasip1', '--release'],
  {
    stdio: 'inherit',
    env: {
      ...process.env,
      // Validation recurses through nested shapes, past the default 1 MiB.
      RUSTFLAGS:
        '-C link-arg=-zstack-size=16777216 --remap-path-prefix=' +
        process.env.HOME +
        '=/home --remap-path-prefix=' +
        process.cwd().split('/website')[0] +
        '=/ebo',
    },
  },
)
mkdirSync('dist', { recursive: true })
copyFileSync('.wasm/target/wasm32-wasip1/release/ebo-web.wasm', 'dist/ebo.wasm')
copyFileSync('.wasm/target/wasm32-wasip1/release/ebo_server.wasm', 'dist/ebo-lsp.wasm')
