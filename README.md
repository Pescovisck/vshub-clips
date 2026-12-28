# VSHUB Clips

VSHUB Clips records your matches of THE FINALS, finds the best moments and turns
them into videos ready to post. It also keeps your stats and shows what went
wrong in the matches you lost. It's a free, open source Windows app from
[Versus Hub](https://vshub.io).

It runs in the tray and needs nothing from you while you play. It never touches
the game: everything it knows, it reads off the screen.

**[Download the latest version](../../releases/latest)** · [What's new](CHANGELOG.md) · [What's planned](../../issues)

The app is in early development. Version 1.0.0 will be the first full release.

![The Stats page, with K/D over time](docs/screenshots/stats.png)

## What it does

### Clips and reels

- **Your old videos count too.** Import a folder of videos from any recorder.
  Full matches join your matches and stats, clips join your highlights.
- **Highlights, found for you.** Elims close together, team wipes, paybacks,
  double revives and the elim that won the match. With your microphone in the
  recording, moments that made you laugh or shout count too.
- **Reels.** Click the moments you want, drag them into order and create one
  video, or let the app pick the best. Transitions are added for you, and you can
  put your own music under it.
- **Captions.** Off until you turn them on: what you say is written on the video, on your
  own PC, and you can fix the words before you create it. Friends on Discord can have
  captions in their own colors.
- **Reel of the night.** Off until you turn it on in Settings: closing the game makes
  one vertical video of your best moments since you started playing.
- **Layouts.** Make videos vertical, wide, square, portrait 4:5 or a size of your
  own. The kill feed, health and other parts of the game's display can be moved
  around the action, along with your own title, banner and images.
- **Videos.** Everything you've made in one place. Filter by shape, weapon or map,
  open a reel again to change it, and keep track of what you've posted.
  Copy for Discord makes a small copy you can paste straight into a chat.
- **Clips by hand.** Watching a replay, press C to start a clip, and I and O to
  set where it starts and ends. Clips are saved in the original quality.

![The Layouts page, with a vertical layout open](docs/screenshots/layouts.png)

### Replays and match review

- **Every match on a timeline.** Click any elim, death, assist or revive to watch
  it. All the rounds of a tournament are kept together.
- **What cost you the match.** The moments that hurt most, worst first: team
  wipes, lost fights, going down in the last minute, or the same player getting
  you again and again.
- **Match card.** A picture of a match with the result, your numbers and your best
  weapon, to copy into a chat or save. Other players' names stay off it unless you add them.
- **The whole lobby.** A scoreboard like the game's own, with everyone who
  played, including people who left early.

### Stats

- K/D, win rate, elims and revives over time.
- Your record by map, mode, build, weapon, teammate and opponent. Every number
  opens the matches behind it.
- Patterns over many matches: what your wins have in common, what keeps going
  wrong, and the maps, weapons, builds and teammates that make a difference.
- Your rank and rank score after each ranked match, and how they change over time.

The pictures on this page show sample data.

## Getting started

You need Windows 11 with the English language pack, which Windows uses to read
the text on the screen. Windows 10 is untested.

1. Download the `setup.exe` from the [latest release](../../releases/latest) and
   run it. It installs for your user only and doesn't ask for an administrator.
   Windows may warn you about an unknown publisher, because the installer doesn't
   have a Windows code signing certificate.
2. Fill in your in-game name when the app opens. That's how it tells your elims
   and deaths from everyone else's. The other choices can stay as they are.
3. Let the app check that recording works: it records 6 seconds, plays them back and
   tells you what to do if something's wrong. Open THE FINALS first to check the
   game too. **Check recording** in Settings does it again.
4. Play. Your match is under **Matches** when it ends, and its best moments are
   under **Highlights**. If the app wasn't sure of a name or a weapon, the match's
   page asks you, and it learns from your answers.

From 0.9.2 on, new versions show as an **Update** button at the top of the app. Updating keeps
your recordings, clips, layouts and settings, and waits until THE FINALS is closed
and no video is being saved.

**Coming from Finals Replay?** VSHUB Clips opens the same recordings and copies
your settings the first time. Only one app records at a time: while Finals Replay
is running, VSHUB Clips just shows its matches.

## Settings worth knowing

| Setting | Default | |
|---|---|---|
| Quality | Low | Low 720p30 (about 1.2 GB an hour), Medium 900p30 (2.3 GB), High 1080p60 (4.5 GB) or Max, up to 1440p120 (18 GB). Clips can't be sharper than the recording. |
| Games to record | All | All, ranked only, or the modes you choose |
| Microphone | Off | Records your voice with the game |
| Find when you laugh or shout | On | Only works with the microphone on |
| Captions from your voice | Off | Downloads 190 MB once, and keeps your voice by itself next to new recordings |
| Friends on Discord too | Off | For captions: keeps what Discord plays by itself next to new recordings, and downloads 43 MB once |
| Storage limit | 40 GB | Over the limit, the oldest matches lose their video first. Their stats stay. |
| Delete old match videos | Never | Deletes the video of matches older than 7 to 180 days. Their stats, your saved clips and matches you keep (the pin in Matches) stay. |
| Start with Windows | On | Opens hidden in the tray |

## Your privacy

Recordings, stats and clips stay on your PC, and there's no account. Listening for
laughs and shouts happens on your PC too, and only the times are kept. So does writing
captions. For those your voice is also kept by itself, in the `voice` folder next to the
recordings, until the video of the match is deleted. If you turn on captions for friends,
the same goes for what Discord plays, in the `friends` folder: let your friends know. What
tells their voices apart is worked out when captions are written, and never kept.

The app goes online to look for new versions on GitHub, which you can turn off,
and to download the public leaderboard when it compares your rank score with the
Top 500 and saves your own score from it. If you turn on captions, it downloads what
writes them from Hugging Face, once. None of these send anything about you or your matches. What the app learns from
your answers is kept in `taught.json` in the recordings folder.

## Where your files are

| | |
|---|---|
| Recordings, clips and music | `%USERPROFILE%\Videos\Finals Replay`, unless you chose another folder |
| Settings and logs | `%APPDATA%\VSHUB Clips` |
| Layouts and your current reel | `%LOCALAPPDATA%\io.vshub.clips` |
| Small copies for Discord | `%TEMP%\VSHUB Clips`, deleted after a day |

## Questions and problems

[Open an issue](../../issues/new) and say which version you have, which is at the
top of Settings. If the app misread a match, a screenshot of the scoreboard helps.

---

## For developers

### How it works

```
game window ─► capture ─► GPU H.264 encoder ─► 2-minute MP4 files
                  └─► about 3 frames a second ─► text recognition ─► detection ─► match report
```

The app is written in Rust on Windows' own APIs, with a [Tauri 2](https://tauri.app)
window and plain HTML and JavaScript in `ui`. It doesn't use Python, Node or ffmpeg.

- **Recording** uses Windows Graphics Capture and your graphics card's encoder. A
  crash loses at most one 2-minute file.
- **Reading the screen** uses the text recognition built into Windows. It works
  from the game's own display settings, so other resolutions, screen shapes and
  HUD sizes are supported.
- **Detection** treats everything it reads as a claim and checks it against the
  match clock, the kill feed and the scoreboard. The top of
  [`app/src/lib.rs`](app/src/lib.rs) explains the layers.
- **Weapons** are recognized by comparing kill feed icons with the numbers in
  `app/assets/weapons.json`, and with the icons you named yourself.
- **Laughs and shouts** are heard by a 3 MB cut-down version of Google's
  [YAMNet](https://github.com/tensorflow/models/tree/master/research/audioset/yamnet).
- **Captions** are written by [whisper.cpp](https://github.com/ggml-org/whisper.cpp), built
  into the app, with OpenAI's Whisper small model.

### Building

You need Windows, Rust, the Visual Studio C++ Build Tools, CMake on your `PATH` (those
tools come with one) and [LLVM](https://releases.llvm.org), for its `libclang.dll`. Set
`LIBCLANG_PATH` to its folder if it isn't found. Run cargo in `app`, which has its settings.

```powershell
cd app
cargo build --release          # target\release\vshub-clips.exe
cargo test --lib
npx "@tauri-apps/cli@^2" build # the installer, in target\release\bundle\nsis (needs Node)
```

Releases can publish to YouTube. A build of your own hides it until it has a Google client id.
See [docs/youtube.md](docs/youtube.md).

To work on the interface without Windows or the game, run
`python devtest/range_server.py 8765 .` in the repository's folder and open
`http://localhost:8765/ui/index.html`. It runs on sample data.

### Tools

`hud-replay` is built along with the app and runs detection over saved material:

```
hud-replay replay <diagnostics folder> --player NAME [--reocr]   run detection again
hud-replay ocr <screenshot> --player NAME                        show everything read from a picture
hud-replay rebuild <session.json> [out.json]                     work a saved match out again
hud-replay vod <video.mp4> --player NAME                         read a match from a video file
```

With **Diagnostics captures** on in Settings, each match saves what these need in
the `diagnostics` folder of your recordings. The screen areas and text patterns are
in [`app/assets/hud_profile.json`](app/assets/hud_profile.json); a copy in
`%APPDATA%\VSHUB Clips` is used instead, without rebuilding.

### Versions and releases

New features raise the middle number, and fixes raise the last one.

1. Change the version in `app/Cargo.toml`, `app/Cargo.lock` and
   `app/tauri.conf.json`, and add its section to `CHANGELOG.md`.
   The changelog has one section per published version: a build that's only for
   testing gives the newest section its number instead of getting its own.
2. Run `cargo test --lib` on a Windows PC. GitHub Actions only builds releases.
3. Merge to `main`. GitHub builds the installer and publishes it under Releases
   with that section of the changelog, once per version. If a build fails, run the
   Release workflow by hand on `main`.

Publishing a release offers it to installed apps, which only accept updates signed
with the project's key. The public half is in `app/tauri.conf.json`. The private half
is the repository secret `TAURI_SIGNING_PRIVATE_KEY` and is kept nowhere else, except
a safe backup. Each release is signed and checked before it's published. Apps look for
updates without an account, so the repository in `plugins.updater.endpoints` has to be
public.

A fork needs its own address there and a key of its own, made once with
`app/tools/new-update-key.ps1`.

## Credits and license

VSHUB Clips grew out of [Finals Replay](https://github.com/QuentinSoftpaw/finals-replay)
by QuentinSoftpaw, which built the recording and match reading it stands on. You can
[support its author on Ko-fi](https://ko-fi.com/quentinsoftpaw).

Copyright (C) 2026 QuentinSoftpaw and Versus Hub. VSHUB Clips is free software under
the [GNU General Public License](LICENSE), version 3 or later, and comes without any
warranty.

That license doesn't cover:

- The Versus Hub and VSHUB names and logos.
- The Gasoek One, Geist and Saira fonts, which are under the SIL Open Font License
  (`ui/fonts/OFL.txt`).
- The icons, which are [Lucide](https://lucide.dev), under the ISC License
  (`ui/icons-license.txt`).
- The voice model, which is under the Apache License 2.0
  (`app/assets/voice-license.txt`).
- whisper.cpp, by Georgi Gerganov and others, which is under the MIT License
  (`app/assets/captions-license.txt`).
- The model that tells voices apart, WeSpeaker's ResNet34 trained on VoxCeleb, which is
  under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). It isn't part of the
  installer.
- The text models, made from PaddleOCR's PP-OCRv6 as packed by RapidOCR, under the Apache
  License 2.0 (`app/textnet/license.txt`).
- The map pictures (`ui/img/maps`), rank icons (`ui/img/ranks`) and other artwork from
  THE FINALS, which belong to Embark Studios.

On PCs with a fast graphics card the app downloads, once, what it reads videos with there: ONNX Runtime
(MIT) and DirectML (Microsoft's own license).
For captions it downloads OpenAI's Whisper small model (MIT). They aren't part of the installer.

VSHUB Clips is a fan project. It isn't affiliated with or endorsed by Embark Studios.
THE FINALS is a trademark of Embark Studios AB.
