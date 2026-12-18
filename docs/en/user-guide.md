# STRILA: user guide

Version 0.6.2 beta · [Українська версія](../uk/user-guide.md)

## Contents

1. [What STRILA is](#1-what-strila-is)
2. [Installation](#2-installation)
3. [The main window](#3-the-main-window)
4. [Connecting to Google](#4-connecting-to-google)
5. [Audio: where to listen and where to speak](#5-audio-where-to-listen-and-where-to-speak)
6. [Recipes for Zoom, Google Meet and Webex](#6-recipes-for-zoom-google-meet-and-webex)
7. [Reverse translation](#7-reverse-translation)
8. [Subtitles](#8-subtitles)
9. [Floating panel](#9-floating-panel)
10. [Long sessions and connection rotation](#10-long-sessions-and-connection-rotation)
11. [Cost](#11-cost)
12. [Saving the dialogue](#12-saving-the-dialogue)
13. [Log and diagnostic report](#13-log-and-diagnostic-report)
14. [Troubleshooting](#14-troubleshooting)
15. [Where files are kept](#15-where-files-are-kept)
16. [Privacy and security](#16-privacy-and-security)

---

## 1. What STRILA is

STRILA translates live speech from one language into another (English ⇄ Ukrainian by default) using Google's
**Gemini Live Translate** model. The model receives a stream of audio and almost immediately returns:

- the original text (speech recognition);
- the translated text;
- a translated voice.

Latency is usually 1–3 seconds. STRILA adds everything needed for real meetings: device routing, subtitles on top
of all windows, a floating control panel, uninterrupted sessions longer than ten minutes, and saving and
exporting the dialogue.

**Requirements:** 64-bit Windows 10 or 11, an internet connection, and either a Gemini API key or a Google Cloud
project with billing enabled.

## 2. Installation

### Pre-built binary

[Releases](https://github.com/yevheniikhan/strila/releases) has two downloads.

The **installer** `strila-<version>-windows-x64-setup.exe` installs STRILA for the current user without
administrator rights, adds Start menu shortcuts and an uninstall entry in Windows Settings. If VB-Audio Cable is not
installed, its last step offers to open the VB-Audio Cable page. Run a newer installer over the old version to
update; settings are kept.

The **archive** `strila-<version>-windows-x64.zip` installs nothing: unzip it anywhere, for example
`C:\Programs\STRILA`, and run `strila.exe`.

On first launch Windows SmartScreen may say "Windows protected your PC", because the file is not code-signed.
Click **More info** → **Run anyway**.

The latest build of every code change is available under [Actions](https://github.com/yevheniikhan/strila/actions):
open the most recent successful run and download the `strila-windows-x64` artefact (requires a GitHub sign-in).

### Building from source

See [docs/building.md](../building.md). In short: `git clone`, then `build.bat`.

### Upgrading from earlier versions

STRILA migrates settings from the earlier **Uluelu** and **LiveTranslatorUA** (Python) versions automatically,
together with keys stored in Windows Credential Manager.

### Mac (Apple Silicon, beta)

1. Download `strila-<version>-macos-arm64.zip` from the release page and unzip it.
2. Drag `STRILA.app` into Applications.
3. The app is not signed with an Apple certificate, so on first launch right-click STRILA → Open → Open. If macOS still refuses: System Settings → Privacy & Security → Open Anyway.
4. Allow microphone access when macOS asks.
5. Video from YouTube and recordings need ffmpeg: `brew install ffmpeg`. STRILA downloads yt-dlp itself.

Differences from Windows: a Mac cannot capture "PC sound" without extra software. To translate Zoom or browser audio, install the free virtual device [BlackHole](https://github.com/ExistentialAudio/BlackHole) and choose it as the source; it also works as the virtual microphone for reverse translation. Background separation (HT-Demucs) is not in the Mac build yet.

**Languages.** On the Connection page set the input language (spoken) and the output language (translation); all 79 Gemini Live Translate languages are available. "Recognise the original separately" runs a recogniser told the input language; without it the translation model may write Ukrainian speech as Russian or Serbian.

## 3. The main window

![Main window (Ukrainian interface)](../images/main-dark-uk.png)

```
┌ STRILA 0.1.2 beta │ ▶ Start │ EN → UK │ UK → EN │ Pause  Voice  Subtitles  Panel │ INPUT ▮▮▮▮  SESSION  NEXT ROTATION  DIALOGUE ≈ ┐
├──────────────────────────────────────────────────────────────────────────────────────────────────────┬──────────┤
│ TRANSCRIPT  Dialogue_2026-12-02_10-02-11 · 1 session · 12 lines              [+] [↓] [↗] [▭] [×]    │ Settings │ ▣
│ ORIGINAL EN                              │ TRANSLATION UK                                         │ inspector│ ▣
│ 10:02:14 EN  Good morning, colleagues…   │ 10:02:14 UK  Доброго ранку, колеги…                    │          │ ▣
├──────────────────────────────────────────┴────────────────────────────────────────────────────────┴──────────┤
│ ■ Connected: connection #3        Connection #3 │ Reconnects 2 │ Input buffer 0.2 s │ Voice queue 0.8 s │ UA EN ◐ │
└───────────────────────────────────────────────────────────────────────────────────────────────────────────────┘
```

**Toolbar**

| Control | What it does |
|---|---|
| **Start / Stop** | starts or stops translation (F9). The button turns red while running. |
| **EN → UK / UK → EN** | translation direction (F8). Forward is blue, reverse is orange; the same colours mark language tags in the transcript and the button on the floating panel. |
| **Pause** | temporarily stops sending audio (F10); the connection stays open. |
| **My reply** | translates your microphone the other way in parallel (F7); can be turned on mid-conversation, see recipe C. |
| **Voice** | turns the translated voice on or off (F11); text and subtitles keep working. |
| **Subtitles** | shows or hides the subtitle window (Ctrl+L). |
| **Panel** | shows or hides the floating panel. |
| **Meeting** | records a meeting without translation (Ctrl+Shift+R), see section 12a. |
| **INPUT / OUTPUT** | level meters for incoming audio and the translated voice (green, amber, red, as in audio software). |
| **SESSION** | duration of the current run. |
| **NEXT ROTATION** | time until the planned connection swap; amber once STRILA is looking for a pause to swap. |
| **DIALOGUE ≈** | estimated cost of the whole dialogue in USD. |

**Transcript.** Two columns: original and translation, each sentence with a timestamp and language tag.
A grey italic phrase with a cursor is still in progress and may be revised by the model. Separators such as
`EN → UK · 10:02:11` mark the start of a session or a change of direction. Header buttons:
**new dialogue**, **save as**, **open HTML**, **open folder**, **clear screen**.

**Right-hand rail.** Six icons open the settings inspector: Connection, Audio, Subtitles, Sessions & prices,
Dialogue, Log. Click the active icon or the cross to close it. Drag the inspector's left edge to resize it.
Sections collapse when you click their headings.

**Status bar.** Status and error messages, connection number, reconnect count, buffered audio, voice queue
and the cost of the current session. On the right: interface language **UA / EN** and the theme switch.

## 4. Connecting to Google

Open **Connection** on the rail. It opens automatically on first launch.

### 4.1. Gemini API (AI Studio key): the simplest option

1. Go to [aistudio.google.com/apikey](https://aistudio.google.com/apikey) and create a key.
2. Enable billing for the key's project. On the free tier the model may be unavailable and Google may use
   the data you send to improve its models.
3. Paste the key into **API key** and click **Test connection**.

**Conversation with Gemini Live Duplex.** The Conversation tab starts a full-duplex voice conversation with
`gemini-live-duplex-1`: it listens and talks at once, decides when to reply, gives listening cues and may interrupt.
Roles: assistant, experimental interpreter for the profile's language pair, or a custom instruction. Settings:
model, voice (default Fola), speech language, thinking level, backchannel and interruption (LOW/HIGH), Google
Search, the profile's glossary as context, microphone, audio output (CABLE Input for Zoom or Meet) and volume. The
model is optimised for English; use headphones.

**Key security.** Below the field STRILA shows where the key lives (a fingerprint such as `AIza…9xQk`):

- in **Windows Credential Manager**, bound to your Windows account (default);
- in a file **encrypted with DPAPI** if the credential store is unavailable (only the same user on the same computer
  can decrypt it). Old unencrypted entries are migrated automatically;
- in the `GEMINI_API_KEY` environment variable;
- **in memory only** until the app closes, with "Don't store the key" ticked (stored copies are deleted).

Buttons: **Check key** (lists models), **Remove key** (from the app, the store and the file), **Restrict key** and
**Budget alerts** (Google Cloud console). Use a separate key for STRILA, restricted to the Generative Language API,
with a budget and alerts. The key is sent only in Google request headers, masked in logs and never passed to
yt-dlp, ffmpeg, the installer or local servers. If it may have leaked, delete it in Google AI Studio and create a new one.

### 4.2. Google Cloud Agent Platform (Vertex AI)

Google has renamed Vertex AI to **Gemini Enterprise Agent Platform**. This route suits you if you have Google
Cloud credits or a corporate project. The Live Translate model is available only in the **global** location.

One-off project preparation:

1. In the [Google Cloud Console](https://console.cloud.google.com/), select or create a project and link a
   billing account.
2. Enable **Agent Platform API** (`aiplatform.googleapis.com`); the **Enable Agent Platform API** button in STRILA
   opens the right page.
3. Make sure your account or service account has the **Vertex AI User** role (`roles/aiplatform.user`); see the **IAM** button.

Then choose a sign-in method.

**a) gcloud sign-in (recommended for a personal computer)**

1. Install the [Google Cloud CLI](https://cloud.google.com/sdk/docs/install).
2. Enter the **Project ID** and click **Sign in with gcloud**. A command window and a browser open for the Google
   sign-in. STRILA also runs `gcloud auth application-default set-quota-project <project>`.
3. Click **Test connection**.

The commands STRILA runs for you:

```bat
gcloud auth application-default login
gcloud auth application-default set-quota-project YOUR_PROJECT_ID
```

**b) Service account JSON (for shared or managed computers)**

1. Console: **IAM → Service accounts → Create**, grant *Vertex AI User*.
2. **Keys → Add key → JSON** and save the file.
3. In STRILA select the file with **Choose**. The Project ID is read from the file.

**c) Express key**

If you have an Agent Platform express-mode key, paste it into **Express key**. No Project ID is needed.

### 4.3. Model and languages

- **Model:** `gemini-4-live-translate` (default since 0.2.1; released on 2 December 2026): first translated words in
  under 2 s, 70+ languages, accepts instructions with a glossary. `gemini-3.5-live-translate-preview` is still listed.
  Saved settings that used 3.5 are switched to 4 once, on the first start of 0.2.1.
- **Translation voice:** empty = the model replicates each speaker's voice; a preset name such as `Kore` gives one voice.
- **Instructions and glossary:** separate instructions for each direction, a glossary (`term = translation`, flipped
  automatically for the reverse direction) and an optional profile file with `[instructions en>uk]`,
  `[instructions uk>en]`, `[instructions all]`, `[glossary en-uk]` (both ways) and `[glossary uk>en]` (one way) sections. The bundled
  `profiles/example-en-uk.txt` is a fictional example to copy and fill in with your own terms. The instruction is sent with every new connection, so it survives
  the ~10-minute connection rotations; field edits apply from the next start, profile file edits at the next rotation.
- **API version:** `auto` works in most cases.
- **Speaker language / Target language:** the forward pair. The reverse direction simply swaps them.
- **Repeat speech already in the target language:** when off (default), phrases spoken directly in the target
  language are not voiced again.

## 5. Audio: where to listen and where to speak

![Audio inspector](../images/audio-dark-en.png)

Open **Audio** on the rail.

### Source (speaker)

| Source type | When to use it |
|---|---|
| **Device** | a microphone or a virtual cable (e.g. `CABLE Output`). |
| **PC sound except STRILA** | everything other programs play, without the translated voice. The original and the translation share one pair of headphones or speakers, and the translation never loops back into recognition. Windows 11 or Windows 10 2004+. See below. |
| **Output (loopback)** | everything playing on a chosen Windows output (WASAPI loopback), including the translated voice if it plays there too. Send the translation to another device in that case. |
| **File** | WAV, MP3, FLAC, OGG, M4A, AAC: for tests and recordings. You can loop it and listen to the original at the same time. |

Also: **Channel** (L+R, left only, right only) and **Gain** for quiet sources. **Refresh devices** rereads the list
after you plug in headphones or install a cable.

**Automatic level** (on by default since 0.2.3) helps when you speak quietly or unevenly: it brings quiet speech up
to about −18 dBFS, tames loud speech without clipping and never boosts pauses or background noise. The boost rises
smoothly (up to 5 dB per second) and is capped by **Max boost** (18 dB by default). If the voice stays too quiet,
the status bar suggests moving closer to the microphone or raising its level in Windows. The **INPUT** meter shows
the level after this stage, i.e. what the model hears.

#### PC sound except STRILA: original and translation on one output

This mode records every program's sound through Windows process loopback with STRILA's own process excluded.
The translated voice never reaches the recording, so the model does not translate its own output, and no virtual
cables are needed.

**Duck other programs**:

- **While the translation plays** (default): other programs fade down when the translation starts and come back
  about 1.2 s after it ends.
- **Always**: the original stays quieter the whole time.
- **No**: volumes are left alone.

**Original volume** (20 % by default, i.e. −14 dB; 5 % at least) sets how much quieter the original gets. The
volume is changed per program in the Windows mixer. Windows records a program's sound after its volume, so STRILA
boosts the recording by exactly as much as it ducked: recognition always hears the original at full level. STRILA
restores the volumes when it stops; after a crash they are restored on the next start unless you changed them
yourself.

The slider applies at once, even during translation, and the same slider is in the toolbar Mixer. **Test ducking
(3 s)** turns all other programs down for three seconds and lists them, so you can see straight away whether Windows
lets STRILA control their volume. While translating, the programs being ducked and the current level are shown under
the slider. Ducking follows the translated voice in the headphones, the virtual microphone and the monitor output; with
the voice off the original is not ducked.

Limits: Windows may withhold DRM-protected audio from capture, and the new Microsoft Teams app has been reported
not to be captured by process loopback in some cases. Use **Device** with a virtual cable then.

#### Original through STRILA: remove the speaker's voice, keep the background

This works with the Device, Output (loopback) and File sources. STRILA takes the source sound, removes the speaker's
voice and plays the rest (music, applause, room sound) on the same output as the translation. The built-in
DeepFilterNet 3 model separates the voice with about 30 ms of delay, and the background is the original minus that
voice. Recognition still hears the full original.

To avoid hearing the original twice, the source program must play into a virtual cable rather than your headphones:

1. Install [VB-Audio Cable](https://vb-audio.com/Cable/).
2. In Zoom, the browser or a player choose the **CABLE Input** output.
3. In STRILA, on the Audio page, choose **Device** → **CABLE Output** as the source.
4. Turn on **Original through STRILA: remove the voice** and set **Original voice** (0 % by default) and **Background**.

A video file needs no cable. Both levels, and the translated voice, can be changed during a session in the toolbar
Mixer. The model is built for speech: singing and voices over loud music may not be removed completely.

### Translated voice

- **Main output:** where the translation plays. For meetings this is usually `CABLE Input` (participants hear the
  translation as your microphone) or your headphones.
- **Monitor (headphones):** an extra output so you can hear the translation while the main output goes to a cable.
- **Volume** per output; the wave button plays a test tone.
- **Max voice lag:** if the translated voice falls further behind than this, older fragments are skipped to catch up.

### Saving and buffering

- **Do not send silence:** audio below the threshold is not sent to Google, which saves tokens. **Hold** sets how
  many milliseconds after the last sound are still sent, so word endings are not cut.
- **Reconnect buffer:** how many seconds of audio STRILA keeps during a reconnect so that nothing is lost.

## 6. Recipes for Zoom, Google Meet and Webex

To let participants hear your translation, or to keep meeting audio separate from other sounds, you need a
virtual audio cable. A free option is [VB-Audio Virtual Cable](https://vb-audio.com/Cable/) (the **VB-Audio Cable**
button in Audio). After installation Windows shows `CABLE Input` (an output) and `CABLE Output` (an input).
Restart the computer.

### Recipe A. I am listening to an English meeting and want to hear and read Ukrainian

| Setting | Value |
|---|---|
| Source | **System sound**, output: the headphones or speakers Zoom plays on |
| Main voice output | your headphones |
| Direction | EN → UK |

Tip: lower the original volume in Zoom, or switch **Voice** off and rely on subtitles.

### Recipe B. I speak Ukrainian and participants should hear English

| Setting | Value |
|---|---|
| Source | **Device**: your microphone |
| Main voice output | `CABLE Input` |
| Monitor | your headphones (to check the translation) |
| In Zoom / Meet / Webex | microphone: `CABLE Output` |
| Direction | UK → EN |

### Recipe C. Two-way conversation in one meeting

Configure the forward direction as in recipe A and the reverse direction as in recipe B (see
**Reverse translation** below). Switch with **F8** or the floating panel: EN → UK while the other side speaks,
UK → EN while you speak. Both directions go into the same dialogue.

If switching is inconvenient, press **My reply** (F7) on the toolbar or turn on **Both directions at once** in the
**Reverse translation** section: it is the same switch. The button works mid-conversation too: while you listen to the
meeting, press F7 and the reverse session joins the forward one without a restart; press again to turn it off. Both
sessions run in parallel:

- the forward session listens to the source from the Source section (for example "PC sound except STRILA" or the
  loopback of your headphones) and translates the other side for you;
- the reverse session listens to your microphone (the reverse "Source (microphone)" device or, when that is "Same as
  forward", the microphone from the virtual microphone section or the default one) and translates you into the
  opposite language for the virtual microphone.

With the virtual microphone on and the reverse voice device left at "Same as forward", the translation of your own
speech does not play in your headphones. In Zoom, Meet or Webex choose **CABLE Output** as the microphone. The reverse
session writes into the virtual cable while the forward session listens to your main device or to other programs, so
your translation does not come back into the forward session.

Both sessions write to one dialogue; reverse lines use the reverse colour. Pause, voice and volumes apply to both.
These are two Gemini connections, so the cost doubles. Wear headphones: through speakers the reverse session would
hear the other side's translation.

### Streaming with subtitles (OBS)

Choose the **Chroma key for OBS** subtitle style, add a *Window Capture* source for `STRILA · subtitles` in OBS and
apply a *Chroma Key* filter with green.

### Virtual microphone: participants hear the translation

**Audio → Virtual microphone** does what recipe B does, with less setup:

1. Install [VB-Audio Virtual Cable](https://vb-audio.com/Cable/) and restart the computer. Windows does not let apps
   write into a microphone directly, so a virtual cable is required.
2. Turn on **Send the translated voice to a microphone**. STRILA finds the cable (`CABLE Input`, VoiceMeeter and so on)
   automatically, or you can pick it.
3. In Zoom / Meet / Webex choose the **CABLE Output** microphone. The exact name is shown below the list.

Options:

| Option | What it does |
|---|---|
| **Translation to microphone** | *Reverse only* (default): only the translation of your speech (UK → EN) goes to the microphone. *Both directions*: the other side's translation too. |
| **Translation volume** | volume of the translation in the microphone. |
| **Also send my live voice** | your real microphone is passed into the cable as well, so you are heard when you speak the meeting language or STRILA is paused. |
| **My voice under translation** | how much of your original voice is heard during reverse translation (0 % = translation only). |
| **Duck my voice** | your live voice becomes four times quieter while the translation plays. |

The virtual microphone works while STRILA is running (including when paused). When STRILA is stopped nothing goes into the
cable: switch Zoom back to your normal microphone.

## 7. Reverse translation

**Audio → Reverse translation (F8)** sets separate devices for the UK → EN direction:

- **Source (microphone):** "same as forward" by default;
- **Translated voice** and **Monitor:** can differ, for example `CABLE Input` for reverse and headphones for forward;
- **Voice of my translation:** "Same as forward", "My own voice" (the model replicates your voice) or one of the preset
  voices. If the forward direction uses a preset voice (for example Kore), choose a different one here, otherwise you
  and the other side sound the same.

The **My reply** button (F7) on the toolbar and the floating panel shows a crossed-out microphone while translation of
your microphone is off and a plain one while it is on.

"(same as forward)" means the device chosen for the forward direction is used. Switching direction while running
restarts the connection within 1–2 seconds; the dialogue continues in the same folder.

## 8. Subtitles

![Subtitle settings, light theme](../images/subtitles-light-en.png)

![Subtitles on top of other windows](../images/subtitles-overlay.png)

The subtitle window is transparent, borderless and always on top, so it shows over full-screen Zoom or a slide show.

**Mouse**

| Action | Result |
|---|---|
| Drag | move the window |
| Mouse wheel | change font size |
| Double-click | show or hide the original |
| Right-click | menu: size, width, alignment, position (bottom, top, middle), presets, clear, hide |

**Settings (inspector → Subtitles)**

- **Preset style:** seven thumbnails (classic, cinema, transparent, glass, light, projector, chroma key). Clicking
  applies a preset; every parameter can then be changed by hand.
- **Text:** font (any installed Windows font), size, bold, colour, opacity, alignment, lines on screen, line spacing,
  whether to show the unfinished phrase and whether to dim it.
- **Outline, shadow and background:** outline width and colour, shadow, background colour and opacity, padding.
- **Original in subtitles:** show the original above or below the translation, its colour and relative size.
- **Window and behaviour:** width, quick placement, hide after silence, line timeout, **click-through** (the window
  ignores the mouse; turn it off to drag the window again).
- **Sample text** shows an example even when translation is not running.

## 9. Floating panel

A compact bar that stays on top of everything and works when the main window is minimised.

![Floating panel](../images/floating-panel.png)

```
 ⋮⋮ ■ [ EN → UK ]  ⟳ 7:42   ◷ 0:31:05   USD 1.120 │ [Stop] [Pause] [Voice]
```

- **Grip** on the left: drag to move; double-click opens the main window; right-click opens a menu where you can hide
  the rotation timer, duration and cost.
- **Status light:** green running, amber starting or paused, grey stopped.
- **Direction button** in the direction colour: click to switch EN → UK / UK → EN.
- Then, as configured: time to rotation, session duration, dialogue cost.
- **Start / Stop**, **Pause**, **Voice**.

The panel remembers its position.

## 10. Long sessions and connection rotation

A single Gemini Live connection lasts a limited time (about ten minutes); the server then closes it, sending a
*GoAway* warning first. To keep the translation flowing, STRILA replaces the connection in advance.
Settings: **Sessions & prices**.

| Strategy | How it works | When to choose it |
|---|---|---|
| **Overlap** (default) | A new connection opens before the old one closes; the old one finishes the last phrase. No gaps. | almost always |
| **Resume** | The connection is resumed with a session handle, keeping context. A 1–2 s pause is possible. | when shared context across a long talk matters |

- **Soft rotation** (8 min by default): after this, STRILA waits for a natural pause in speech and swaps there.
- **Hard rotation** (9.3 min by default): the swap happens regardless, even mid-sentence.
- **Drain old connection:** how many seconds the old connection still delivers results after the swap.
- **Silence threshold:** what counts as a pause for a soft rotation.
- **Context compression (sliding window):** lets the server compress the conversation history. If the server
  rejects it, STRILA turns it off and reconnects automatically.

If the network drops, STRILA reconnects with increasing back-off, buffers incoming audio meanwhile and sends it once
the connection is back.

### Timer: automatic stop and start

The **Timer** section on the **Sessions & prices** page:

- **Stop translation automatically** either **after a duration** (1 min to 24 h, counted from pressing Start) or
  **at a set time** (HH:MM; if that time has already passed, it means the next day, so "00:30" works past
  midnight). Switching direction (F8) and reconnections do not reset the count. A warning appears in the status bar
  one minute before the stop, and the dialogue gets a "⏱ Translation stopped by the timer" marker.
- **Start translation automatically** at a set time: **once** (switches itself off after firing), **every day**
  or **Mon–Fri**. The start uses the current settings, including the translation direction.

The two can be combined, for example start at 09:55 on weekdays and stop at 11:30. The top bar shows a
**Timer** readout: the time left while translating, or "▶ 09:55" while waiting to start.

Automatic start works only while STRILA is open. If the computer was asleep and the start is more than 10 minutes
late, it is skipped (with a log entry) and the timer waits for the next occasion.

## 11. Cost

STRILA estimates cost from seconds of audio: **tokens per second** × duration × **price per 1M tokens**
(separately for input and output audio). The defaults in **Sessions & prices** match Google's price list at release
time; check current prices on [Gemini API pricing](https://ai.google.dev/gemini-api/docs/pricing) or the Agent
Platform price list and adjust if needed. Below the fields you see the estimated cost of one hour of continuous
translation.

This is an estimate: Google billing shows the exact amount. To save money, enable **Do not send silence**.

## 12. Saving the dialogue

A dialogue is created on the first run and saved in `Documents\STRILA\Dialogue_YYYY-MM-DD_HH-MM-SS`
(change the folder in **Dialogue**).

| File | When it appears | Content |
|---|---|---|
| `dialogue.txt` | immediately, written live | `[time] language text` |
| `dialogue.jsonl` | immediately, written live | one JSON record per line, for processing by other tools |
| `dialogue.html` | after stopping | a printable "original · translation" table with times and direction |
| `dialogue.md` | after stopping | the same table in Markdown |
| `original.srt`, `translation.srt` | after stopping | timed subtitles, e.g. for a meeting recording |
| `dialogue.csv` | after stopping, if enabled | for Excel |
| `sessionNN_input_16k.wav` | if enabled | incoming audio |
| `sessionNN_translation_24k.wav` | if enabled | translated voice |

Several runs (after a coffee break or a change of direction) are added to the same dialogue. Click
**New dialogue** ("+" in the transcript header) to start a new one. **Save as…** exports the current dialogue
to a format and location of your choice.

A `dialogue.jsonl` line:

```json
{"kind":"translation","lang":"uk","text":"Доброго ранку, колеги.","start":1764669734.2,"end":1764669736.9,"dir":"en>uk"}
```

`kind` is `original`, `translation` or `event`; `start` and `end` are Unix time in seconds.

## 12a. Recording a meeting without translation

The **Meeting** toolbar button (Ctrl+Shift+R), or **Meeting recording** on the **Transcription** page, records the
conversation without translating anything or sending anything anywhere while recording. The other side goes to the
left channel and your microphone to the right:

- **Others**: "PC sound except STRILA" (Windows 10 2004 and later), the loopback of a chosen output, or an input
  device;
- **Me**: a microphone, or the same one as for translation.

**Live** sets whether text appears while recording:

- **Gemini Transcribe Live**: interim text while someone speaks, final text after a pause. Each channel has its own
  connection (the live model does not separate speakers), so the cost doubles. A connection lasts up to 10 min and is
  renewed without losing text. Needs a Gemini key.
- **Whisper (local)**: audio is cut into phrases at pauses and each phrase is recognised on this computer as soon as
  it ends, so text appears a few seconds later. Nothing is sent. A fast model suits live use (large-v3-turbo-q5_0,
  small).
- **Off**: text only after stopping.

When translation is not running, lines appear in the transcript panes (Others on the left, Me on the right) and in the
on-screen subtitles. When translation is running, the panes stay with it and the meeting text goes to
`live_transcript.txt` and `live_subtitles.srt`, which grow after every line.

While recording, the button shows the time and the Transcription page shows both levels. After stopping, the tracks
are combined into `meeting.ogg` (`meeting.wav` without ffmpeg) in `Documents\STRILA\Meetings\YYYY-MM-DD_HH-MM`.
With **Make a transcript and summary right after stopping**, the same folder gets the transcript (TXT, Markdown, SRT,
JSON) and a detailed summary with decisions, action items and open questions. When the text was recognised live, the
summary is made from it straight away, without recognising the file again. **After stopping, recognise the whole
recording again** instead re-runs recognition on the file (Gemini Transcribe 1 with speakers, or Whisper with beam
search): more accurate but slower.

Recognition follows the Transcription page settings: Gemini or Whisper on this computer. With Whisper, lines are
labelled "Others" and "Me" by channel. Without a Gemini key you get only the Whisper transcript, no summary. Meeting
recording is independent of translation; both can run at once. Tell participants the meeting is being recorded.

## 12b. Translating a video (YouTube or a file)

On the **Transcription** page choose a file or paste a link, then pick a scenario under **Video translation:
scenario**. Clicking a card turns on translation and voice-over and sets every step; any option can then be changed
(the scenario shows as "custom setup"). The cards show the estimated cost per minute; below them, the steps of the
chosen scenario with the model of each step.

| Scenario | Recognition | Glossary | Translation | Voice | Background | ≈ USD/min* |
|---|---|---|---|---|---|---|
| Local | Whisper large-v3-turbo | profile | TranslateGemma 12B (Ollama / llama.cpp) | local server (e.g. ZONOS3-Mini) | HT-Demucs | 0 |
| Economy | Gemini Transcribe | Gemini 3.5 Flash-Lite | Gemini 3.5 Flash-Lite | Gemini 3.8 Flash-Lite TTS, one voice | ducked original | 0.015 |
| Standard | Gemini Transcribe, speakers | Gemini 4 Hydrogen + Google Search | Gemini 4 Hydrogen (+ proofreading) | Gemini 3.8 Flash TTS, a voice per speaker | HT-Demucs | 0.03 |
| Premium | Gemini Transcribe, speakers | Gemini 4 Carbon + Search, **review pause** | Gemini 4 Carbon + editor pass | Gemini 3.8 Flash TTS, **voices designed after the speakers** | HT-Demucs | 0.09 |

\* Gemini API prices as of December 2026; Flash and TTS double from 01/01/2027.

Steps are shown as a flowchart of numbered blocks with the model, result and status (`[...]` pending, `[RUN]`,
`[WAIT]` for you, `[OK]`, `[SKIP]`, `[ERR]`) joined by arrows. While the job runs, **Progress** at the top of the page
animates the active step: a running border, a segmented progress bar with a percentage and data packets moving
along the arrow towards it. Hovering a block shows the full model and result.

- **Glossary of this video**: terms, names, job titles and acronyms with established translations are taken from
  the transcript (optionally checked with Google Search) and saved as `glossary_en-uk.txt` in the results folder in
  profile format. Its terms feed proofreading and translation along with the profile.
- **Glossary review**: the job waits; click **Open glossary**, fix the translations, save and click **Continue**.
- **Spending check**: once the length is known, the job asks for confirmation if the estimate exceeds the
  **Spending limit** (USD 1 by default; 0 turns it off).
- **Automatic mode** (no pauses, no human input): the glossary model reviews and fixes the glossary instead of
  you (the draft is kept as `glossary_en-uk_draft.txt`), and the spending limit becomes a hard stop before any
  translation or voice-over spend. It works with every scenario.
- **Reliability and resuming**: long Gemini 4 answers (`finishReason: CONTINUATION`) are continued with the
  continuation token; translation runs in smaller parts, three at a time, with retries and splitting; a few failed
  voice-over phrases no longer stop the video. Each job folder keeps `job.json`: if a job stops, press Start again
  with the same link or file and STRILA continues in the same folder, reusing the download, recognition, glossary
  (with your edits), proofreading, finished translation parts and voiced phrases.
- **Step models**: each step (recognition, glossary, proofreading, translation, voice design, voice-over, summaries)
  can use its own model; every list accepts a typed model name. Model lists, prices and the recommended models of
  each scenario come from `catalog/models.json` in the repository and from the Gemini API model list for your key,
  so new models appear (marked "new") **without a new STRILA version**; refreshed daily or with "Refresh model
  list". A retired model is replaced automatically with a note in the job log.
- **Voices designed after the speakers** (Voice design): Gemini describes each speaker's voice in words and Gemini
  3.8 TTS creates a new voice from that description (descriptions in `voices.txt`). The voice is not cloned: Google
  allows replication only with the speaker's own recorded consent.
- **Local engines**: any OpenAI-compatible server. Translation: `ollama pull translategemma:12b`, address
  `http://localhost:11434/v1`. Voice: `/v1/audio/speech`, e.g. ZONOS3-Mini at `http://127.0.0.1:1919/v1`, model
  `zonos3`. **Check server** lists models and voices. The Google key is never sent to local servers; STRILA warns
  when an address is neither on this computer nor https.

The result is `<title>_uk.mp4` (or `.mkv`) with the translated track first, the original second and translated
subtitles; the video is not re-encoded. See also [transcription.md](../uk/transcription.md) (Ukrainian).

## 13. Log and diagnostic report

**Log** shows technical events: connections, rotations, server errors.

- **Report for Claude** collects system details, settings (without keys), recent events and the last 500 lines of
  the log file, saves them to a file and copies them to the clipboard. Paste the report into a chat to get help.
- **Verbose log** adds internal detail, useful when tracking down a fault.
- API keys, access tokens and passwords are replaced with `***` in logs and reports.

## 14. Troubleshooting

| Symptom | Likely cause and fix |
|---|---|
| `HTTP 404` when testing | wrong model name or API version. Restore `gemini-4-live-translate` and `auto`. For Agent Platform the location must be `global`. |
| `HTTP 401` / `403` | invalid key, billing disabled, Agent Platform API not enabled or *Vertex AI User* role missing. For gcloud, run **Sign in with gcloud** again. |
| `HTTP 429` | quota or rate limit exhausted. Wait or raise the quota in the Console. |
| Test passes but no text appears | no input audio: watch the **INPUT** meter, choose another source or raise **Gain**. If no audio arrives for more than 10 seconds, STRILA warns you in the status bar. |
| Reverse translation does not hear me | in **Reverse translation** the source should be "(same as forward)" or your microphone, not `CABLE Output`. |
| Participants hear an echo or themselves | the main voice output and the source must not be the same cable. |
| The translated voice drifts further behind | lower **Max voice lag**, or switch **Voice** off and read subtitles. |
| Subtitles cannot be dragged | is **Click-through** on? The window then ignores the mouse. |
| Subtitles went off screen | subtitle menu (right-click) or the inspector: **Position → Bottom**. |
| Missing or garbled characters in subtitles | pick another font, for example *Segoe UI* or *Arial*. |
| SmartScreen blocks the app | **More info → Run anyway**: the file is not code-signed. |
| A short gap every ~10 minutes | check that the strategy is **Overlap**; the log should mention a rotation. |

If the problem persists, click **Log → Report for Claude** and send the report.

## 15. Where files are kept

| What | Path |
|---|---|
| Settings | `%APPDATA%\STRILA\settings.json` |
| Logs and reports | `%APPDATA%\STRILA\logs\` (`app.log`, up to 5 files of 5 MB) |
| Keys | Windows Credential Manager, service `STRILA` (fallback `%APPDATA%\STRILA\secrets.json`) |
| Dialogues | `Documents\STRILA\` (configurable) |
| Meeting recordings with transcripts and summaries | `Documents\STRILA\Meetings\` |
| ffmpeg, yt-dlp | `%LOCALAPPDATA%\STRILA\tools\` |
| Whisper models | `%LOCALAPPDATA%\STRILA\models\whisper\` |
| HT-Demucs model | `%LOCALAPPDATA%\StemSplitter\stem-splitter-core\cache\models\` |

To reset everything, close STRILA and delete `%APPDATA%\STRILA`.

### Updates and removal

On the **Transcription** page, **Updates and removal** has **Check for STRILA updates**, which looks at the GitHub
releases page. When a newer version exists, **Download and install** downloads the installer, verifies its SHA-256,
runs the update over the current version and closes STRILA; the program opens again afterwards with its settings.
STRILA never checks for updates on its own.

Components are updated separately: ffmpeg, yt-dlp and HT-Demucs under **Components** (with **Update all**), Whisper
models under **Whisper models** (**Check for new models** shows new and changed models).

**Remove everything downloaded** deletes ffmpeg, yt-dlp, the Whisper and HT-Demucs models, and keeps settings, keys,
recordings and transcripts. To remove the program, open Windows Settings → Apps → STRILA. The uninstaller asks whether
to remove settings, components and models too. It never touches recordings, transcripts or dialogues in Documents,
and API keys stay in Windows Credential Manager (service `STRILA`), where you can delete them by hand.

The key can also come from the `GEMINI_API_KEY` (or `GOOGLE_API_KEY`) environment variable when the field is empty.

## 16. Privacy and security

- Audio and text go only to Google: the Gemini API or your own Google Cloud project. On the Gemini API free tier
  Google may use data to improve its models; on the paid tier and on Agent Platform it does not (see Google's terms).
- STRILA has no servers of its own, no analytics and no telemetry.
- Dialogues and recordings stay on your computer.
- API keys live in Windows Credential Manager or a DPAPI-encrypted file, or in memory only (see 4.1); they are masked
  in logs and never passed to other programs or local servers.
- Video translation has a spending limit: the job pauses for confirmation when the estimate exceeds it.
- Tell participants and get their consent before recording audio or translating a conversation.
