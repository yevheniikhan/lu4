# Changelog

All notable changes to STRILA are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses [SemVer](https://semver.org/).

## [Unreleased]

## [0.8.6-beta] - 2026-12-18

### Added
- **Floating "Type to speak" widget** (checkbox on the page or Ctrl+Shift+Y): a small window on top of all others that
  works with the main window minimised. Type and press Enter to speak into the virtual microphone, Ctrl+Enter to
  listen only; buttons for the microphone and headphones, Stop, repeat the last phrase, and your quick phrases
  (right-click a phrase to listen to it first).
- **What is being spoken, shown live**: a waveform of the current block whose spoken part lights up, the text
  highlighted as it is read out, a mark showing whether it goes to the microphone or only to you, and how many blocks
  are waiting. Shown in the widget and on the page.
- **Listen first**: the Listen button plays the text in your headphones only, nothing goes to the microphone. Phrases
  that were spoken can be played again into the microphone or only for you without new synthesis.
- Subtitles: a switch to turn the recognition vocabulary off, to compare recognition with and without it.

### Fixed
- Video dubbing showed "phrase 0 of N" for many minutes: progress was reported only once per batch of 24 phrases, and a
  speech request that hung waited 8 minutes before a retry. Progress now updates phrase by phrase (also on the step
  card, with the number of phrases that failed), and a speech request that gets no answer within 60 s is retried.
- Reviewed captions came in bursts with long gaps: each batch waited for the previous one, Google Search slowed every
  batch, and the auto glossary held up the display. Batches are now reviewed in parallel and shown in order, without
  search (search now runs only for the auto glossary, in the background); a batch not reviewed within 9 s is shown as
  recognised.
- Editing your terms restarted the reviewer and dropped the lines it was holding; the terms now update in place.
- Switching to a new recognition vocabulary could drop the start of a phrase. The session now ends the audio stream,
  waits for the last phrase and only then reconnects, at most once every 45 s.

## [0.8.5-beta] - 2026-12-18

### Added
- **Block captions** (Subtitles → Display mode → Blocks): captions appear as whole blocks of at most two lines
  (42 characters per line by default) and stay on screen for reading time (15 characters per second by default,
  at least 1.2 s), instead of growing word by word. An unfinished sentence waits for its end; when blocks pile up,
  the display speeds up so it does not fall behind. Partial text is not shown in this mode.
- **Reviewed captions** (Display mode → Reviewed): a second model reads each batch of recognised lines with the
  previous context, can check unfamiliar names and terms with Google Search, fixes only recognition errors and
  shows the corrected blocks a few seconds later (6 s by default). Your own terms and names can be added as hints.
  Fixes are listed in the log; reviewed lines are also published to MQTT under `{topic}/reviewed`.
- **Auto glossary**: while reviewing, the model works out the topic and key terms about every 1200 characters of
  text and uses them for later batches. The list is shown on the Subtitles page and can be added to your terms in
  one click.
- **Recognition vocabulary**: your terms (Subtitles → Topic and terms, now available in every display mode) and the
  auto glossary bias recognition itself. Gemini Transcribe Live gets them as its custom vocabulary (up to 100
  terms); when the list changes, the session reconnects in a pause between phrases and the audio waits in the queue,
  so nothing is lost. If a model does not accept the vocabulary, recognition carries on without it. For the local
  Whisper engine the terms go into the recognition prompt.
- **Cost of captions and extras**: during captions the toolbar shows their running time and estimated cost
  (live recognition per minute of audio, reviewer by tokens); the cost is also given when captions stop. Outside
  captions the toolbar shows extra costs since the app started: separate recognition of the original, reviewer,
  type-to-speak translation and speech.

## [0.8.4-beta] - 2026-12-18

### Added
- **Type to speak** (new page with the keyboard icon, Ctrl+Shift+T): for a speaker who cannot talk, typed text is read
  aloud by Gemini TTS into the virtual microphone (Zoom, Meet and Teams hear it as your voice) and, if chosen, into
  your headphones. Long text plays in blocks by sentence, the next block is voiced while the current one plays.
  Optional translation before speaking into any supported language; voice, style and volume; quick phrases (click to
  speak, right-click to remove); a list of what was spoken with its state; Stop cancels the queue.

## [0.8.3-beta] - 2026-12-18

### Fixed
- Ukrainian speech came out in the original column as Russian or Serbian: the live translation model guesses the
  input language itself and confuses similar languages. The original is now recognised by a separate Gemini Transcribe
  Live session told the input language (on by default, Connection › Model). Without it, lines that are plainly
  Russian or Serbian are labelled RU or SR instead of UK.
- A video job stopped at Proofread with "empty response (MALFORMED_FUNCTION_CALL)": the model broke its Google Search
  call. Such a request is now retried without search, and if proofreading still fails the job continues with the
  recognised text (the stage is marked failed and can be restarted by clicking it).
- Captions without translation listened to "PC sound" instead of the main source; they now use the source, device and
  gain from the Audio page.

### Added
- Input and output languages are set explicitly, from all 79 languages Gemini Live Translate supports, with native
  names and a search box.
- Captions: caption language (or Auto) and an optional second language for bilingual events.
- MQTT: a second broker, and a filter for each broker: everything, original only, translation only, or one language
  (for example Ukrainian to one broker and English to the other).

## [0.8.2-beta] - 2026-12-17

### Added
- **macOS build (Apple Silicon, beta)**: `strila-<version>-macos-arm64.zip` with `STRILA.app` (ad hoc signed, microphone
  permission prompt). PC sound on a Mac goes through a virtual device such as BlackHole; ffmpeg comes from Homebrew,
  which STRILA now finds even when started from Finder. The in-app updater offers the Mac archive on a Mac.
- Video jobs: click a stage in the workflow to restart from it (this and later stages run again, earlier results are
  reused from the same folder; a running job is stopped and restarted). Restarting from Glossary review keeps your
  edited glossary and only repeats the review.
- Right-click a stage to see its own log: start, finish, notes and errors with times; copy it or restart from there.
- "Start from scratch" button: a new folder and every stage again, nothing reused.

## [0.8.1-beta] - 2026-12-17

### Added
- **Captions without translation** (toolbar button, Ctrl+Shift+C, or Transcription page): live recognition of what
  is said (Gemini Transcribe Live or local Whisper) shown in the transcript, on the subtitle overlay and floating
  panel and published over MQTT when enabled. Choose the other side, me or both. Audio is not recorded; TXT and SRT
  are kept in `Captions/`.
- Translation progress inside the workflow: "parts 3 of 24 · 2:15" updates every second and the step bar moves
  while the model is thinking.
- Before a video job starts, STRILA says whether the link is new or an unfinished job will be resumed, with the
  video title and folder; the Download step shows the title too.

### Changed
- Connection page, Model section rebuilt: models from the catalogue as cards (latest, stable or preview), no
  duplicate text field; custom model and API version under Advanced. Languages are "other side ⇄ me" with a swap
  button and the full list with native names. Changing the model or languages mid-conversation restarts the session.
- Two-way mode: the EN ⇄ UK button (and F8) now swaps the languages and restarts both sessions instead of doing
  nothing.

### Fixed
- Two-way mode labelled Ukrainian speech as EN. The original line is now labelled with the language the model
  detected (`inputTranscription.languageCode`), falling back to the script.
- "Cancel" did not stop a video job while a long Gemini request was running. Requests are now interrupted at once;
  a request that gets no answer for 8 minutes is retried in smaller parts.

## [0.8.0-beta] - 2026-12-17

### Added
- **Conversation** page with Gemini Live Duplex 1 (`gemini-live-duplex-1`), Google's full-duplex voice model that
  listens and talks at once, gives listening cues and may interrupt. Uses the Live Interactions API (REST create,
  WebSocket attach, continuous 100 ms audio with silence keepalive, reconnection on `requires_reconnection`).
  Settings: role (assistant, experimental EN⇄UK interpreter for the profile's language pair, or a custom
  instruction), additional instruction, the translation profile's instructions and glossary as context, model
  (from the model catalogue), voice (default Fola), speech language, thinking level, backchannel and interruption
  (LOW/HIGH), Google Search grounding, microphone, audio output (e.g. VB-Cable for Zoom or Meet) and volume;
  mute, live transcript, copy. Duplex is optimised for English; other languages are not guaranteed.
- `live_duplex` model kind in the model catalogue; new Duplex models from the Gemini API list appear automatically.

## [0.7.1-beta] - 2026-12-17

### Fixed
- Video translation stopped with "empty response (CONTINUATION)" and produced no video. Gemini 4 ends a long
  generation that reaches the per-request token limit with `finishReason: CONTINUATION` and a continuation token;
  STRILA now resends the same request with the token and joins the parts (glossary, proofreading, translation,
  voice descriptions). Empty responses without a token are retried; blocked responses are not.

### Changed
- Translation runs in smaller parts, three at a time; a failed part is retried, split in half and finally tried
  with less thinking; segments the model skipped are requested again; a failed editor pass keeps the draft
  instead of stopping the job.
- Voice-over retries each phrase, falls back from a designed voice to a preset one, and no longer stops the whole
  video because of a few failed phrases (they stay silent and are reported).

### Added
- Resuming unfinished jobs: each job folder keeps `job.json`; starting again with the same source (YouTube links in
  any form) continues in the same folder and reuses the download, recognition, glossary (with your edits),
  proofreading, finished translation parts and voiced phrases. Folders from 0.7.0 are picked up too. The page shows
  when an unfinished job was found; errors say that pressing Start again continues the job.

## [0.7.0-beta] - 2026-12-15

### Added
- Video translation scenarios on the Transcription page, from free to premium: **Local** (Whisper, TranslateGemma
  via Ollama or llama.cpp, a local `/v1/audio/speech` server such as ZONOS3-Mini), **Economy** (Gemini Transcribe,
  Gemini 3.5 Flash-Lite, 3.8 Flash-Lite TTS), **Standard** (speakers, Gemini 4 Hydrogen with Google Search, 3.8 Flash
  TTS with a voice per speaker, voice-free background) and **Premium** (Gemini 4 Carbon, glossary review pause,
  editor pass, voices designed after the original speakers). Each card shows the estimated cost per minute at
  current and 2027 prices.
- Workflow view as an animated flowchart on a retro display panel (dot grid, scanlines, step counter) in a pixel style (bundled Press Start 2P font, SIL OFL 1.1): numbered
  blocks with the model, result and status tag of every step, arrows between them, a running border and moving data
  packets towards the active step, a segmented progress bar; shown for the chosen scenario before the start and as a
  live **Progress** panel at the top of the page during a job.
- Glossary of the video's own terms built from the transcript before translation (`glossary_<src>-<tgt>.txt`, profile
  format), used for proofreading and translation; optional pause to review and edit it.
