# Changelog

## Unreleased

### Beatmap downloader

- **Import to lazer** opens the `.osz` with `gio open` (falling back to `xdg-open`) on Linux. On desktops other than GNOME and KDE, `xdg-open` saw an `.osz` as a plain zip and could open it in an archive manager instead of osu!lazer.

### Lazer library

- Libraries of any size load instead of failing with "Realm index exceeds 256 MiB estimated JSON heap", which also emptied Skin studio's lazer skin list. The index is now built row by row as lazer's Realm file is read, with no cap on library size: refreshing a 21,000-difficulty library peaks at 61 MiB instead of over 200 MiB.

### Map analysis

- **lazer's Invert mod (IN) is applied.** Following the game with Invert on no longer fails with "unsupported mod IN": every mania calculator, the stars and pp, LN statistics, timelines and sections rate the inverted chart as osu!lazer 2026.1005 builds it, also on standard maps played as mania. The bar shows "Invert"; the CLI takes `--mods IN`.
- **≈ LN dan (ours)**, experimental, for 4K, 6K and 7K charts with 30% or more holds: Quaver against the 4K LN Dan Courses (1st–17th, ± 1.2), Prism's LN rating against the 6K LN Dan Course (Start–Finish, ± 0.6) and Prism against Jinjin's 7K LN dans (0th–Stellium, ± 0.7). ± is each ladder's held-out error on its own courses. Shown as a readout (setting **Show LN dan estimate**), in the CLI and as `danln` in the API.
- Pre-v5 mania charts with sliders or spinners are rated instead of failing with "cannot match the chart's slider and spinner lines to its objects".
- Timelines run to the chart's last release instead of its last head, so a chart ending in long holds (every chart under Invert) shows and lets you select its end.

### Practice

- **Importing a lazer export no longer deletes the original beatmap set.** Exports kept the original `BeatmapSetID`, and lazer marks any set sharing an imported set's online ID for deletion (purged when lazer next starts). Exports are now their own local set (`BeatmapSetID:-1`), and an export made before this fix is never reused for an identical request. If an import removed a set, restore it in lazer with Settings → Maintenance → **Restore all recently deleted beatmaps** before restarting lazer.
- Shorter difficulty names: a practice copy is named after its source difficulty plus only what tells copies apart (`Abyss 0.9x +MR trim 1:05-1:40`, each part when it applies). BPM, OD/AR/HP/CS, the seed and mirror axis move to the map's tags (`vosu-practice vosu:rate=0.9 vosu:bpm=136.8 vosu:od=8 …`), where osu! search finds them. The mapper's own tags are kept.
- The preview plays and pauses with Space; ←/→ jump 5 seconds.
- A finished lazer export opens straight away: the page hands the `.osz` to the system, so osu!lazer imports it instead of you finding the file. Turn it off with the **Open lazer exports when generated** setting. Stable copies and the CLI are unchanged.
- **Key conversion (beta)** for osu!mania maps: re-chart a map for any key count from 1K to 10K, 12K, 14K, 16K or 18K, or **7K+1** (Transforms → **Keys**, `vosux practice --keys 7`). Rows keep their times; chord sizes rescale and every row is re-laned, preferring to keep the map's patterns (jacks stay jacks, trills stay trills, chordstreams avoid new jacks, repeated measures repeat) in shapes native charts of that key count use. These are weighted preferences, not guarantees. The version reads `(4K→7K)` and the settings go into the tags (`vosu:keys=7 vosu:density=0-0.5 …`). Holds keep their length unless a note needs the column, hitsounds aren't duplicated on added chord notes, the keysounds of removed notes play as storyboard samples, and the warnings count dropped rows and moved or removed notes.
  - **Density, weak rows** and **Density, accented rows** (`--key-density 0-0.5`, the default): chord sizes scale by (new ÷ old keys) to a power between the two, each row's accent ranked within its passage picking where. Dense chordstream (4K handstream, jumptrill, jumpstream) is planned in pairs of rows split like native chordstream (1-[5|6], 2-[4|5] or 3-[3|4] in 7K, one split per measure), as dense as the density says.
  - **Jacks** (−1 to 1): 0 drops chord notes rather than add jacks, 1 keeps chords and accepts them, below 0 steers the source's own jacks away a seeded share of measures at a time, so 4K chordjack can become 7K chordstream. It also sets a jack limit (180 ms by default, 300 ms at 0, 60 ms at 1): a column isn't hit again sooner unless the source repeats one that fast there, so a fast 7K stream in 4K keeps fewer notes instead of turning into vibro.
  - **Variety** and the seed pick among equally fitting lanes; **Largest chord** caps chords; **Use song audio** breaks ties with the song's onsets.
  - Rolls, stairs, trills and jumptrills keep their direction, single notes, one-column stair steps and alternating chords. A roll wider than the new key count becomes a full-width roll over the same span at whatever snap that gives (a 1/8 7K roll 1234567 becomes the 1/4 4K roll 1234), one note shorter where its neighbours leave no room.
  - Added chord notes avoid brackets (`[135]`, `[24]`) the source row doesn't have.
  - **7K+1**: an IIDX-like 7K chart with a scratch column on the left (P1) for accents, at most one per beat and about 8% of the notes, written with `SpecialStyle: 1`. Mirror gives the P2 side.

