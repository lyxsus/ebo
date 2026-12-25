import { esc } from './library.mjs'

export function siteShell({ github, analytics, hasBlog, release }) {
  return function shell(key, title, body, description) {
    const hasViz = body.includes('data-scene=')
    const hasGrammar = body.includes('data-grammar=')
    const hasEditors = body.includes('data-program=') || key === 'playground'
    const nav = (url, label, show) =>
      `<a class="nav-${url}" href="${url}.html"${show ? ' aria-current="page"' : ''}>${label}</a>`
    const canonical = 'https://lyxsus.github.io/ebo/' + (key === 'index' ? '' : key + '.html')
    return `<!doctype html>
<html lang="en">
<head>
<meta charset="UTF-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>${esc(title)} · Ebo</title>
<meta name="description" content="${esc(description)}"><meta name="ebo-version" content="${esc(release.version)}"><link rel="canonical" href="${canonical}">
<meta property="og:title" content="${esc(title)} · Ebo"><meta property="og:description" content="${esc(description)}">
<link rel="icon" href="favicon.ico" sizes="16x16 32x32 48x48"><link rel="icon" href="mark.svg" type="image/svg+xml" sizes="any"><link rel="preload" as="font" type="font/woff2" href="dm-sans-normal.woff2" crossorigin>
<script>let t;try{t=localStorage.getItem('theme')}catch{}document.documentElement.dataset.theme=t||(matchMedia('(prefers-color-scheme: dark)').matches?'dark':'light')</script>
<link rel="stylesheet" href="style.css"><link rel="stylesheet" href="visuals.css">
${hasViz ? '<script defer src="visual-data.js"></script>' : ''}
<script defer src="app.js"></script>
${hasGrammar ? '<script defer src="grammar.js"></script>' : ''}
${analytics}
${hasEditors ? '<script defer src="samples.js"></script>' + (key === 'playground' ? '<script defer src="lessons.js"></script>' : '') + '<script defer src="play.js"></script>' : ''}
</head>
<body>
<a class="skip" href="#main">Skip to content</a>
<header><nav aria-label="Main">
<a class="brand" href="index.html"><img width="32" height="32" src="mark.svg" alt="">Ebo</a>
${nav('overview', 'Docs', !/^(index|contact|playground|examples|visuals|functions|programs|blog(-.*)?)$/.test(key))}
${nav('examples', 'Examples', ['examples', 'visuals', 'programs'].includes(key))}
${nav('functions', 'Functions', key === 'functions')}
${nav('playground', 'Playground', key === 'playground')}
${hasBlog ? nav('blog', 'Blog', /^blog(-|$)/.test(key)) : ''}
${nav('contact', 'Contact', key === 'contact')}
<button id="find" aria-label="Search documentation" aria-haspopup="dialog"><svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="10" cy="10" r="6.5"/><path d="m15 15 6 6"/></svg><span>Search</span><kbd>/</kbd></button>
<a class="github" href="${github}">GitHub ↗</a>
<button id="theme" aria-label="Toggle theme"><svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="8.5"/><path fill="currentColor" d="M12 4a8 8 0 0 0 0 16Z"/></svg></button>
</nav></header>
<dialog id="search" aria-label="Search documentation"><form method="dialog"><input type="search" placeholder="Search guides, examples and functions" aria-label="Search" autocomplete="off"><button>Close</button></form><div id="found" role="status">Loading index…</div><div id="hits"></div></dialog>
${body}
<footer class="colophon"><span>Ebo <a class="release-version" href="${github}/commit/${release.revision}">v${esc(release.version)} · ${release.channel}</a></span><a href="install.html">Install</a><a href="contact.html">Contact</a><a href="${github}">GitHub ↗</a></footer>
</body></html>`
  }
}
