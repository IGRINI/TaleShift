# Model connector architecture

## Invariants

- Every game chat and architect history persists one `ModelBinding` containing
  `connector_id` and `model_id`.
- The connector id is immutable for the lifetime of that history.
- The model may change only to another selectable model exposed by the same
  connector.
- Starting a new history is the only way to select another connector.
- Selecting a different provider in the header creates and activates a copy of the
  current game. The copy keeps the transcript, world, visuals and retained rewind
  checkpoints. Its GM and child clients start with the chosen provider and model.
- Reset keeps the binding but starts fresh connector-owned cache identities.
- Child model clients (NPC, character and location generation) are created by
  the history's connector and inherit its current model.
- With 21+ mode and Adult story rating, a private encounter can run in a
  separate xAI history. The original binding and cache identity stay in place.
  The scene stores its own cast, entry portraits, current looks, camera,
  private notes and a bounded list of exchanges. Only the validated roster
  and a fixed rapport outcome reach the GM at exit. Chapter summaries and
  model-facing search excerpts omit these turns. Each queued illustration
  captures the current direction and entry references for that moment.
  The scene model prepares its prompt and the local TaleShift workflows render it.
- The optional loot planner runs once per species profile on a fresh child
  of the history's connector. It may use a separate model on that connector
  and a separate reasoning effort. A preference for another connector is
  ignored. The planner receives species evidence and world rules only.

## Responsibility boundaries

`gml-llm` is the provider-neutral connector SDK. It owns:

- the `Backend` runtime contract;
- connector descriptors, validated ids and the connector registry;
- the immutable `ModelBinding` value;
- shared opaque message and cache-identity helpers.

The application core owns:

- histories and persistence orchestration;
- canonical tool definitions and tool execution;
- world state, agent loops and transcript assembly;
- validation that a history keeps its original connector.

Each provider connector owns:

- authentication and credential file format;
- model discovery and selectable-model filtering;
- conversion of canonical messages and tools to its wire protocol;
- streaming response parsing and provider-specific hidden state;
- cache-key, conversation-state and model-change reset policy;
- legacy backend aliases that belong to that provider.

Provider implementations are isolated in:

- `gml-codex`;
- `gml-supergrok` (stable connector id `xai`);
- `gml-openai-compatible`;
- `gml-mock`.

`gml-app` is the composition root. It constructs and registers the available
connectors, selects only the default binding for new or legacy histories, and
passes the registry into persistence and the server. Core crates do not read a
process-wide provider choice.

## Authentication storage

Credentials are connector-owned JSON resources under the application config
directory:

```text
connectors/
  codex/auth.json
  openai-images/auth.json
  openai-compatible/endpoint.json
  xai/auth.json
```

No password prompt or OS keyring is required. Writes are atomic. OAuth refresh,
token rotation, logout and concurrent refresh coordination remain private to
the connector.

Codex image requests use the fixed native image model and the connector's
ChatGPT OAuth session. The separate OpenAI Images API uses an image-only
client supplied by `gml-app`. It accepts a saved key or `OPENAI_API_KEY` and
posts only to the OpenAI Images endpoint. It never uses the configurable
chat endpoint or the token counter's saved key. The image provider and prompt
writer are independent of each history's model binding.

## Cache lifecycle

A history persists connector session/thread identities when the connector uses
them. A configured cache key is a namespace; the rotating thread id is always
part of the effective key. This prevents cache reuse across histories or model
changes while still allowing a stable application prefix.

Changing the model rotates all live connector cache identities and clears
provider conversation state. Reset constructs fresh clients with the same
binding. Connector-specific hidden response state is kept opaque inside stored
assistant messages and is never interpreted by the core.

## Interrupted model responses

Codex, SuperGrok and OpenAI-compatible clients retry the current model call up
to three times. Connection loss, an unfinished stream and temporary server
errors share that limit. The default delays are 0.5, 1 and 2 seconds plus up
to 250 ms of jitter. A numeric `Retry-After` of at most 10 seconds overrides
the delay. HTTP 429 requires that header. Cancelling the call also cancels
the wait.

Codex allows six seconds per connection and up to two immediate retries
with fresh DNS lookups before sending. If the sequence ends in a timeout or
another temporary connection failure, the model call can still retry with
backoff. All attempts for a shared Codex model catalog lookup fit inside its
20-second deadline.

Each attempt starts with a fresh response parser. After emitting any text,
the connector may retry only if `DeltaSink::reset_attempt` retracts the draft.
Game and architect streams use a delta with `reset: true` scoped to the current
`sid`. Only the completed response supplies tool calls, history and usage.
The same game turn keeps its earlier tool results. The upstream provider may
still charge for work performed before a connection broke.

## HTTP contract

- `GET /images/openai/key` for the key source only
- `PUT /images/openai/key` to save or remove the image key
- `GET /connectors`
- `GET /connectors/{id}/models`
- `POST /chats/{id}/fork` with the destination `connector_id` and `model_id`
- `PUT /connectors/{id}/endpoint` for configurable connectors
- `GET /connectors/{id}/auth/status`
- `POST /connectors/{id}/auth/start`
- `POST /connectors/{id}/auth/cancel` to stop an in-progress sign-in
- `POST /connectors/{id}/auth/logout`

Compatibility Codex endpoints are adapters over the same registry and contain
no direct provider implementation.

OpenAI-compatible accepts a `base_url` and an optional `api_key`. An empty key
disables the Authorization header. An omitted key reuses the saved key only for
the same URL. Saving discovers the API root through the model list and applies
it to subsequent chat requests. The saved connection takes precedence over
`GM_API_BASE` and `GM_API_KEY`. The catalog exposes the URL and a key-presence flag.
