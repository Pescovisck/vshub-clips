# Changelog

VSHUB Clips has its own version numbers, starting at 0.1.0. It was split off
from Finals Replay 0.5.0. The middle number goes up for new features, the last
one for fixes and small changes. Every build has its own number, also the ones
only made for testing, so some numbers are skipped here: what was new in those
is under the version that was published after them.

## 0.27.0 (2027-01-01)

- **Auto-montage presets & visual impacts:** Curated **Clean**, **Montage**, and **Hype** editing presets
  coordinating effect mix, transition pacing, beat-sync reach, and GPU **Beat impact effects** (micro
  screen-shake, RGB chromatic split, kill-flash/vignette pop, and punch zoom) timed to the actual
  elimination frame without distorting HUD crops or overlays.
- **Tempo-locked beat sync & Beat Marker Editor:** Kick-focused BPM estimator and dynamic-programming beat
  tracker with 4/4 downbeat locking, **Beat Marker Editor** modal (interactive zoomed waveform, playback
  transport/skip/speed, drag/nudge/preview markers, density selector, and permanent per-song persistence in
  `<recordings>/music/beats.json`), compact mini-waveform preview in the Music step, **Reorder clips to fit
  beats** (keeping the finale last), **Match song ending** (4-band spectral + beat-locked outro splice with
  equal-power crossfade), and **multi-song playlists** with video coverage indicator.
- **Highlights & Videos workflow:** Per-day/folder **Add all** / **Remove all**, flexible weapon-reel length
  picker (`1–10 min` or `All clips`), persistent **Used** badges and **Hide used** filter, quiet-time
  trimming for imported clips, streamlined toolbar with icon-only card actions, and custom VSHUB
  confirmation dialogs.
- **Community Analytics v2 & live backend:** Live `clips.vshub.io` backend with historic THE FINALS patch
  notes, season and patch timeframe filters, team compositions, comp matchups, and loadout synergies;
  redesigned Community dashboard with a sticky filter sidebar, visual weapon fairness/win-rate chart,
  dynamic Embark leaderboard Ruby cutoffs, and Wilson 95% confidence intervals.
- **Post-match feel popup, expanded OCR & reliability:** Non-intrusive post-match rating corner popup
  (`WS_EX_NOACTIVATE`), expanded OCR telemetry (map variants/weather, cashout flow, world events, killfeed
  headshots, console/PC flags, equipped weapons, death recap), explicit state-machine hardening for reliable
  startup and capture, and full English, Spanish, and Portuguese (Brazil) localization.

## 0.26.0 (2026-12-30)

- One **Effects** switch in the reel instead of separate switches for transitions, slow motion and zoom. With it on,
  transitions, slow motion and zoom are mixed across any elim in your clips, and the video ends on its last elim
  with a fade to black. Turn it off for a single clip with the button on that clip.
- Highlights now follow a strict 5–15 second window (trimming idle gaps out of slow team wipes, paybacks and long
  streaks), and reels with **Effects** on automatically splice idle middle gaps between elims with transitions.
- Captions for your friends on Discord too, each in their own color. Turn on Friends on Discord too in Settings >
  Audio. New matches then also keep what Discord plays, by itself on your PC, until the match's video goes. It's off
  unless you turn it on, and needs a download of about 43 MB. Tell your friends that they're recorded.
- In the reel, captions are now one **Captions** switch with a link to Settings to add friends on Discord.
- Interface languages: **English**, **Spanish** and **Portuguese (Brazil)** in Settings > App (English by
  default). Keep THE FINALS in English so the app can read the screen.
- Renamed the first tab from **Tonight** to **Session** and refined the top bar so navigation icons stay visible
  (stacking cleanly above smaller labels in narrower windows) without overlapping the game status indicator.
- **How did this match feel?** rating (1–5) on every match, plus the new **Community** page with opt-in anonymized
  sharing preview, breakdowns by map, build, weapon and rank (with sample sizes), and one-click JSON/CSV open data
  downloads.
