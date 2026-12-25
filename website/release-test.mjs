import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { releaseInfo } from './release.mjs'
import { siteShell } from './site-shell.mjs'

const release = releaseInfo()
const shell = siteShell({
  github: 'https://github.com/lyxsus/ebo',
  analytics: '',
  hasBlog: true,
  release,
})
const html = shell('contact', 'Contact', readFileSync('contact.html', 'utf8'), 'Contact Ebo')
assert(html.includes('name="ebo-version" content="' + release.version + '"'))
assert(html.includes('v' + release.version + ' · ' + release.channel))
assert(html.includes('/commit/' + release.revision))
assert(html.includes('https://lyxsus.github.io/ebo/contact.html'))
assert(html.includes('class="nav-contact" href="contact.html" aria-current="page"'))
assert(!html.includes('class="nav-overview" href="overview.html" aria-current="page"'))
assert(html.includes('mailto:lyxsus@gmail.com'))
assert(html.includes('Sergei Antoninko'))
assert.equal((html.match(/<h1[ >]/g) || []).length, 1)
console.log(`Contact and release metadata checked against Ebo ${release.version} (${release.channel}).`)
