# Agent2API CCode Provider

[简体中文](README.md)

A native Rust/WASM provider plugin that connects a [CCode](https://ccode.si) (ccode.si) subscription to [Agent2API](https://github.com/aimod-cc/Agent2API).

- **Plugin ID**: `agent2api-wasm-ccode`
- **Provider**: `ccode`
- **Version**: `0.3.0`
- **Entry**: `wasm32-unknown-unknown` → `ccode.wasm`

> **Verification status**: this repository has completed implementation and local packaging checks, but it has **not been installed in a live Agent2API instance and has not been verified against a real CCode account or live network**. `verified` remains `false` in `wasm.json`.

## Features

- **API Key sign-in**: create an `sk-` API key at [app.ccode.si/keys](https://app.ccode.si/keys) and paste it into the CCode provider in Agent2API. Importing a credential text is also supported.
- **Dynamic model catalog**: fetches models from `GET https://api.ccode.si/v1/models` (60-second cache) and filters `-free` twin entries; falls back to six built-in static models (GLM 5.3 / GLM 5.3 Flash / Kimi K3.1 Pro / DeepSeek V4.1 Flash / Qwen 4 Max / Qwen 3.8 Max) when the catalog is unavailable.
- **Streaming chat**: forwards OpenAI-compatible SSE chat through `POST https://api.ccode.si/v1/chat/completions`, preserving the caller's messages, tool definitions, and reasoning parameters.
- **Quota**: reads the 5-hour / weekly / monthly USD windows from `GET /v1/limits` and the paid-plan credits balance from `GET /v1/key`.

## Plans and client identity

Per CCode's official documentation, the **Free plan works only inside the official CCode app**; calling the API from external tools requires a **Starter or Pro** plan.

Chat requests are sent **as the official CLI** (enforced server-side since 1.12.9; missing any part may return `403 plan_required`):

- `user-agent: Bun/1.4.2` (the official CLI's Bun runtime default; the value is sensitive)
- `x-ccode-client: ccode/1.12.9` (client identification header)
- The official system opening sentence `You are CCode, an interactive agent...` is injected into `messages[0]`: prefixed onto an existing leading system message (idempotent), or unshifted as its own system message; the rest of the agent's system content is preserved.

Read-only endpoints (`/models`, `/limits`, `/key`) keep the plugin's own `agent2api-wasm-ccode/<version>` UA and also send `x-ccode-client`.

Use remains subject to CCode's terms of service; when a Free key is rejected the plugin surfaces `403 plan_required` as-is.

## Installation

Build the ZIP as described below, then in Agent2API:

1. Open **Plugins → More actions → Install from file**.
2. Choose the local ZIP: `dist/agent2api-wasm-ccode-0.3.0-wasm32-unknown-unknown.zip`.
3. Review the origin `https://api.ccode.si` and the permission list shown before installation, then confirm.

This document does not claim that the plugin has been installed on your machine or verified over a live network.

## Build

Requires Rust stable, the `wasm32-unknown-unknown` target, and Python 3.11+ (the pack script uses the standard-library `tomllib`).

```bash
rustup target add wasm32-unknown-unknown
cargo test --locked
cargo build --release --target wasm32-unknown-unknown --locked
python -I scripts/pack.py
```

Artifacts:

- `target/wasm32-unknown-unknown/release/agent2api_wasm_ccode.wasm`
- `dist/agent2api-wasm-ccode-0.3.0-wasm32-unknown-unknown.zip`
- `dist/agent2api-wasm-ccode-0.3.0-wasm32-unknown-unknown.zip.sha256`

Validate manifests, assets, and licenses only (no built wasm required):

```bash
python -I scripts/pack.py --validate-only
```

Explicit wasm and output directory:

```bash
python -I scripts/pack.py --wasm path/to/ccode.wasm --output-dir dist
```

## Permissions and network allowlist

`wasm.json` declares least-privilege permissions:

- **Origins**: only `https://api.ccode.si` (exact origin; no wildcard, no path).
- **Capabilities**: `http.v1`, `resources.v1`, `http.timeout.v1`, `accounts.cas.v1`, `accounts.identity.v1`, `clock.v1`, `catalog.v1`, `chat.stream.v1`, `login.forms.v1`, `errors.v1`.
- **Resources**: `memory_mib: 128`, `concurrency: 4`, `verified: false`.
- **Not requested**: `desktop.*`, `settings.*`, `random.*`, `locks.*`, `state.*`, and other desktop/state capabilities.

## License

- This plugin is released as a whole under **AGPL-3.0-only**; see `LICENSE` for the full text.
- The original `magpie-ccode` code is licensed under **Apache-2.0**; the original license text is preserved verbatim at `licenses/Apache-2.0`.
- See `NOTICE` for the derivation, original attribution, and official SDK information: `agent2api-wasm-sdk` comes from [ProvidersPlugin/Agent2Providers](https://github.com/ProvidersPlugin/Agent2Providers), pinned at revision `06f39dd8b81ffddc7bb4892c68c6e7eda00cdd4e`, and is licensed under **AGPL-3.0-only**.