- Old recordings: small misreads of an opponent's name in the kill feed no longer create fake double elims.
- Overhead test reports now record active quality, codec (H.264/AV1), voice/Discord settings and frame-time cost in
  ms, with an **Open last report** button in Settings > Advanced.
- When several people talk at once, everyone is heard on their own, and their captions show at the same time.
- Check the words shows who says each line, and you can change it.
- Captions are written faster when there's silence in a clip.

## 0.24.2 (2026-12-27)

- Captions in reels: what you say is written on the video, in step with slow motion too. Turn them on in the reel's
  Clips step, then use Check the words to fix, take out or add lines before you create the video. It works in 20
  languages. It's off unless you turn it on, as it needs a download of 190 MB. The words are written on your PC,
  and your voice isn't sent anywhere.
- With captions on and your microphone in the recording, new matches also keep your voice by itself, so the game's
  commentators don't end up in your captions. It goes when the match's video goes. For older clips all of the
  sound is used, so there you may have to take out lines that aren't yours.

## 0.23.1 (2026-12-27)

- Slow motion and zoom in reels: turn on either or both, and the last elim of every clip is slowed down, or the
  picture moves in on your crosshair. The game's sound slows down along with it, and your music plays on. The
  button on a clip in the reel turns it off for that one. Both are off unless you turn them on.
- Stats > Patterns: what repeats over many matches. It compares the matches you win with the ones you lose, shows
  what keeps going wrong, and tells you when a map, weapon, build, teammate or moment in a session clearly makes
  a difference. Differences that could still be luck are said to be just that. Each pattern opens the matches
  behind it, at the moment itself when there's video.
- Matches from videos aren't in the patterns: people keep the ones they won, so they can't show what wins.

## 0.21.4 (2026-12-27)

- Tonight compares your session with your usual: K/D, win rate, elims and revives, against your own earlier
  matches in the same modes. If something went wrong clearly more often than usual, it gives you one thing to
  work on, with the moment that shows it.
- Videos you imported stay imported after an update. When a new version sorts them better, it goes through what
  it already read quietly in the background, without showing it as a new import. The same goes for another
  name you add, and for trying a video again that couldn't be read.
- Small pictures of videos no longer turn out black now and then.

## 0.20.1 (2026-12-27)

- Importing videos no longer leaves the app holding gigabytes of memory. The small pictures on the import
  page, Highlights and Videos each kept a video open; now they're only pictures.
- The app uses less memory while it's in the tray or minimized.
- Match card: a picture of a match with the result, your numbers, the score and your best weapon. Open a match
  and press Match card, then copy it into a chat or save it. Your name can be left off, and your teammates'
  names are only on it if you add them.
- Settings > Storage: let the app delete the videos of matches older than 7 to 180 days. It's off unless you
  turn it on, and tells you first how many matches lose their video. Results and stats stay, and so do saved
  clips, reels and videos you imported.
- Keep a match with the pin in Matches, or "Keep video" on its page: its video isn't deleted to free up space,
  by age or by the storage limit.
- When the oldest match lost its video to the storage limit, the next one could lose its first minutes. Not
  anymore.
- The contracts next to the scoreboard no longer decide a match's mode. A Heavy Hitters clip came out as
  Power Shift because of one.
- More videos from World Tour are recognized as Cashout, also when half of the title is covered.
- Modes such as Team Deathmatch and Heavy Hitters no longer say "tournament".
- "What went wrong": a death is counted in one team wipe, not in two that follow each other closely.
- The window's own buttons stay on screen in a small window, also beside the update button.
- The import bar shows the time left first, so a small window doesn't cut it off, and no longer counts
  videos that were deleted.
- "Correct" on a match from a video shows how the match ended as the app read it.
- Choosing an event mode by hand also puts the match on that event's map.
- Graphs show the year when they cover more than one.

Videos you already added are sorted again once. That's quick: they aren't read again.

## 0.19.1 (2026-12-27)