### Replay renderer

- Overlays reading Map analysis ratings during a mania replay with Invert get the inverted chart's ratings, as the live service gives them.

## 0.4.4 - 2026-10-29

Replay renderer updates to **0.3.2** and Practice to **0.1.5**. **Replay renderer's HUD position settings are renamed (`hud.<layer>.margin_x`/`.margin_y`) and `note_speed` is removed: presets holding the old values drop them and use the defaults.**

Map preview 0.2.4 and Skin studio 0.5.1 include the shared mania configuration changes (`ComboPosition` is now read); their behaviour is unchanged. Other tool versions are unchanged.

### Practice

- Generating a map no longer fails with "supported audio: MP3, OGG Vorbis, WAV" on lazer, whose audio files carry no extension, or on stable maps whose audio extension doesn't match its format. The audio format is now read from the file itself.

### Replay renderer

- Score, accuracy and the health bar are drawn with the track's skin as lazer's legacy HUD draws them: the `ScorePrefix` font with `ScoreOverlap`, rolling counters, and `scorebar-bg`/`-colour`/`-marker` (or the old-style `ki` images) with the initial fill, low-health colours, bulge and flash. Skins lacking them and built-in looks use original drawings of the classic skin's.
- Combo uses the skin's `ComboPrefix` font and each ruleset's legacy counter: osu! and taiko's bottom-left counter with its pop-out, mania's counter over the stage at the skin's `ComboPosition` with its hit stretch and `ColourBreak` break pop-out. osu!catch has no HUD combo, as in lazer (the catcher shows it), and loses its Combo switch.
- **The Note movement multiplier (`note_speed`) is removed.** Presets holding it drop the value; `--set note_speed=…` is now an unknown setting.
- mania tracks can use upscroll (**Upscroll** in the track's settings, `mania.scroll_up`): the stage, notes and combo counter flip as in lazer, and overlays are told the direction. Replays don't record the client's scroll direction, so it is off until set per track or in a player preset.
- HUD layers are placed in lazer's UI units at lazer's default positions, so full-screen `scorebar-bg` art lines up. **The position settings are now `hud.<layer>.margin_x`/`.margin_y`; presets saved with `hud.<layer>.dx`/`.dy` drop those values and use the new defaults.** Accuracy's vertical margin is measured from the score's bottom edge.
- In the layout editor, larger boxes sit under smaller ones, so a full-screen health bar or a big playfield never blocks clicking the score, accuracy or other layers on top of it, even while selected.
- Mania `mania-stage-left`/`-right` images are no longer cut at the 4:3 view; they reach the cell's edges as in lazer.
- A map whose background image is missing, outside its folder or undecodable renders on black instead of failing to load.

## 0.4.3 - 2026-10-28

Skin studio updates to **0.5.0** in this release. **Calibration now corrects your timing: late presses move receptors up and late releases shorten LNs; early timing moves them the other way. This is the opposite direction to Skin studio 0.4.x.** Existing geometry is not automatically recalibrated.

The Current skin / New skin switch is removed in favour of one draft and an explicit destination. Your new-skin draft becomes the draft; an edited in-place draft with changes remains available as a Saved draft to open or discard.

Map preview 0.2.3, Practice 0.1.4 and Replay renderer 0.3.1 include the shared legacy-PNG, HD and animation lookup fixes. Replay renderer also retains accepted NoRelease hold-tail outcomes in physical-release samples. Other tool versions are unchanged.

### Skin studio 0.5.0

- The redesigned Keymodes view has a wider image picker, a taller stage, collapsed detail groups and clearer names. Mirror, the 1/2/S pattern and Copy from are together under **Column tools**. Copy from lets you choose all rows, keys, notes and holds, or values. Preview follows the relevant key count.
- Undo/Redo now covers the whole draft, including base changes, image/group picks, carried settings, recovery and Discard draft. Discard hand edits and changing a destination are reversible too. Text fields and skin.ini keep their own editing shortcuts; a Shortcuts sheet lists the bindings.
- HitPosition is a number field. **Move receptors with HitPosition**, on by default, can be turned off per key count to move only the note landing line. Geometry reset can recover the original stage; copies retain the complete stage appearance.
- Calibration handles animated and HD hold images, reports early and late excluded releases, and marks used proposals Applied. Accepted NoRelease tails remain available when the physical key-up follows the automatic judgement. Oversized conversions explain any SD fallback before applying.
- skin.ini gains find/replace, path completion and visual-column selection. A compact **Problems** drawer replaces the permanent Corrections sidebar; checks wait until typing pauses. You can review skin.ini from Apply.
- Hand edits, including deliberately empty text, survive persistence and export. Image/group picks update their own ini values without discarding unrelated hand edits or comments. Source `.osk` export includes unsaved ini edits without saving them.
- Save and Apply keep the existing skin.ini filename spelling. Late loads, saves and applies cannot overwrite newer work or restore the wrong skin/count. Undo restores the exact recipe and ini text; changing widths keeps the focused input and its unfinished text intact.
- Missing-source recovery appears on every tab, explains the affected slots and handles replaced lazer IDs without reloading. Previews refresh changed image bytes after loading, Apply and Restore. Restore last apply remains available for the base even when another destination is selected.
- Generated images retain their origin; older references are conservatively called Added images. Uploaded files needed by the draft, saved drafts or undo history are retained. Picker and management lists agree after overlapping refreshes.
- Large-skin picker refreshes avoid repeated full-image indexing and keep unchanged thumbnails in place. Only the changed source's thumbnails are refreshed; composition avoids duplicate skin/image uploads.
- Returning inherited geometry preferences to their defaults clears their dirty state without removing explicitly added or older authored key counts. Preference-only rows are labelled as preferences.

### Shared rendering and replay fixes

- Legacy skin PNG lookup now agrees between the editor and renderer, including filename case, slashes, HD images, animation fields and font digits. JPEG-only files are no longer reported as valid legacy PNG references.
- Replay renderer retains the accepted outcome for a NoRelease hold tail when recording its later physical release. Ordinary lazer and stable ScoreV1 release rules are unchanged.

## 0.4.2 - 2026-10-28

- Skin studio 0.4.2 detects draft source skins that disappeared from the library and offers explicit remap, keep or remove recovery, with undo. References retain source names and fingerprints; existing drafts without stored names continue to work.
- Keep missing-source recovery in one compact row with help hovers, and label legacy missing references as Unknown source rather than inventing a name.
- Lazer library 0.2.1 adds full-content skin fingerprints, including image files, so source recovery can distinguish identical skins from skins sharing only an ini/json hash. Other tool versions are unchanged.

## 0.4.1 - 2026-10-28

- Skin studio keeps different derived Keymodes images distinct even when their display names match, preventing one column's resize from replacing another's image. Image density follows each destination's `@2x` suffix, not the retained source filename; repeating an unchanged column width does nothing.
- Skin studio identifies unavailable image sources without exposing their parent paths in the UI, labels failed width/hit-position actions, and logs the requested source key, route and availability with bounded, deduplicated diagnostics.

## 0.4.0 - 2026-10-27

- Rename Mania ratings to Map analysis (`map-analysis`), with catalog-only `replaces` metadata preserving migration support and legacy manifest compatibility.
- On vosu 1.2.2+, Mania ratings updates to Map analysis automatically, keeping data and settings. On older vosu, install Map analysis manually; old Mania ratings keeps working.
- Analyse standard, taiko, catch and mania at the selected mods and rate, using the existing rosu-pp 4.0.1 engine (lazer 2025-10-13 algorithms; newer lazer can differ).
- Add in-process accuracy-target pp from the same rosu-pp attributes and explicitly labelled, documented per-mode section metrics (ours), using the shared ruleset converter for played maps.
- Remove the rate-curve UI, CLI option, settings and `/v1/beatmap/<md5>/rates` route. Current-rate ratings and mania timelines remain.
- Skin studio separates hit-position (press/receptor) and LN-length (release/hold-tail) calibration into independent, visible groups. Each names the play, client and key count, shows relative and absolute local play time, flags old plays, and explains blocked proposals.
- Replay renderer: correct mania Classic + ScoreV2 judging to use modern hit windows, matching lazer's `ManiaHitWindows`; Classic's legacy windows apply only without ScoreV2.
- Skin studio LN-length means now use only non-miss/non-combo-break physical releases under the replay client's timing rules. Show used/total/excluded counts, block calibration when fewer than 50 remain, and explicitly report very late held releases which stable ScoreV1 still accepts.
- Ship Map analysis 0.3.0 (replacing Mania ratings 0.2.0), Skin studio 0.4.0, Replay renderer 0.3.0 (new bundled multi-ruleset analysis plus replay-window fixes), Practice 0.1.3 and Downloader 0.1.1 (Map analysis dependency/discovery ID migration).
- Lazer library 0.2.0, Map preview 0.2.2 and Server pp calculator 0.1.0 are unchanged: no changed runtime code is bundled.
- Fix release packaging to retain the full Cargo dependency metadata while reading catalog-only replacement IDs; every archive retains the strict legacy manifest and ZIP compatibility checks.

## v0.3.0 - 2026-10-26

### Consistent mania key counts

- Practice, Map preview, Skin studio, Replay renderer and Map analysis now use the key count osu! actually plays. Native mania maps share one rule in Rust and TypeScript: clamp CircleSize to 1–18 and round ties to even (6.5 is 6K, 7.5 is 8K); play 11/13/15/17 as two stages of 10/12/14/16; use 5K when CircleSize is absent. Converted osu! maps keep lazer's conversion key count.

### Skin studio 0.3.0

- Edit the current stable skin in place, with backups and restore. If an apply cannot roll back, keep the backup instead of discarding it.
- Calibrate the mania hit position from your last play, or adjust it with the hit-position stepper.
- Keep image proportions when resizing, organize mania assets by key count, and edit the [Mania] settings in a form.
- Select several Keymodes slots at once. Read repeated Keys blocks as lazer does, keep label-only settings, and show sizes without waiting for a hover.
- Export mixes as Quaver skins or Etterna noteskins.
- Scroll mania previews at your client's scroll speed and direction, following changes live. Override the speed in Preview; without a reported speed, use lazer's default of 8.
- Keep hold bodies unchanged when adjusting HitPosition. Width changes scale receptors without replaying the derived hit position as another move, preserve short and blank keys, and keep 10K resizing consistent.
- Select per-column values like image slots and apply a value to all columns. Keep typing intact when Keymodes redraws.
- Show the note nearest the receptors in the still stage, with hold pieces placed so they do not overlap.

### Map analysis 0.2.0

- Rate charts across 1K–18K, with each calculator's supported key counts and unavailable results explained instead of silently dropping them.
- Add Interlude pattern breakdowns, Prism (mania-tracker) ratings for 6K–8K, a 7K view and Regular dan estimates, and long-note statistics.
- Use MinaCalc's dedicated 5K model, name its 6K/7K skillsets as upstream does, and explain rating-cap gaps.
- Parse native mania slider and spinner objects as lazer plays them, and use lazer's key-count rounding.
- Build Map analysis and Replay renderer on Windows with Prism's required CPU timer supplied by Windows thread times. The vendored calculator and its rating arithmetic remain unchanged.

### Lazer library 0.2.0

- Offer recent local scores with replay files through a new route, with ruleset and count filters, for features such as Skin studio calibration.

### Practice 0.1.2 and Map preview 0.2.2

- Follow the client's mania scroll speed and direction, with a manual override and a hint explaining the source.
- Keep mania notes moving at the client's real-time speed when DT, HT or a custom rate is active. Use lazer's default speed of 8 when no speed is reported.

### Replay renderer 0.2.0

- Bring the new per-key-count mania ratings, pattern breakdowns and lazer-faithful parsing to the ratings data supplied to replay overlays.
- Read repeated Keys blocks in mania skins as lazer does.

### Third-party components and packaging

- Include Interlude patterns (YAVSRG Prelude, MIT), Prism / mania-tracker (MIT), and the translated osu!lazer mania converter (MIT). Their license texts and provenance notices ship with the packages that include them.
- Keep the vosu 1.2.0 ZIP compatibility checks for every package.
- Downloader and server-pp remain at 0.1.0; their behavior is unchanged.

## v0.2.0 - 2026-10-26

### Skin studio 0.2.0

- Add a Keymodes screen for editing a mix's osu!mania key counts, per-column images and skin.ini settings. Assign slots directly from the Explorer and preview each keymode.
- Keep dropped files until you explicitly remove unused uploads; no longer delete them automatically when changing a mix. Handle upload filename case collisions.
- Include a stage's default-named images when copying it into a mix.
- Use the correct per-keymode and per-column mania images in gameplay previews.
- Improve osu! slider bodies, snaking and fading in gameplay previews, including the slider ball join and rendering on SwiftShader.

### Map preview 0.2.1

- Draw osu! slider bodies with lazer-style nearest-segment shading, snaking and fading, a gapless slider ball join, and less overdraw.
- Fix slider rendering on SwiftShader and mania image selection for individual keymodes and columns.

### Practice 0.1.1

- Bring the slider body, snaking, fade, SwiftShader and mania keymode fixes to the map preview used while preparing practice maps.

### Replay renderer 0.1.1

- Bring the slider body, snaking, fade, SwiftShader and mania keymode fixes to replay rendering and previews.

### Packaging and documentation

- Check every tool and overlay ZIP against vosu 1.2.0's end-record preflight, including ZIP64. Retry deterministic compression encodings when compressed bytes resemble an invalid end record, so users do not need to update vosu first.
- Add tool README previews and usage documentation.
- Downloader, lazer-library, map-analysis and server-pp remain at 0.1.0: their code, Rust shared dependencies and dependency lockfile have no changes since v0.1.0.
