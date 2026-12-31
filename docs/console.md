# Line-oriented console apps

Run `ebo app console FILE [ARGS...]` to link an Ebo program once and feed
it lines until EOF or an exit instruction. Use this for a prompt or a pipe.
For a full-screen projection use `ebo app terminal`.

```ebo
...std::prelude.

pub console(options) = (action: "read", state: 0, prompt: "> ").

pub line(n, input) = if(
    input == "/quit",
    (action: "exit"),
    (action: "read", state: n + 1, prompt: "> ", text: std::text::format(n + 1, " ", input))
).
```

The first call receives `(args: [...], interactive: Bool)`. The host prints
nonempty `text` followed by a newline. Set `error: true` for diagnostics.
An error exits unsuccessfully in a pipe or when paired with an exit action.
The host filters terminal control characters from text and prompts.

* `read` displays the optional prompt on stderr for terminal input. It calls
  `line(state, input)` with the next line, excluding its line ending.
* `exit` stops the loop.
* `post` sends the string in `body` as JSON and calls `response(state, reply)`.
  The reply contains the integer HTTP `status` and raw UTF-8 `body`.
  Decode JSON in Ebo with `std::json::parseJson`, including decimal fields.
  A transport or credential failure gives status zero with diagnostic text.
  If response evaluation fails, the host calls response once more with
  status zero and the original state. This does not repeat the HTTP request.

State crosses the host boundary as JSON. Use strings for data that needs
lossless transport beyond the signed integer range.

## Granting a destination

```sh
ebo app console --post https://example.org/api EBO_AUTH_EXAMPLE app.ebo
```

This allows repeated POST requests to one fixed HTTPS URL for the duration
of the process. Run only trusted programs with a grant. The host sends the
named environment variable as a bearer token and disables redirects. Supply
comma-separated names to try in order. Names must start with EBO_AUTH_.
The host also accepts OPENAI_API_KEY for https://api.openai.com/v1/responses.
The per-request timeout is 180 seconds and the response limit is 16 MiB.

## Streaming a POST response

Include `eventPrefix: ""` in a post action to process a successful
`text/event-stream` response incrementally. A nonempty prefix is printed
once, just before the first nonempty text. Set any streaming options the
server requires in the request body.

For each blank-line-delimited event the host calls `event(data, started)`.
The data string joins the event's data lines with newlines. The boolean
indicates whether earlier events printed text. Return a record containing
`text` and `done`. The host flushes each nonempty text immediately without
inserting line breaks between events. It adds one newline when output
ends. A terminal event with `done: true` ends the stream and passes its
original data to `response` as the body, with `streamed` indicating whether
the host printed any text. If the stream ends prematurely, response receives
status zero. Ordinary JSON and HTTP errors still use the buffered path.
