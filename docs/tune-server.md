# Name a tune on the CPU and GPU

Hum a few notes to a server and it names the melody. The key does not matter.
You may also get a note wrong, skip one or sing one twice.

```sh
curl --noproxy '*' http://127.0.0.1:8080/tune/A-A-Bb-C-C-Bb-A-G-F-F
```

```json
{"compared":13136760,"device":"cpu","endMs":1241,"matched":10,"notes":10,"semitones":5,"startMs":1144,"tune":"Ode to Joy","worker":0}
```

This reply came from a machine without Metal, so `device` is `cpu`.

Each request runs on its own worker, up to eight at a time. The CPU reads the
notes and writes out every way the phrase could have been meant. With
`--metal`, the GPU then compares all of them with every place in a library of
4,010 tunes. That is up to 15.6 million places to
compare for one request. The CPU picks the winner.

Ten of the tunes are real. The other 4,000 are shuffled notes that stand in for
a large library.

## The Ebo program

This is the whole computation. It is an ordinary function with no threads,
queues or device calls in it. Press **Run** to try it in the browser, where
everything runs on the CPU and the library has 503 tunes. The phrase is Ode to
Joy moved up to F major, so `semitones` is 5.

```ebo checked none result
# Name a melody from ten to twelve notes, in any key, forgiving a slip.
...std::prelude.
...std::text.
...std::collections.
...std::nn.
...std::tensor.
...std::rdf::prelude.
{ random, shuffle, substream } = std::random.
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
octave = arange(12).
rest = 12.
pitch(name) = [note for note in octave if names[note] == name][0].
raise(note, steps) = if(note == rest, rest, if(note + steps < 12, note + steps, note + steps - 12)).
fit(notes, size) = take(concat(notes, [rest for i in arange(size)]), size).

# Each note is twelve numbers with a one at its pitch. A rest is all zeros.
sound = tensor(
    "Float32",
    [[if(note == pitch, 1, 0) for pitch in octave] for note in arange(13)]
).
joined(parts) = {
    more(all, i) = concat(all, parts[i + 1]).
    iterate(parts[0], count(parts) - 1, more)
}.

# Three tunes you know and 500 made-up ones per block stand in for a big library.
# Every tune is 24 beats, so a phrase of twelve can start in 13 places.
pub open(blocks) = {
    known = [
        (
            title: unique(songbook[row::fields::song]::title),
            notes: map(pitch, split(unique(songbook[row::fields::song]::melody), " "))
        ) for row in rowRecords(match(snapshot(songbook), songs))
    ].
    scale = concat(octave, octave).
    invented(block) = {
        seed = substream(random(7), block).
        gather(
            sound,
            [
                note for tune in arange(500) for note in shuffle(substream(seed, tune), scale)
            ]
        )
    }.
    real = gather(sound, [note for song in known for note in fit(song::notes, 24)]).
    size = count(known) + 500 * blocks.
    beats = reshape(
        joined(concat([real], map(invented, arange(blocks)))),
        [size, 24, 12]
    ).
    places = joined(
        [
            reshape(slice(beats, 1, start, start + 12), [size, 144]) for start in arange(13)
        ]
    ).
    # Look up a note once to get it in all twelve keys.
    keys = reshape(
        gather(sound, [raise(note, key) for note in arange(13) for key in octave]),
        [13, 144]
    ).
    (
        titles: map(song => song::title, known),
        size: size,
        places: places,
        keys: keys
    )
}.
pub library() = open(8).
pub shelf() = open(1).

# Ten to twelve notes. The path never becomes Ebo source.
pub valid(path: String) = std::text::matchesRegex(
    path,
    "^([CDEFGAB]|[DEGAB]b)(-([CDEFGAB]|[DEGAB]b)){9,11}$"
).

# The phrase as sung, then with one note left out, then with one sung twice.
readings(heard) = {
    spots = arange(count(heard)).
    after(i) = [heard[j] for j in spots if j >= i].
    concat(
        [heard],
        [concat(take(heard, i), [rest], after(i)) for i in spots],
        [concat(take(heard, i), after(i + 1)) for i in spots]
    )
}.
# How many whole times size goes into value.
times(value, size, limit) = count([n for n in arange(limit) if n * size <= value]) - 1.

pub answer(book, path: String) = {
    # CPU: read the notes and write out every way they could have been meant.
    heard = map(
        pitch,
        split(require(valid(path), path, message: "expected notes"), "-")
    ).
    meant = [fit(reading, 12) for reading in readings(heard)].
    tries = 12 * count(meant).
    beats = gather(book::keys, [note for reading in meant for note in reading]).
    sung = reshape(
        transpose(reshape(beats, [count(meant), 12, 12, 12]), 1, 2),
        [tries, 144]
    ).

    # GPU: count the agreeing notes for every try at every place in the library.
    agree = sung @ transpose(book::places, 0, 1).

    # CPU: find the best score, then the key and tune it belongs to.
    places = 13 * book::size.
    best = argmax(reshape(agree, [tries * places])).
    attempt = times(best, places, tries).
    key = attempt - 12 * times(attempt, 12, count(meant)).
    place = best - attempt * places.
    tune = place - book::size * times(place, book::size, 13).
    (
        tune: if(
            tune < count(book::titles),
            book::titles[tune],
            concat("Made-up tune ", std::json::toJson(tune))
        ),
        matched: times(agree[attempt][place], 1, 13),
        notes: count(heard),
        semitones: raise(0, 12 - key),
        compared: tries * places
    )
}.

result = answer(shelf(), "A-A-Bb-C-C-Bb-A-G-F-F").
```

