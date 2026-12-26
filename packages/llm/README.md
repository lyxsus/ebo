# LLM calls in Ebo

One request, one response contract, independent of transport. Model
selection, permissions, execution and verification are separate.
This ordinary Ebo package is not another agent runtime or workflow
framework.

## Same interface, two adapters

A consumer can depend on ebo-llm as llm and use its native record
and function types. Model routes are supplied by the caller.

    ...std::prelude.
    llm = packages::llm.
    messages = [
        llm::system("Answer briefly."),
        llm::user("Say hello in one word.")
    ].

    pub localPlan = llm::prepare(
        llm::request(
            "turn-local", llm::local::model("Qwen/Qwen3-1.7B"),
            messages, (maxOutputTokens: 16)
        ),
        (checkpointRef: "local-qwen")
    ).

    pub remotePlan = llm::prepare(
        llm::request(
            "turn-remote", llm::responses::model("gpt-6-luna"),
            messages, (maxOutputTokens: 16)
        ),
        (endpoint: "https://api.openai.com/v1/responses", authRef: "llm-provider")
    ).

The two plans are portable, immutable values. Neither executes an
effect. Each binds the exact request and transport digests, model,
adapter, and host authorization requirement. For remote execution,
the HTTP package builds the request without the authorization header.
The trusted host resolves the opaque credential reference, authorizes
the exact route and request, and returns a correlated receipt.
Neither the request builder nor a model response can grant authority.

After execution, llm::accept(request, plan, hostReceipt) returns
a common typed Response. Its tag is Text, Structured, ToolCalls,
Refused, Incomplete or Failed. The receipt retains request/transport
identity, model, response identity, status, usage and body digest;
not the raw prompt, credential, or provider body. Unknown token usage
remains unknown. These records are suitable for a caller-owned RDF
projection; the library neither writes a graph nor silently persists
conversational state.

The host is responsible for the actual grant, credential resolution,
endpoint pinning, timeout, cancellation, no unexpected redirect,
byte-limit enforcement during I/O and durable budget reservation/
settlement. An identifier in a fixture is not an independently
authenticated grant. The pure library checks correspondence, not
external identity or authority.

## Explicit capability differences

| Semantic capability | Responses adapter | Native local one-turn adapter |
| --- | --- | --- |
| Text | Yes | Yes |
| Strict closed JSON output | Yes | Unsupported |
| Typed tool-call requests | Yes | Unsupported |
| Caller-supplied history | Yes | Single turn only |
| Incremental streaming | Unsupported | Unsupported |

The common interface does not imply every model implements every
capability. Unsupported options fail before dispatch. No provider/model
substitution, heuristic pretending to implement constrained decoding,
simulated streaming, or automatic retries are implemented. The initial
LocalChat host passes one user line and an optional preceding system
message through the installed native model's own chat template.
Arbitrary multiline or multi-turn input is explicitly refused.

Structured output uses the independently checked closed JSON Schema
subset in ebo-json-schema. llm::structured("Choice", schema) accepts
an ordinary JSON Schema record. The schema is independently enforced
after decoding, rather than trusting the provider's strict format
flag. Unknown rules, open objects, references, extra fields, missing
required values and mismatched types are refused. Malformed or
duplicate-key JSON fails closed in the existing exact native parser.
The host may publish a generic failed receipt but must not dispatch
any calls from that response.

## Tool turns

A tool descriptor has a name, description, input contract, output
contract and effect classification. The actual callable lives in the
trusted host's local registry and is not serialized to the model.

The mechanical interface is small:

1. **tools::begin(request, plan)** opens a bounded turn.
2. **tools::receive(state, outcome)** accepts only the outstanding
   model response and checks every call's name, ID, arguments and
   remaining call/turn budget.
3. **tools::nextCall(state)** exposes one stable invocation intent.
   The caller obtains matching authorization and executes its
   chosen local capability. Reading an intent is not execution.
4. **tools::settle(state, receipt)** accepts only the matching invocation
   and verified output contract. Duplicate and conflicting IDs, stale
   requests and invalid results do not change state.
5. **tools::nextRequest(state, newId)** returns the follow-up request,
   containing the correctly ordered function calls and their outputs.
   Prepare a new plan, then bind it with tools::resume(state, newId, plan).

There is no arbitrary evaluation of model-written code and no hidden
tool execution. A stable invocation ID is for host deduplication
and reconciliation, not a claim of exactly-once remote execution.
The host must not repeat an uncertain effect solely because a result
receipt was not received. The Responses follow-up sends explicit
call/output history with store: false; live reasoning-item
continuation across provider-specific configurations is not qualified.

Ebobo can use this loop as observation transport while its own
investigation controller chooses experiments, verifies claims and
admits reusable knowledge. Events can be projected into Ebonest
and Eboscope by that controller with request/receipt identities.
The library does not duplicate the investigator or UI state.

## Bounds and implementation

The implementation has one bounded request/receipt pass, no hidden
search, background tasks or scheduler. Defaults are 512 output
tokens, 32,768 input tokens, 64 KiB request, 1 MiB response, four
turns and eight tool calls. Hard caps are 128 messages, 32 tools,
4,096 output tokens, 65,536 input tokens, 256 KiB request, 4 MiB
response, 16 turns and 64 tool calls. The host's economic and effect
budgets remain independent; reported token counts alone do not
establish a settled charge.

- contracts.ebo: shared model/request/receipt/capability contracts.
- responses.ebo: HTTP builder and strict provider normalization;
  no hardcoded provider URL, model or credential.
- local.ebo: one-turn native host intent and common normalization.
- tools.ebo: bounded explicit call/output reducer.
- lib.ebo: public interface.

## Qualification

Run from the Ebo repository:

    python3 integration/llm/qualify.py

The consumer materializes the three local source packages in a
disposable Ebo registry (no network or publication), checks the
pinned dependency graph with the existing binary and exercises
actual native Ebo.

On 26 December:

- 21/21 native fixtures passed, including common Local/Responses
  text parity, strict output, unsupported capability refusals,
  native two-call execution/settlement, follow-up history and
  duplicate/stale IDs.
- All 13 OpenAPI regression fixtures passed after extracting the
  existing schema validator into a shared package (12 original plus
  the existing reader entry check).
- Five deliberately malformed or unmatched native requests failed
  with their exact expected diagnostics.
- 64 distinct offline encode/normalize roundtrips passed in 0.131 s
  in one prebuilt CLI invocation. This is not network or inference
  latency.

The optional explicit host in integration/llm/local_host.py prepared
and attempted one actual request against the existing Qwen3-1.7B
cache. Installed debug and release Ebo CLIs reported no Metal device.
A separately authorized, bounded release-CLI CPU attempt returned no
successfully normalized model output after about 22 seconds. Its
observed receipt was Failed/local-execution-failed, empty text,
unknown usage. The same native public acceptance interface correctly
retained that failure. The original bridge did not retain a more
specific sanitized exit code, so the CPU failure is not attributed
to a guessed cause. No paid provider request, new model download,
successful remote Luna call or successful local Qwen generation is
claimed here. Matching protocol and correct capability/failure
handling are qualified independently of model quality.