- Spending limit: once the length is known the job pauses for confirmation if the estimate exceeds the limit.
- Automatic mode with no human input: the glossary model reviews and fixes the glossary instead of the pause (the
  draft is kept as `_draft`), and the spending limit becomes a hard stop before any translation or voice-over spend.
- Voice design for dubbing: Gemini describes each original speaker's voice and Gemini 3.8 TTS creates a matching new
  voice (`voices.txt`); voices are not cloned.
- Local translation and voice-over through OpenAI-compatible servers, with a server check; works without a Google key.
- Model catalogue that updates without a new app version: `catalog/models.json` from the repository (model lists,
  prices with announced change dates, recommended models of each scenario, TTS voices, replacements for retired
  models) plus new models found in the Gemini API list for your key (marked "new"). Cached, refreshed daily in the
  background or with "Refresh model list"; only validated data is accepted, never code.
- Step models: a separate model for recognition, glossary, proofreading, translation, voice design, voice-over and
  summaries; every picker accepts a typed model name; a retired model is replaced automatically with a log note.
- Live transcription and live translation model lists also come from the catalogue.
- API key security: the key's location and fingerprint, key check, removal, "don't store the key" (memory only),
  links to restrict the key and set budget alerts.

### Changed
- The fallback secrets file is encrypted with Windows DPAPI; old plain entries move to Credential Manager or are
  encrypted on first read.
