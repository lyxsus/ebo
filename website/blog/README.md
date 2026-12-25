# Writing a post

Add a Markdown file here. Its name becomes the address, so `introducing-ebo.md` is
published as `blog-introducing-ebo.html`. Start the file with

```text
---
title: Introducing Ebo
date: 2026-12-24
summary: One or two sentences for the list of posts and for search engines.
draft: true
---
```

A draft stays off the site until you delete the `draft` line. The repository is
public, so a draft you push can still be read on GitHub. The Blog link appears
in the menu with the first published post.

To read a draft, run this in `website/` after one `npm run release`, then open
<http://localhost:8080/blog.html>.

```sh
DRAFTS=1 npm run build
python3 -m http.server 8080 --directory dist
```

`DRAFTS=1 npm test` also runs every program in the drafts. A page stays in
`dist` after its post is gone, so start from an empty `dist` before you compare
the site without drafts.

## What a post can contain

| Block | Result |
| --- | --- |
| `ebo` | A complete program with Edit and Run buttons. The tests run it and expect it to succeed. |
| `sh`, `rust`, `json`, `ttl`, `output`, `text` | Highlighted code with a Copy button |
| `chart Caption` | A chart from a [Vega-Lite](https://vega.github.io/vega-lite/) specification, with its data in a table |
| `graph Caption` | Boxes and arrows from a [Graphviz](https://graphviz.org/doc/info/lang.html) graph |

Everything after `chart` or `graph` on the opening line is the caption, which
also describes the figure to a screen reader. Colors follow the site's theme, so
leave them out. Give a graph node or edge `class="strong"` to stress it.

Text, code and figures share one column. Give an HTML element the class
`breakout` to let it use the full width of the page.

`<!--grammar:rank-->`, `<!--grammar:operator-->` and `<!--grammar:self-->` place the
figures of `ebo-reads-itself.md`, in which a reader changes a copy of Ebo's
parser. Their code is in `grammar.mjs` and `grammar.js`, and the Ebo programs that
they run are in `blog/reads-itself/`.

A chart can read a file next to the post with `"data": {"url": "results.csv"}`.
Images work the same way. Put `plot.png` in this folder and write
`![What it shows](blog/plot.png)`. HTML and the
[interactive diagrams](../README.md#editing-the-book) work too. Link to a guide
by its page, such as `proofs.html`, and to a repository file by its path from the
repository root, such as `lean/README.md`.
