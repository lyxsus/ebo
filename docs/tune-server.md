# Name a tune on the CPU and GPU

Hum a few notes to a server and it names the melody. The key does not matter
and a wrong note is fine.

```sh
curl --noproxy '*' http://127.0.0.1:8080/tune/A-A-Bb-C-C-Bb-A-G
```

```json
{"device":"metal","endMs":738,"matched":8,"notes":8,"semitones":5,"startMs":405,"tune":"Ode to Joy","worker":1}
```

Each request runs on its own worker, up to eight at a time. The CPU reads the
notes and the songbook. With `--metal`, the GPU then compares the phrase with every place in
every song, in all twelve keys at once. The CPU picks the winner.

## The Ebo program

This is the whole computation. It is an ordinary function with no threads,
queues or device calls in it. Press **Run** to try it in the browser, where
`contract` runs on the CPU. The phrase is Ode to Joy moved up to F major, so
`semitones` is 5.

```ebo checked none result
...std::prelude.
...std::text.
...std::collections.
...std::tensor::prelude.
...std::rdf::prelude.
:: = <urn:songbook:>.

songbook = graph {
    ode { title "Ode to Joy"; melody "E E F G G F E D C C D E E D D" }.
    elise { title "Für Elise"; melody "E Eb E Eb E B D C A C E A B" }.
    twinkle { title "Twinkle, Twinkle, Little Star"; melody "C C G G A A G F F E E D D C" }.
}.
songs = pattern(?song) {
    ?song melody ?notes.
}.

# The twelve notes of an octave, counted up from C. Raising B wraps back to C.
names = ["C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B"].
octave = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11].
pitch(name) = [note for note in octave if names[note] == name][0].
raise(note, steps) = if(note + steps < 12, note + steps, note + steps - 12).
top(counts) = sortOrder([-n for n in counts])[0].

# Five to twelve notes. The path never becomes Ebo source.
valid(path: String) = std::regex::matchesRegex(
    path,
    "^([CDEFGAB]|[DEGAB]b)(-([CDEFGAB]|[DEGAB]b)){4,11}$"
).

answer(path: String) = {
    # CPU: read the notes, then list every place in the songbook they could fit.
    heard = map(
        pitch,
        split(require(valid(path), path, message: "expected notes"), "-")
    ).
    beats = take(octave, count(heard)).
    book = [
        (
            title: unique(songbook[row::fields::song]::title),
            notes: map(pitch, split(unique(songbook[row::fields::song]::melody), " "))
        ) for row in rowRecords(match(snapshot(songbook), songs))
    ].
    places = [
        (
            title: song::title,
            start: start,
            notes: [song::notes[start + beat] for beat in beats]
        ) for song in book for start in octave if start + count(heard) <= count(song::notes)
    ].

    # Two yes/no tables share the axis "this note on this beat".
    axis = [
        concat(names[note], " on beat ", std::json::toJson(beat + 1)) for beat in beats for note in octave
    ].
    mark(notes) = [notes[beat] == note for beat in beats for note in octave].
    sung = weighted(
        octave,
        axis,
        [mark([raise(n, key) for n in heard]) for key in octave],
        Boolean
    ).
    labels = [
        concat(place::title, " from note ", std::json::toJson(place::start + 1)) for place in places
    ].
    written = weighted(labels, axis, [mark(place::notes) for place in places], Boolean).

    # GPU: count agreeing notes for all twelve keys at every place at once.
    agree = values(contract(sung, transpose(written), Natural)).

    # CPU: keep the best place for each key, then the best key.
    best = map(top, agree).
    key = top([agree[k][best[k]] for k in octave]).
    place = places[best[key]].
    (
        tune: place::title,
        matched: agree[key][best[key]],
        notes: count(heard),
        semitones: raise(0, 12 - key)
    )
}.

result = answer("A-A-Bb-C-C-Bb-A-G").
```

The interesting step is `contract`. Both tables have a column for each note
on each beat, such as "G on beat 4". A cell is true where that note sounds.
`sung` has one row per key and `written` has one row per place a phrase can
start. Joining them counts the beats that agree. An eight-note phrase fills a
table with 12 rows for keys and 96 columns.

Try `"C-C-G-G-A-Bb-G"`. One note is wrong and Twinkle still wins with six of
seven.

## Run the server

On a Mac with Metal, start it from the repository root. It accepts 16
connections and then exits.

```sh
cargo run --release --locked -p ebo-cli --bin ebo-http -- --async --tunes --metal --workers 4 8080 16
```

Leave out `--metal` on any other machine. The matching then runs on the CPU
and replies say `"device":"cpu"`. `--workers` takes 1 to 8 and defaults to 4.

After the address appears, send four requests together from another terminal.

```sh
for notes in E-E-F-G-G-F-E-D A-A-Bb-C-C-Bb-A-G C-C-G-G-A-Bb-G B-D-C-A-C-E; do
  curl --noproxy '*' -s "http://127.0.0.1:8080/tune/$notes" &
done
wait
```

Look at `worker`, `startMs` and `endMs` in the replies. The times share one
clock that starts with the server. Overlapping intervals on different workers
are requests that were in progress at the same time. One round of four gave
these times with Metal on an Apple M2 Pro.

| Tune | Worker | Start | End |
| --- | --- | --- | --- |
| Ode to Joy | 2 | 755 ms | 816 ms |
| Ode to Joy, in F major | 3 | 757 ms | 819 ms |
| Twinkle, one wrong note | 0 | 758 ms | 819 ms |
| Für Elise | 1 | 760 ms | 817 ms |

The first request after startup took longer, 333 ms, while Metal started up.

Send 5 to 12 notes separated by dashes. Write black keys as flats: `Db`, `Eb`,
`Gb`, `Ab` and `Bb`. Other input returns 400. If fewer than three notes in four
agree, the server returns 404 with `no tune comes close`.

## Follow one request

1. The [reactor](../crates/ebo-cli/src/bin/ebo-http/reactor.rs) reads sockets on
   one thread. [server.ebo](../integration/http/server.ebo) parses the request and
   [tunes-server.ebo](../integration/http/tunes-server.ebo) checks the notes.
2. A free worker takes the job. Each worker has its own thread, its own copy of
   [tunes.ebo](../integration/http/tunes.ebo) and its own Metal queue. If all are
   busy, the request waits its turn while the reactor keeps serving others.
3. The worker calls `answer`. Reading, table building and ranking use that
   thread's CPU time. `contract` goes to the GPU and the worker waits for it.
4. The reactor passes the result to `resume` in Ebo, which writes the reply.

## What runs in parallel

Workers run Ebo at the same time on separate CPU cores, and each can have GPU
work outstanding. The GPU decides whether to run those kernels together or in
turn, and the reply does not tell you which it did.

This example teaches the shape of such a server. It will not show a GPU speedup,
because Ebo repeats every GPU product on the CPU and compares the two before
using it. The tables here are also small.

The [transport limits](http-server.md#limits) apply: loopback only, no
authentication and at most 16 open connections. A request has 15 seconds,
including its wait for a worker, and then gets 504. The worker still finishes
that job.

## Verify

```sh
target/debug/ebo test integration/http/tunes.ebo
target/debug/ebo test integration/http/tunes-server.ebo
cargo test --locked -p ebo-cli --bin ebo-http tune
# Requires a Mac with Metal
cargo test --locked -p ebo-cli --bin ebo-http tune -- --include-ignored
```

The overlap test holds three workers right after their product until all three
have arrived. It also asks for `/health` while they wait. A server that handled
requests one after another would fail it.
