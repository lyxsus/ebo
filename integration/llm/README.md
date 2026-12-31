# Offline qualification and local chat

From the Ebo checkout, run `bash integration/llm/qualify.sh --ebo target/release/ebo`.
It uses the workspace registry offline and exercises the LLM and OpenAPI fixtures,
malformed requests, replay and a synthetic one-turn receipt. It never starts a model.

For a single operator-authorized local request, pass an existing prepared
`LocalChat` plan and an installed checkpoint to the [host](local_host.sh).

```sh
sh integration/llm/local_host.sh plan.json --ebo target/release/ebo \
  --checkpoint "$CHECKPOINT" --checkpoint-ref "$REFERENCE" \
  --model "$MODEL" --grant-id "$GRANT" --device cpu --timeout 120
```

[The Ebo adapter](host.ebo) checks the prepared fingerprint, local route and
bounds before chat. The shell starts one process, with no retry or device
fallback. The returned JSON receipt leaves input usage unknown. Operator
grant identifiers do not provide persistent authorization verification.
