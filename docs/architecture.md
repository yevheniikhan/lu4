# STRILA architecture

This document is for contributors. It describes how STRILA talks to Gemini Live, how sessions are rotated, how
threads cooperate and which files are written. User-facing behaviour is in the user guides
([UA](uk/user-guide.md), [EN](en/user-guide.md)).

## 1. Overview

```
                ┌────────────────────────── UI thread (eframe / egui, glow) ───────────────────────────┐
                │  App (main window)        overlay viewport (subtitles)       panel viewport (floating) │
                │        │  reads / writes  Arc<Shared> { settings, live, dialogue, ctrl, secrets }      │
                └────────┼───────────────────────────────────────────────────────────────────────────────┘
                         │ start / stop / toggles                       ▲ UiEvent (lines, partials, levels,
                         ▼                                              │ metrics, status, logs, state)
   ┌──────────── session thread (tokio current_thread) ────────────┐    │
   │ Controller::start → Session::run                               │────┘ pump thread moves events into Live
   │   input:  cpal stream / WASAPI loopback / FileInput            │
   │     └─ InputProcessor: channel select, gain, resample → 16 kHz │
   │   Engine (gemini.rs): WebSocket connections, rotation, buffer  │
   │   LineAssembler ×2: sentence segmentation of transcripts       │
   │   Player ×2 (main, monitor): 24 kHz PCM → cpal output          │
   │   DialogueStore: dialogue.txt / .jsonl live, exports on stop   │
   │   WavRecorder (optional)                                       │
   └────────────────────────────────────────────────────────────────┘
```

| Module | Responsibility |
|---|---|
| `main.rs` | loads settings, initialises logging and language, creates `Shared`, starts the pump thread and the egui event loop |
| `config.rs` | `Settings` (serde, defaults, migration from Uluelu and LiveTranslatorUA), presets, `effective()` direction swap |
| `i18n.rs` | UA / EN string table, `t(key)` and `tf(key, args)` with `{0}` placeholders |
| `secrets.rs` | API keys in Windows Credential Manager (`keyring`), file and environment fallbacks, legacy migration |
| `logging.rs` | rotating file log, secret redaction, environment report, panic hook |
| `audio.rs` | device enumeration, capture, loopback, resampling, playback with backlog control, file decoding (symphonia), WAV |
| `gemini.rs` | Live API protocol, endpoints and OAuth, error classification, `Engine` with rotation strategies |
| `controller.rs` | wires one translation run together, watchdogs, metrics, final export |
| `transcript.rs` | `LineAssembler`, `DialogueStore` and exporters (HTML, Markdown, CSV, SRT) |
| `ui/` | `mod.rs` main window, `widgets.rs` design system, `overlay.rs` subtitles and floating panel, `fonts.rs`, `state.rs` |

## 2. Gemini Live protocol

STRILA speaks the BidiGenerateContent WebSocket protocol directly (no SDK). The URL and headers depend on the backend:

| Backend | URL | Auth | Model path |
|---|---|---|---|
| Gemini API | `wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.{v1beta}.GenerativeService.BidiGenerateContent` | header `x-goog-api-key` | `models/{model}` |
| Agent Platform, express | `wss://aiplatform.googleapis.com/ws/google.cloud.aiplatform.v1beta1.LlmBidiService/BidiGenerateContent` | header `x-goog-api-key` | `publishers/google/models/{model}` |
| Agent Platform, ADC or service account | same host (`{location}-aiplatform.googleapis.com` for regional locations) | `Authorization: Bearer <token>`, `x-goog-user-project` | `projects/{p}/locations/global/publishers/google/models/{model}` |

Access tokens come from `gcloud` Application Default Credentials (`authorized_user` refresh-token flow) or from a
service-account JSON (RS256 JWT exchanged at `oauth2.googleapis.com/token`). Tokens are cached until two minutes
before expiry.

### Messages

Setup, sent once per connection:

```json
{"setup": {
  "model": "models/gemini-4-live-translate",
  "systemInstruction": {"parts": [{"text": "…instructions and glossary for this direction…"}]},
  "generationConfig": {
    "responseModalities": ["AUDIO"],
    "translationConfig": {"targetLanguageCode": "uk", "echoTargetLanguage": false}
  },
  "inputAudioTranscription": {},
  "outputAudioTranscription": {},
  "contextWindowCompression": {"slidingWindow": {}},
  "sessionResumption": {"handle": "<optional>"}
}}
```

Audio, every 100 ms (1,600 samples, 16-bit little-endian mono at 16 kHz, base64):

```json
{"realtimeInput": {"audio": {"data": "<base64>", "mimeType": "audio/pcm;rate=16000"}}}
```

On pause STRILA sends `{"realtimeInput": {"audioStreamEnd": true}}` so the server flushes the last phrase.

Server messages arrive as binary frames containing camelCase JSON. STRILA reads:

- `setupComplete`: the connection is usable;
- `serverContent.inputTranscription.text` and `serverContent.outputTranscription.text`: source and target text;
- `serverContent.modelTurn.parts[].inlineData`: 24 kHz PCM of the translated voice;
- `goAway.timeLeft`: the server will close the connection soon;
- `sessionResumptionUpdate.newHandle` / `resumable`: handle for the Resume strategy;
- `usageMetadata`: logged in verbose mode.

`parse_server` accepts both camelCase and snake_case keys.

### Error classification

`classify()` sorts errors into three kinds:

| Kind | Examples | Reaction |
|---|---|---|
| Fatal | HTTP 401 / 403, invalid key, permission denied, billing disabled, model not found, close code 1008 | stop the run and show the message |
| Config | close code 1007, "invalid argument", "unsupported", HTTP 400 | drop `contextWindowCompression`, then `sessionResumption`, then give up after three attempts |
| Transient | network errors, 5xx, 429, unexpected close | retry with exponential back-off 1 → 2 → 4 … 30 s |