The step that matters is `sung @ transpose(book::places, 0, 1)`. A phrase of
twelve beats becomes 144 numbers, with a one for each note that sounds and zeros
elsewhere. `sung` has one row for each reading of the phrase in each key.
`places` has one row for each place a phrase can start in the library. Multiplying
the two counts the beats that agree for every pair of rows.

With twelve notes there are 25 readings in twelve keys, so 300 rows meet 52,130
places. That takes about 2.3 billion multiply-adds, all independent of each
other, which is the kind of work a GPU is good at.

Try `"C-C-G-G-A-Bb-G-F-F-E"`. One note is wrong and Twinkle still wins with nine
of ten.

## Run the server

On a Mac with Metal, start it from the repository root. It accepts 16
connections and then exits.

```sh
cargo run --release --locked -p ebo-cli --bin ebo-http -- --async --tunes --metal --workers 4 8080 16
```

Leave out `--metal` on any other machine. The same function then runs on the CPU
and replies say `"device":"cpu"`. `--workers` takes 1 to 8 and defaults to 4.
Each worker builds the library once when it starts and keeps it. The first
requests wait for that.

After the address appears, send four requests together from another terminal.

```sh
for notes in E-E-F-G-G-F-E-D-C-C-D-E A-A-Bb-C-C-Bb-A-G-F-F C-C-G-G-A-Bb-G-F-F-E Eb-E-Eb-E-B-D-C-A-C-E; do
  curl --noproxy '*' -s "http://127.0.0.1:8080/tune/$notes" &
done
wait
```

Look at `worker`, `startMs` and `endMs` in the replies. The times share one
clock that starts with the server. Overlapping intervals on different workers
are requests that were in progress at the same time.

Send 10 to 12 notes separated by dashes. Write black keys as flats: `Db`, `Eb`,
`Gb`, `Ab` and `Bb`. Other input returns 400. If fewer than five notes in six
agree, the server returns 404 with `no tune comes close`. Shorter phrases would
match some of the shuffled tunes by chance.

## Does the GPU help?

Yes, moderately. Eight requests sent together took this long on an Apple M2 Pro,
as the median of five rounds.

| Workers | CPU | GPU | Speedup |
| --- | --- | --- | --- |
| 1 | 322 ms | 285 ms | 1.13× |
| 4 | 245 ms | 169 ms | 1.45× |

The GPU was faster in every round. The machine was busy with other work, so
treat the ratios as approximate. A quiet machine would probably help the CPU.

The GPU spends 5 to 9 ms on the product itself, while the CPU needs about 21 ms.
The rest of a request narrows the gap. Reading notes, copying 15 million scores
back and finding the best one take most of a 30 to 40 ms request. The gain grows
with more workers because the GPU leaves CPU cores free for other requests.

Expect less from a small library. Below a few million multiply-adds, starting
the GPU costs more than the work it saves.

## Follow one request

1. The [reactor](../crates/ebo-cli/src/bin/ebo-http/reactor.rs) reads sockets on
   one thread. [server.ebo](../integration/http/server.ebo) parses the request and
   [tunes-server.ebo](../integration/http/tunes-server.ebo) checks the notes.
2. A free worker takes the job. Each worker has its own thread, its own copy of
   [tunes.ebo](../integration/http/tunes.ebo) and its library, and its own Metal
   queue. If all are busy, the request waits its turn while the reactor keeps
   serving others.
3. The worker calls `answer`. Reading, building `sung` and ranking use that
   thread's CPU time. The product goes to the GPU and the worker waits for it.
   Ebo uses the GPU's result and does not repeat the product on the CPU.
4. The reactor passes the result to `resume` in Ebo, which writes the reply.

Workers run Ebo at the same time on separate CPU cores, and each can have GPU
work outstanding. The GPU decides whether to run those products together or in
turn, and the reply does not tell you which it did.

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

The overlap test holds three workers right after their answers until all three
have arrived. It also asks for `/health` while they wait. A server that handled
requests one after another would fail it.