- Import your videos: a page that shows videos from any recorder being read and sorted into full matches
  and clips. Each match says what it was known by. If one is in the wrong place, move it with one click.
- Full matches from your videos are in Matches and Stats now, on the day they were recorded and marked
  "From a video". Clips only go to Highlights.
- See all your matches, only the ones this app recorded, or only the ones from your videos, in both
  Matches and Stats.
- If the app couldn't read a match's mode, map or how it ended, it asks you. A match with no known end
  stays out of your stats until you answer. You can correct the others too.
- A match that's in two videos, or that this app recorded as well, counts once.
- A match from a video can be corrected on its own page too: its mode, its map, how it ended, or that it's
  only a clip.
- While your videos are imported, a bar on every page shows how far it is. Click it to watch them being
  sorted, or pause it there. When it's done it says how many matches and clips there were, and if any need
  an answer from you.
- Importing videos tells how long it still takes, from how fast it's going on your PC.
- Choose how much of your PC importing uses: Light, Balanced or Fast. It starts at Balanced, and you can
  change it while videos are being read, on the import page, on the bar and in Settings.
- Your elims are counted better in videos: a name that was only read in part no longer counts an elim
  twice, and what happened before a clip starts isn't counted in it.
- With a fast graphics card, the kill feed in your videos is read on it. It finds faint names that
  Windows' text reader misses. The app downloads what it needs for that once, about 16 MB, and reads
  the videos you already added again. Without such a card everything works as before.
- If you played under another name in some videos, the app notices and asks if it was you.
- Limited-time and past modes: Heavy Hitters, Blast Off, Bank It, Bunny Bash, Close Quarters, Dragon's
  Claim, Ghoul Rush, Head 2 Head, Heaven or Else, Jingle Blast, Orbital Hitters, Smoking Guns, Snowball
  Blitz, Solo Bank It, Steal the Spotlight, Super Cashball and Terminal Attack. They have a group of their
  own in the list, and their arenas are in the list of maps.
- Advertising boards behind the kill feed no longer count as someone eliminating you.
- Smaller recordings: with a graphics card that can record in AV1, matches take about 30% less space and
  look about the same. Turn it on in Settings, under Recording. It's off until you do. If it doesn't work
  on your PC, recording goes on in H.264.
- Whole matches and clips you save from AV1 recordings are converted to H.264, so they play anywhere. That
  also goes for videos from other recorders that aren't H.264.
- "Import videos" is on Highlights too, and opens the same page as on Matches.
- Recording no longer leaves an empty file behind when a match ends just before the next part starts.
- Matches from another year show the year.
- Drag the window from anywhere on the top bar, tabs and logo included. A click on a tab still opens it.

## 0.15.2 (2026-12-27)

- Highlights from recordings you already have: on Highlights, open "Old recordings" and add a folder
  of THE FINALS videos, from any recorder. The app reads them in the background while the game is
  closed, and finds your multiple elims, team wipes, paybacks and wins in them. You can pause it.
- Full matches give moments like your own matches do. A short clip stays one moment, named after what
  happens in it.
- Pick a weapon to see what you have with it and for how long, then put the best of it, up to ten
  minutes, in your reel with one press.
- Your videos are only read. The app never changes, moves or deletes them, and they stay out of your
  matches and stats.
- The kill feed of older seasons, which was drawn at an angle, can be read too, with its weapons.
- Old recordings count your elims right: each row of the kill feed is followed while it's on screen, so
  an elim counts once however often its name is read, and at the time it happened. More of them have
  their weapon.
- An elim the app isn't sure of is marked. Open a clip to say if it was one, to take out one that
  wasn't, or to add one that's missing.
- Add other names you've played under, and your elims in videos from back then count as yours.
- A video of three minutes or less is a clip and stays whole. Longer ones are read as matches.
- Old recordings are read many times faster: only the pictures that are looked at are unpacked, and
  several videos are read at once. What was read is kept, so a later version or a new name doesn't
  have to go through the videos again.
