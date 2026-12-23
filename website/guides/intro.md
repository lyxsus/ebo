# Your first query

Ada likes maps. A shelf holds an atlas and a songbook. Which book should we suggest, and what fact would change the answer?

## Find one book

Press **Run**. Look for the line that begins with `?book`.

```ebo
...std::rdf::prelude.
:: = <https://example.org/books/>.
shelf = graph {
    ada likes maps.
    atlas topic maps.
    songs topic music.
}.
picks = pattern(?book) {
    ada likes ?topic.
    ?book topic ?topic.
}.
books = match(snapshot(shelf), picks).
```

You should see **one row**, `?book = ::atlas`. The atlas and Ada share `maps`.

Read the program from the middle out. A **graph** holds facts. Read each as a short sentence, like “Ada likes maps.” A **pattern** describes the sentences you need to find. A name starting with `?` is a place to fill in.

The same `?topic` appears twice. Once Ada’s fact fills it with `maps`, the book has to use `maps` too. The header `pattern(?book)` asks to see just the book.

At the bottom, `snapshot(shelf)` fixes the view of the facts, and `match` finds the answers in that view. The first line opens the [RDF prelude](std.html#std-rdf), which supplies these functions. Then `::` gives the short names a shared [vocabulary](data.html). Nothing is downloaded.

> **Your turn.** Change only the first fact to `ada likes music.` and run again. You should get `songs`. Use **Reset** to undo the experiment.

## Give the atlas a second topic

Now the atlas covers the history of maps **and** music. Toggle Ada’s interests below. Watch the number of paths to the atlas.

<!--visual:books-->

## Ask why

Here’s the complete two-interest version. Commas add values. The last line asks the engine to explain one particular book.

```ebo
...std::rdf::prelude.
:: = <https://example.org/books/>.
shelf = graph {
    ada { likes maps, music }.
    atlas { topic maps, music }.
    songs topic music.
}.
picks = pattern(?book) {
    ada likes ?topic.
    ?book topic ?topic.
}.
books = match(snapshot(shelf), picks).
why(books, book: ::atlas).
```

**Two books, three witnesses.** A witness is one way to fill in the pattern. The atlas has a match through maps and another through music. The songbook has just music. Ebo keeps both reasons for the atlas even though the book appears once.

> **Make a prediction.** Replace `book: atlas` with `book: songs`. The list of books stays the same. The explanation now has a single witness.

## Why choose the output columns?

A reading list needs one entry per book. A librarian studying subject coverage might want each book–topic combination. If the engine always returned every variable, a second topic would duplicate the book on the reading list. If it discarded every hidden variable, Ada couldn’t ask why.

[Compare those two questions](patterns.html) or [see what a fact contains](data.html). You can keep learning here without opening a terminal.
