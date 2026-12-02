# Changelog

All notable changes to STRILA are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses [SemVer](https://semver.org/).

## [Unreleased]

### Changed
- New logo "equaliser": five vertical bars of different heights inside a circle silhouette (window icon, toolbar,
  `assets/logo.svg`). The author is now Yevhenii Khan.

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