- The first setup now checks that recording works. It records 6 seconds, plays them back, and checks
  the picture, the game's sound, your microphone, and that Windows can read the text the app needs.
  If something's wrong, it says what to do. With THE FINALS open it checks the game itself. You can
  skip it, and run it any time with "Check recording" in Settings.
- The first setup also asks if you want your voice in your videos, and which microphone to use.
- Reel of the night: turn it on in Settings, under Reports, and closing THE FINALS makes one vertical
  video of your best moments since you started playing. It uses the music and transitions of your
  reels, and your layout if that's a vertical one. You find it on the Tonight page and in Videos.
  With fewer than three good moments, none is made. If you open the game again, it waits until you're
  done. It starts off, and nothing is posted by itself.
- What's left of a video the app was closed in the middle of is cleaned up at the next start.
- Copy for Discord: open one of your videos and press the button, then paste in a chat with Ctrl+V. The
  app makes a copy that fits in the 20 MB Discord gives free accounts and puts it on the clipboard. Your
  own video stays as it is. It tells you when a clip is too long to look good at that size. Up to about
  half a minute looks best, and five minutes is the most that fits.
- Your rank over time, on Stats under Rank: pick the last 7 days, 30 days or everything, and see how
  much your rank score changed, your highest, your average a match and your first places. Click a point
  on the graph to open its match.
- In Diamond 1 and above, your own score on the public leaderboard is saved whenever the app compares
  you with the Top 500, and fills in the graph where no match was recorded. It needs your in-game name
  with its number, like Name#1234.
- Your reel is made in steps now: the clips, then the layout and the name, then the music. Next and
  Back go through them, and you can open any step by its name. The songs are listed right there.
- An elim read twice in one of your own matches is shown once in your highlights.
- Once a video is on YouTube, its button becomes "View on YouTube" and opens it there. Publishing
  it again is in the "..." menu and asks first. While a video goes up, the button shows how far
  it is.

## 0.12.1 (2026-12-26)

- Publish your clips and reels to YouTube from the app. Press Publish on a video, connect your
  channel once in your browser, then fill in a title, a description and who can watch it. It starts
  as private, and nothing is uploaded until you say so. Google may warn that it hasn't verified the
  app yet.
- Your clips and reels have a page of their own: Videos, next to Highlights. The newest are first,
  and you can show only vertical or wide ones, clips or reels, a weapon, a map, or what you haven't
  posted yet.
- Open a video to play it, rename it, publish it, find its file or delete it. "Edit again" brings
  back the reel it was made from, with its clips, layout, music and transitions. That works for
  videos made from this version on, while the footage of their matches is still there.
- Switch on "Posted" for videos you've put online. Publishing to YouTube from the app does it for
  you.
- When a video is ready, the message takes you straight to it.
- Layouts are no longer in the menu: open them with "Edit layouts" in your reel, and go back with
  the button at the top. Your reel uses the layout you had open.
- Icons across the app: the menu, buttons, stats and settings. They are the ones vshub.io uses
  (Lucide).

## 0.11.1 (2026-12-26)

- When the app isn't sure of a name or a weapon, it suggests one and you confirm it: open a
  finished match and press Start next to "things to confirm" above the feed. Each question has a
  picture from the video. Pick someone else if the guess is wrong, or skip it.
- The app learns from your answers. A name it misreads the same way and an icon it didn't know
  are filled in by themselves in your other matches, and in the ones you play later. Weapons it
  has never heard of can be added by name. All of it stays on your PC.
- Any answer can be undone, from the "..." menu of the feed. Settings, under Reports, has
  "Forget all".
- Weapons are recognised more often when something bright or striped is behind the icon, like the
  screen you see while you're down.
- Every map has its picture, from the first match on. The pictures are THE FINALS' own art, by
  Embark Studios, credited in Settings under App. Pictures you put in a map's folder
  (`maps\<map>\pictures` in the recordings folder) still come first.