HTTP 404 (wrong model or API version) becomes fatal after the third consecutive failure. The HTTP error body is
captured during the handshake so the real cause reaches the log.

## 3. Session rotation

A Live connection lasts about ten minutes. `Engine::rotation_due()` checks, every tick, in this order:

1. connection closed → `lost`;
2. `goAway` received → `goaway`;
3. age > `rotate_hard_min` (9.3 min) → `hard`;
4. age > `rotate_soft_min` (8 min) **and** at least 0.6 s since the last voice on input **and** 0.6 s since the last
   audio from the server → `soft`.

### Overlap (default)

```
old  ───────────────────────────────┬──── drain (overlap_drain_s) ──┐ close
new                       open ─ setupComplete ┴── active ───────────────────────────▶
audio                     ───── to old ─────────┴─── to new ──────────────────────────▶
```

The new connection is opened and set up while the old one still receives audio. Audio switches to the new one only
after `setupComplete`; the old one keeps delivering transcripts and voice for `overlap_drain_s` and is then closed.
If opening fails on a soft rotation, the old connection's clock is moved back so another attempt happens 30 s later.

### Resume

The old connection is drained briefly (≤ 1.5 s) and closed, and a new one is opened with the last
`sessionResumption` handle. If resuming fails, a fresh session without a handle is opened. Context is kept at the cost
of a short gap.

### Buffering

While no connection is active (start-up, reconnect, Resume swap) audio chunks go into a ring buffer limited to
`max_input_buffer_s` and are flushed in order when a connection becomes active. The UI shows the buffer size.

### Silence gate

With `gate_enabled`, chunks whose RMS is below `gate_threshold_db` are not sent once `gate_hang_ms` has passed since
the last chunk above the threshold. This saves input tokens during long silences.

## 4. Threads and shared state

- **UI thread**: egui with three viewports. The subtitle window and the floating panel are deferred viewports, so they
  keep repainting when the main window is minimised.
- **Pump thread**: receives `UiEvent`s from the controller channel and applies them to `Live` (lines, partials, levels,
  metrics, status). It reads settings before locking `live`.
- **Session thread**: one per run, with a single-threaded tokio runtime. The engine, assemblers, players and dialogue
  writer live here. cpal callbacks run on audio threads and push chunks through a `ChunkSink` closure.

Locks are never nested in the order `live` → `settings`: code that needs both reads settings first, which rules out
deadlocks between the UI and the pump thread.

Changing direction while running sets `restart_pending`, stops the run and starts a new one with swapped languages
and devices (`Settings::effective()`); the dialogue continues.

## 5. Text segmentation

Gemini delivers transcripts as small increments. `LineAssembler` per channel:

- appends increments and normalises spaces;
- emits a finished line at sentence punctuation, after `max_line_chars`, or after `line_timeout_s` without new text;
- exposes the unfinished tail as a *partial* (grey text in the UI and subtitles).

Original and translation lines are paired by time in `DialogueStore::rows()` for the HTML, Markdown and CSV tables.

## 6. Files

### Settings

`%APPDATA%\STRILA\settings.json`, all fields optional with defaults (`#[serde(default)]`). Unknown fields are ignored,
so settings survive upgrades and downgrades. On first start STRILA copies `%APPDATA%\Uluelu\settings.json` or converts
`%APPDATA%\LiveTranslatorUA\settings.json`.

### Dialogue folder

`<output_dir>\Dialogue_YYYY-MM-DD_HH-MM-SS\`

| File | Written | Format |
|---|---|---|
| `dialogue.txt` | live | `[H:MM:SS] LANG text`, events as `· time text ·` |
| `dialogue.jsonl` | live | `{"kind","lang","text","start","end","dir"}` per line; `kind` ∈ `original`, `translation`, `event`; times are Unix seconds; `dir` like `en>uk` |
| `dialogue.html`, `.md`, `.csv` | on stop, per `export_formats` | paired table |
| `original.srt`, `translation.srt` | on stop if `srt` is enabled | SubRip, times relative to the dialogue start |
| `sessionNN_input_16k.wav` | live, optional | 16 kHz mono PCM |
| `sessionNN_translation_24k.wav` | live, optional | 24 kHz mono PCM |

### Logs

`%APPDATA%\STRILA\logs\app.log`, rotated at 5 MB, five generations. `logging::redact()` masks registered secrets,
`AIza…` keys, `key=` query parameters, bearer tokens and JSON fields such as `private_key`, `refresh_token`,
`client_secret`.

## 7. User interface

The interface follows professional desktop tools (Adobe, Apple Pro apps): square corners, 1 px dividers, a single
accent colour, vector icons drawn in code (no emoji, no icon fonts), monospaced readouts and segmented LED meters.
`ui/widgets.rs` holds the palette (`Pal`, dark and light), icon painter and controls (`button`, `toggle`,
`segmented`, `meter_pair`, `readout`, `section_header`, `row`). Direction colours are consistent everywhere:
forward is the accent blue, reverse is orange.

Screenshots for documentation can be produced on Linux with `STRILA_DEMO=1` (fills the transcript with sample data)
and `STRILA_PAGE=connection|audio|subtitles|session|dialogue|log` (opens an inspector page).

## 8. Tests

`cargo test` runs unit tests and two integration tests:

- **engine tests** start a fake WebSocket server that can reject compression, send `goAway`, drop the connection or
  offer resumption handles, and check rotation, fallback and buffering;
- **controller end-to-end test** runs two sessions (forward and reverse) from a WAV file against the fake server and
  checks that a single dialogue folder contains TXT, JSONL, HTML, Markdown, SRT and both WAV recordings.