- Key environment variables are no longer inherited by yt-dlp, ffmpeg, the installer or local servers; the Google
  key is never sent to local servers, and remote plain-http server addresses trigger a warning.

## [0.6.2-beta] - 2026-12-14

### Added
- Separate voice for the reverse direction ("Voice of my translation": same as forward, my own replicated voice or a
  preset voice), applied to F8 switching and to "My reply"; a hint warns when both directions use one preset voice.

### Changed
- "My reply" shows a crossed-out microphone on the toolbar and floating panel while it is off.

## [0.6.1-beta] - 2026-12-14

### Added
- Live meeting transcription while recording: Gemini Transcribe Live (Live API, interim and final text, one
  connection per channel, session resumption past the 10-minute limit, fallback to the previous model name) or
  Whisper on phrases cut at pauses. Lines show in the transcript panes (Others / Me) and subtitles when translation
  is not running, and always go to `live_transcript.txt` and `live_subtitles.srt` in the meeting folder.
- After stopping, the summary is made from the live transcript at once; "recognise the whole recording again" keeps
  the slower, more accurate pass.

## [0.6.0-beta] - 2026-12-14

### Added
- Meeting recording without translation (toolbar "Meeting", Ctrl+Shift+R): the other side (PC sound except STRILA,
  an output's loopback or an input device) and my microphone on separate channels of `Meetings/<date>/meeting.ogg`;
  after stopping, a transcript labelled "Others" and "Me" and a detailed summary with decisions and action items.
- Local Whisper recognition (whisper.cpp via whisper-rs) as an alternative to Gemini Transcribe: no key needed for
  the transcript, audio stays on the computer. Model manager reads the whisper.cpp repository on Hugging Face (new
  models appear without updating STRILA), downloads with SHA-256 verification, flags changed models as updates,
  deletes one or all. Default model large-v3-turbo-q8_0. Official builds target x64 CPUs with AVX2.
- Updates and removal: "Check for STRILA updates" (GitHub releases, on demand only) downloads the installer, verifies
  SHA-256 and updates in place; "Remove everything downloaded" deletes ffmpeg, yt-dlp and all models; the
  uninstaller asks whether to remove settings, components and models as well.
- "My reply" also on the floating panel and in the right-click menus of the panel and subtitles.
- "My reply" toolbar button (F7): translates my microphone the other way into the virtual microphone in a parallel
  session; it can be switched on and off mid-conversation without restarting the forward session. While it runs,
  the forward session mutes my live voice in the virtual microphone so it is not heard twice.

### Fixed
- Toolbar items overlapped in a narrow window: toggles shrink to icons (names in tooltips) and the level meters,
  timer and rotation readouts are hidden when there is no room.
- My live voice in the virtual microphone again works in the forward direction of a single session.

## [0.5.0-beta] - 2026-12-13

### Added
- Both directions at once: a second, parallel session translates my microphone into the opposite language for the
  virtual microphone while the first one translates the other side for me; one dialogue, shared pause, voice and
  volumes. Ducking, original through STRILA and MQTT stay with the forward session.
- Windows installer (Inno Setup): per-user install without administrator rights, Start menu shortcuts, uninstall
  entry; offers the VB-Audio Cable page when no virtual microphone is installed.
- Original through STRILA: the source sound plays on the translation output with the speaker's voice removed by
  DeepFilterNet 3 (built in, about 30 ms delay); background = original minus speech; separate voice and background
  levels. Works with Device, Output (loopback) and File sources; recognition still gets the full original.
- Mixer in the toolbar: translated voice, original voice, background and ducking of other programs, applied live.
- Background-only dubbing for recordings: HT-Demucs (stem-splitter-core, ONNX Runtime) removes the original voice
  from the track under the dub; long media is processed in 10-minute pieces. In official (MSVC) builds.
- Components on the transcription page: ffmpeg, yt-dlp and the HT-Demucs model with download, update and delete,
  DeepFilterNet status, "Update all".
- Test ducking (3 s) button and a list of programs being ducked; ducking logged.
- Animated overview in the README (docs/media/strila-overview.gif, .mp4).

### Changed
- Ducking of other programs follows the translated voice on every output (headphones, virtual microphone, monitor),
  the level applies live, goes down to 5 % (default 20 %) and holds for 1.2 s after each phrase.
- README rewritten as a sequential description.

## [0.4.1-beta] - 2026-12-13

### Added
- Source "PC sound except STRILA": Windows process loopback that excludes STRILA's own process, so the original
  and the translation can play on one output without the translation looping back into recognition (Windows 11
  or Windows 10 2004+).
- Ducking of other programs in the Windows mixer while the translation plays, or always, down to 10 %; the
  recording is boosted by the inverse gain so recognition keeps the original at full level; volumes are restored
  after a stop and, after a crash, on the next start.

### Changed
- "System sound" is now "Output (loopback)", with a note that it also records the translated voice.

## [0.4.0-beta] - 2026-12-13

### Changed
- New name **STRILA** (Smart Translation; Smart TRanslation In Live Audio): `strila.exe`, `strila-node`, archives
  `strila-<version>-windows-x64.zip`, node image `ghcr.io/yevheniikhan/strila-node`, hub workers `strila-hub` and
  `strila-gw`, repository `yevheniikhan/strila`.

## [0.3.2-beta] - 2026-12-13

### Fixed
- HTTPS requests outside live translation failed with "Unknown Scheme: cannot make HTTPS request because no TLS
  backend is configured": downloading ffmpeg and yt-dlp, transcription, proofreading, summaries, translation and
  dubbing, glossary building, and Vertex AI tokens for service-account and ADC sign-in. All HTTP requests now go
  through one client with the Windows TLS stack attached (src/net.rs), with a regression test.

### Changed
- HTTP requests honour HTTPS_PROXY / ALL_PROXY when set.

## [0.3.1-beta] - 2026-12-12

### Added
- Timer (Sessions & prices): stop translation automatically after a duration or at a set time, and start it
  automatically at a set time once, every day or Mon–Fri. Warning one minute before the stop, a marker in the
  dialogue, a Timer readout in the top bar. The count runs from pressing Start and survives direction switches
  and reconnections; a start more than 10 min late (computer asleep) is skipped.

## [0.3.0-beta] - 2026-12-12

### Added
- Transcription page (docs/uk/transcription.md): audio/video files, links (yt-dlp, audio only) or the current dialogue;
  conversion to Opus 32 kbps mono before upload (~14 MB per hour); Gemini Transcribe 1 with word timestamps,
  speaker identification, language hints and a term vocabulary; txt/md/srt/json output, saved after every part.
- Smart proofreading with Gemini 4: a context pass (with optional Google Search) finds likely misrecognised names
  and terms, a correction pass fixes only those; report corrections.md with sources.
- Short and detailed summaries with strict no-filler style rules, saved as .md, .txt and .pdf
  (XeLaTeX/LuaLaTeX if installed, otherwise Microsoft Edge headless printing).
- Translation of transcripts with the profile instructions and glossary, an optional reviser pass,
  and dubbing with Gemini 3.8 TTS: per-speaker voices, timing fitted to the original (atempo up to a limit),
  video copied without re-encoding, translated track first, original second, translated subtitles track.
- Glossary builder with Google Search (topic and/or transcript), saved in the profile format.
- Subtitle broadcasting over MQTT (TLS, credentials in the OS store, JSON per line, retained status, last will).
- Tools management: ffmpeg and yt-dlp downloaded from official GitHub releases with SHA-256 checks.

### Changed
- Rotation limits capped at the ~10-minute Live API connection lifetime (hard ≤ 9.8 min).

## [0.2.3-beta] - 2026-12-10

### Added
- Automatic input level (AGC), on by default: lifts quiet speech, tames loud speech with a soft limiter, does not
  boost pauses or noise; adjustable maximum boost; a status hint when the voice stays too quiet.

## [0.2.2-beta] - 2026-12-10

### Added
- One-way glossary sections in profile files (`[glossary uk>en]`), applied only to that direction.
- Example profile: a separate UK → EN glossary for colloquial variants and abbreviations, and extra UK → EN instructions.

## [0.2.1-beta] - 2026-12-10

### Added
- Gemini 4 Live Translate (`gemini-4-live-translate`) is the default model. Saved settings that still used
  `gemini-3.5-live-translate-preview` are switched once; any other custom model name is kept.
- Translation instructions (`systemInstruction`): separate instructions for each direction, a glossary field and a
  glossary/profile file with `[instructions xx>yy]`, `[instructions all]` and `[glossary xx-yy]` sections. The glossary
  is flipped automatically for the reverse direction. Size estimate, preview of the exact text per direction.
- The instruction is sent with every new connection, so it holds across session rotations; the profile file is
  re-read at each rotation. If the server rejects it, translation continues without it and a warning is shown.
- Optional preset voice (`speechConfig`); empty keeps the model's speaker voice replication.
- `profiles/example-en-uk.txt`: a fictional example profile (EN ⇄ UK), bundled in the Windows package.

## [0.2.0-beta] - 2026-12-09

### Added
- Remote interpreter service (see `docs/uk/remote-service.md`):
  - `strila-node`, a headless build of the translation engine driven by JSON lines on stdin/stdout
    (`cargo build --no-default-features --bin strila-node`).
  - PulseAudio devices in the engine: `pulse:<sink or source>` as input or output (via `parec`/`pacat`).
  - Node image `ghcr.io/yevheniikhan/strila-node`: Zoom for Linux, Xvfb, PulseAudio wiring, VNC on localhost only,
    and an agent that connects out to the hub and accepts a fixed set of commands.
  - Hub on Cloudflare Workers (`hub/`): mobile control panel behind Cloudflare Access, roles, audit log,
    write-only encrypted secrets, interpreter management, Docker Cloud Sandboxes launch, OpenMail mailboxes
    and login codes, TOTP, live transcript and meters, node screen via noVNC.
  - CI: Linux headless tests, node image build and push, manual hub deployment.

### Changed
- The crate is now a library plus two binaries (`STRILA` with the `gui` feature, `strila-node` without it).

## [0.1.4-beta] - 2026-12-02

### Fixed
- The empty "egui window" could still pop up with subtitles on. Background threads now address only the main window
  explicitly (previously the translation thread asked egui for the "current" window, which could resolve to a
  subtitle or panel window mid-frame). A guard detects any window the app did not open, removes it on the next frame
  of the main window and records it in the log.

### Added
- With **Verbose log** on, the log also records eframe's window creation and removal, to diagnose window issues.

## [0.1.3-beta] - 2026-12-02

### Fixed
- An empty extra window titled "egui window" could appear while subtitles were on and the mouse moved. Cause: repaint
  requests for the subtitle and panel windows sent from the background thread could arrive between frames, and egui
  then created a new default window. Only the main window is now repainted from outside; the subtitle and panel
  windows refresh themselves (every 80 ms and 250 ms while translating).
- The dialogue name in the transcript header no longer runs under the header buttons; it is shortened with "…" and
  shown in full on hover.

## [0.1.2-beta] - 2026-12-02

### Added
- Virtual microphone (Audio → Virtual microphone): the translated voice goes into a virtual cable (VB-Audio Cable,
  VoiceMeeter) that Zoom / Meet / Webex use as a microphone; automatic cable detection; optional pass-through of your
  live voice with its own level, level under translation and ducking while the translation plays.
- `strila.exe` now has its own icon and version details (Windows resources, `build.rs`).
- The window title and the version tooltip show the build commit, e.g. `STRILA 0.1.2 beta · fd40bc4`.

### Changed
- New logo "equaliser": five vertical bars of different heights inside a circle silhouette. The window and taskbar
  icon is a white tile with the black mark and a thin grey border, so it stays visible on dark and light backgrounds;
  the toolbar mark is light on the dark theme; README switches to a light logo on GitHub's dark theme.
- Author is Yevhenii Khan.

### Fixed
- Interface stalls: vsync is off (three windows no longer wait for the monitor in turn), repaint requests are merged
  to at most ~30 per second, subtitle and panel windows no longer re-send size or position every frame when Windows
  rounds or clamps them, and the transcript draws only the last 300 lines (the full text stays in the dialogue files).

## [0.1.0-beta.1] - 2026-12-02

First public beta under the name **STRILA** (previously developed as *Uluelu*, and before that as the Python
prototype *LiveTranslatorUA*).

### Added
- Live speech translation through Gemini Live Translate (`gemini-3.5-live-translate-preview`), EN → UK by default,
  with original text, translated text and translated voice.
- Reverse direction with separate devices, switched with F8, the toolbar or the floating panel; both directions are
  kept in one dialogue.
- Four connection methods: Gemini API key, Google Cloud Agent Platform (Vertex AI) with gcloud ADC, service-account
  JSON or express key.
- Gap-free long sessions: *Overlap* and *Resume* rotation strategies, GoAway handling, automatic fallback when the
  server rejects context compression or resumption, audio buffering during reconnects, exponential back-off.
- Audio sources: input device, WASAPI loopback of any output, audio files (WAV, MP3, FLAC, OGG, M4A, AAC);
  channel selection and gain; silence gate.
- Main and monitor outputs with independent volume, test tone and voice-lag limit.
- Always-on-top subtitle window with seven presets and full styling; drag, wheel and context-menu control;
  click-through mode.
- Floating always-on-top panel with direction, start / stop, pause, voice, rotation timer, duration and cost.
- Dialogue saving: live TXT and JSONL; HTML, Markdown, CSV and SRT on stop; optional WAV recordings; Save as…
- Cost estimate per session and per dialogue with configurable prices.
- Rotating log with secret redaction and a one-click diagnostic report.
- Ukrainian and English interface; dark and light themes.
- New interface inspired by professional desktop tools: toolbar with segmented LED meters and timecode readouts,
  two-column transcript, right-hand settings inspector, status bar, vector icons, square corners throughout.
- Automatic migration of settings and stored keys from Uluelu and LiveTranslatorUA.
- GitHub Actions: Windows test and build on every push, packaged zip artefact, releases from `v*` tags.