- Your deaths are saved the moment the death screen shows. Its "ELIMINATED BY" is nearly always
  misread, so some were only noticed when the respawn countdown came up, seconds later.
- Who eliminated you comes from the clearest place it was read. A misread name on the bar at the
  bottom no longer stays when the kill feed has the right one, and someone you only damaged is
  never taken for the player who eliminated you.
- Opening the scoreboard while you're down no longer adds a second death.
- Team lists no longer show half a name as an extra player.
- A kill feed row read twice, once with the wrong name in front, counts as one elimination.
- Videos made without the graphics card keep every frame, at its own time. Windows evened out the
  frames on the way, which lost some and showed others twice.
- Two matches played back to back are no longer joined into one. The countdown before the second
  match was taken for the first match's clock still running.
- Matches already joined that way are split in two again by themselves, each with its own numbers,
  kill feed, map and video. Names and weapons you confirmed stay.

## 0.10.0 (2026-12-25)

- A match with a single round no longer repeats its numbers in a "Game" line under the Stats table.
- Scoreboards show each player's club and ID (#1234) next to the name, on the match page and in
  Stats. The app now reads both from the scoreboard itself, by the shapes of its letters.
- Revives, clubs and names were missing from matches where the scoreboard sat a little lower
  because five contracts were pinned next to it. They're read there too.
- Older matches get weapons, revives, clubs and IDs too, if their video is still there. The app
  goes through each video once, in the background, only while THE FINALS is closed.
- One player is one entry: two spellings of a name with the same ID are joined, two people with
  different IDs never are, and a club tag read as a name goes to whoever wears it.
- A single misread number on the scoreboard no longer sticks as someone's score, and a team's
  cash stays when the last read of the board missed it.
- A saved match that a new version can't rebuild stays as it was, and no longer keeps the others
  from being updated.
- "What cost you" is now called "What went wrong".
- "Measure overhead" never costs you a match any more. It used to stop reading and recording
  for 11 minutes, whatever you played. Now it only measures in the game's menus, pauses the
  moment you leave them, and goes on when you're back. You can also stop it.
- Assists that come in while you're dead are kept when the scoreboard has them too.
- "Eliminated by a hazard" is recognised when its letters are read slightly wrong.
- Songs in the reel's music list have a play button, to hear the first 15 seconds before
  picking one.
- 18 songs come with the app, grouped by mood. All of them are public domain (CC0) music by
  Abstraction, free to use in any video.
- OGG files work as music, and start over exactly on the beat in a longer reel.

## 0.9.2 (2026-12-25)

- In-app updates are on. From this version, a new one shows as a button at the top with
  what's changed, and installs when you say so, once THE FINALS is closed and no video is
  being saved. This version is the last one to install by hand.

The first public version. The versions before it were only for testing:

### 0.9.1 (2026-12-25)

- "Show in folder" opens the clip's own folder with the clip selected. It opened Documents
  whenever the path had a space in it.
- Opening a folder that can't be reached, or a file that was moved or deleted, says so.

### 0.9.0 (2026-12-25)

- Match review: a match page has "What cost you" next to the feed. It lists the moments that
  hurt most, the worst first, up to five a round: your team wiped, fights you lost, going down
  in the last minute of a match you lost, deaths back to back, and a player who got you
  three times or more. Click one to watch it.
- It's worked out from what the app already read, so matches saved earlier have it too.

### 0.8.0 (2026-12-25)

- Highlights from your voice: with your microphone in the recording, the app hears when you
  laugh or shout and adds what led up to it to your highlights, at most three a match. When
  it's about elims, a wipe or a win that's already there, that moment ranks higher instead.
- It listens to the microphone alone, so the game's own shouting doesn't count, and learns
  how loud you usually talk. This all happens on your PC, and only the times are kept. There's
  a switch under Microphone in Settings.
- Matches recorded before this version don't get them: their sound has the game mixed in.

### 0.7.0 (2026-12-25)

