# Changelog

VSHUB Clips has its own version numbers, starting at 0.1.0. It was split off
from Finals Replay 0.5.0. Every build that's handed out has its own number: the
middle one goes up for new features, the last one for fixes and small changes,
and 1.0.0 is the first public release.

## Unreleased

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

## 0.3.3 (2026-12-25)

- Matches no longer use loading screens as map pictures, since they have the game's
  interface on them. A map shows the pictures in its own folder
  (`maps\<map>\pictures` in the recordings folder), or its color when there are none.
  Loading screens saved earlier stay on disk.
- The top of a match page shows more of the map's picture, and in a small window the map's
  color no longer runs under the numbers.

## 0.3.2 (2026-12-25)

- Resizing a layer with the slider keeps it centered; it used to grow to the right and
  down. Layers have handles on their edges too, buttons to center them, and lines that
  show when one is level with the middle of the video or with another layer.

## 0.3.1 (2026-12-25)

- The ready-made square and portrait layouts show the clock and the objectives. The kill
  feed covered them.

## 0.3.0 (2026-12-25)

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

## 0.2.1 (2026-12-25)

- Running a newer installer updates the app in place, from any earlier version. It no
  longer asks whether to uninstall first, never deletes anything, and opens the app
  again when it's done. An older installer leaves a newer app alone.
- Uninstalling asks once more before it deletes saved layouts, the reel and the
  highlight color. That only happens if you tick the box for it.

## 0.2.0 (2026-12-25)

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

## 0.1.0 (2026-12-25)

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