- The app reads the weapon or gadget of each elim from its icon in the kill feed, for new
  matches. It's shown under your elims and deaths and in the full kill feed. An icon that
  isn't clear, or one the app doesn't know, stays blank.
- Highlights can show only the moments with one weapon, and Stats has a Weapons page.
- Two elims seconds apart each keep their own player and team; the first could get the
  second one's. Saved matches are corrected the first time the app opens.
- Scoreboards aren't ignored anymore in matches where the kill feed went unread for a
  while, so repeated deaths and elims in them are caught.
- An elim of yours whose kill feed row was read badly isn't credited to a teammate too, a
  revive counts once when name markers drift across its row, and a team wipe is saved when
  the game announces it. Saved matches are corrected too.
- Eliminating yourself no longer counts as a death to whoever hurt you before, in new
  matches.
- Working a saved match out again always gives the same result.
- The pass over the footage after a match runs once; it could run twice at the same time.
- Ready for in-app updates: a new version shows as a button at the top, with what's
  changed, and installs when you say so. It waits until THE FINALS is closed and no video
  is being saved. Still off until the first public release.

### 0.6.0 (2026-12-25)

- Clips and reels can go straight to your YouTube channel. You connect the channel once, in
  your browser, then fill in a title, a description and who can watch it. It starts as
  private, and nothing is uploaded until you press Publish.
- The upload goes on while you do something else and picks up where it was when the
  connection drops. When it's done there's a link to the video.
- This only shows in versions set up with a Google project, which this one isn't yet
  (`docs/youtube.md`).

### 0.5.0 (2026-12-25)

- Reels can have music. Add a file of your own (MP3, M4A, AAC, WAV or FLAC), listen to it,
  choose where in the song it starts and how much you hear of the game and of the music. In
  the middle both are equally loud, whatever the song. It fades in and out, and a song
  shorter than the reel starts over.
- Songs are copied into the `music` folder in the recordings folder and stay there for the
  next reel. Files put in that folder by hand show up too.
- Videos can be made without the graphics card again, when that one can't do it. Windows'
  own encoder stopped partway with real recordings.

### 0.4.0 (2026-12-25)

- Reels have transitions: one clip whips, swipes, zooms, spins, flashes or glitches into
  the next, and its sound fades over. They're picked for you, all different before any
  comes back. The reel has one switch to turn them off, for plain cuts.
- Transitions use footage from just outside your clips where there is any, so the clips
  play in full and the video stays as long as before. A title or banner in front of the
  game stays still.

### 0.3.3 (2026-12-25)

- Matches no longer use loading screens as map pictures, since they have the game's
  interface on them. A map shows the pictures in its own folder
  (`maps\<map>\pictures` in the recordings folder), or its color when there are none.
  Loading screens saved earlier stay on disk.
- The top of a match page shows more of the map's picture, and in a small window the map's
  color no longer runs under the numbers.

### 0.3.2 (2026-12-25)

- Resizing a layer with the slider keeps it centered; it used to grow to the right and
  down. Layers have handles on their edges too, buttons to center them, and lines that
  show when one is level with the middle of the video or with another layer.

### 0.3.1 (2026-12-25)

- The ready-made square and portrait layouts show the clock and the objectives. The kill
  feed covered them.

### 0.3.0 (2026-12-25)

- Layouts have their own page. Shape, layers, images, title, banner and background are
  edited only there, every change is saved, and Undo steps back.
- The shape is part of the layout. There's a ready-made one for each: vertical 9:16 with
  every part of the game's display, wide 16:9 with just the game, and square 1:1 and
  portrait 4:5 with what they would cut off.
- Layouts saved with 0.2 are still there. A look that was made in the editor but never
  saved comes along as "My last edit".
- Editing a clip only changes where it starts and ends. It's a button on every moment and
  clip, and can add seconds for as long as the match's footage is there. The files stay
  as they are, so a clip can always be put back.
- The reel: pick the clips, pick a layout and create the video. The layouts are drawn over
  your first clip. One clip on its own works the same way.
- A layout with a title shows the name of the video, so each video gets its own.

### 0.2.1 (2026-12-25)

- Running a newer installer updates the app in place, from any earlier version. It no
  longer asks whether to uninstall first, never deletes anything, and opens the app
  again when it's done. An older installer leaves a newer app alone.
- Uninstalling asks once more before it deletes saved layouts, the reel and the
  highlight color. That only happens if you tick the box for it.

### 0.2.0 (2026-12-25)

- The clip editor packs the kill feed, health and other parts of the game's display
  around the action in a tight grid, with no empty areas.
- Every part of an edited clip is a layer to move, resize, reorder or hide: the game,
  any part of the screen, a title, a banner, and your own PNG or JPEG images. A color
  or an image goes behind them.
- Clips and reels can be vertical, wide, square, portrait 4:5 or a size of your own.
- Save a layout, images included, and use it on every clip and reel. One of them can
  be the default for new clips.
- Highlights: click the moments and clips you want and the reel builds up beside them.
  Picked ones are outlined and numbered, and watching one has its own button. Drag to
  change the order; changes can be undone. This replaces the separate reel page.
- "Pick the best" fills the reel for you, where you can see and change what it picked.
- Settings shows the version at the top.

### 0.1.0 (2026-12-25)

- Its own app: name, icon, settings and installer, so it sits next to Finals
  Replay and opens the same recordings.
- Records your matches itself. If Finals Replay is already running, that one
  keeps recording and VSHUB Clips offers to take over once it's closed, so a
  match is never recorded twice.
- Clips: pick a start and an end on the replay, preview it, name it and save it
  as a video. Press C to start one, I and O to set its ends. Clips are saved in
  the `clips` folder inside the recordings folder, in the original quality.
- The Versus Hub look, with pages for tonight's matches, every match by session,
  and your stats by rank, map and mode. Community is marked as still being built.
- Edit a clip before saving it: vertical (9:16) or wide, with the kill feed, health
  and other parts of the game's display cut out and placed where you like, a title,
  a banner and your own images. Edited clips are cut exactly where you choose.
- Highlights finds the best moments of your matches by itself: elims close together,
  team wipes, paybacks, double revives and the elim that won it. Open one to trim it.
- Reels: put moments and saved clips in order and save them as one video, wide or
  vertical. Tonight offers one made of your session's best moments.
- Stats over time: K/D, win rate, elims and revives for the last 7 or 30 days or
  everything, in one mode or all of them, with your best matches. Records by map,
  mode, build, teammate and opponent. Every number opens the matches behind it.
- Pick your own highlight color in Settings. The scoreboard and the colors for elims,
  deaths and recording stay as they are.
- Highlights shows your saved clips: play them in the app, rename them, delete
  them (they go to the Recycle Bin), find them in their folder, or open the match
  they came from.
- Map pictures are kept as soon as the loading screen shows, so maps whose
  loading screen isn't in the recording get one too.
- The icon is the plain white logo, redrawn for the small sizes in the tray and
  taskbar. It turns dark when Windows uses its light theme.
- The scoreboard looks like the game's own and takes less room than before. Clicking a player or a team still
  filters the replay.
- The scoreboard lists everyone who played, including people who left before it
  was read, and a club tag no longer stands in for a player's name.
- Point Break, Power Shift, Team Deathmatch and other two-team modes show blue
  against red instead of team names, with no made-up third team.
- Point Break scoreboards are read row by row like the other modes, with deaths
  and revives in the right columns. Saved games get their deaths back; the
  revives there were never read and show as a dash.
- Numbers on the Contracts screen (such as 10,000) are no longer taken for a rank
  score, or its lines for players. Rank scores saved with other modes are removed.
- A pinned contract no longer hides the top rows of the scoreboard.
- Includes fixes made on top of Finals Replay 0.5.0: footage no longer goes
  missing when another program holds the recordings index; Point Break games
  start on time; event modes get their right name; a teammate can be the one who
  eliminated you; one missed process check no longer counts as the game closing.
