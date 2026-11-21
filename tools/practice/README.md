# osu! practice tool

Practice copies of the map selected in osu!: change its rate, difficulty and ruleset transforms, trim it to the sections you want to grind, and preview the result before generating it.

Interfaces: **UI + CLI**. The native backend starts on demand and stops when idle; it is not a standalone background service.

![osu! practice tool](../../docs/screenshots/practice.webp)

## What it does

- **Offline rates**: any rate from 0.5× to 2.0×, keeping the pitch or changing it (like Nightcore/Daycore); HT, DT, NC and DC follow osu!lazer's defaults. Audio is rendered offline into the copy.
- **Ruleset-specific transforms**: Constant Speed (mania, taiko), seeded Random, Mirror, mania Invert and Hold Off, taiko Swap. Seeded transforms use osu!lazer's random generator, so a seed gives lazer's result.
- **Key conversion (beta, mania)**: re-chart the map for another key count, 1K–10K, 12K, 14K, 16K or 18K, or **7K+1** (IIDX-like 8K: a 7K chart plus a scratch column on the left for accents, P1 side; add Mirror for P2). Rows keep their times (a row is dropped only when no column is playable or every column was hit too recently, and the warnings count those); chords rescale and every row is re-laned to keep the map's patterns where it can (jacks, trills, jack-free chordstreams, repeated measures) in shapes native charts of the new key count use. These are scored preferences, not guarantees. Dense chordstream (handstream, jumpstream) is planned in pairs of rows split like native chordstream (1-[5|6], 2-[4|5] or 3-[3|4] in 7K, one split per measure), as dense as the density says: at 1 a pair fills the new key count as densely as the source fills its own. Added chord notes avoid brackets (`[135]`, `[24]`) unless the source row has one. A column is not hit again sooner than the jack limit (180 ms by default) unless the source repeats a column that fast there, so a fast stream in fewer keys keeps fewer notes instead of turning into vibro. Rolls and stairs (four or more evenly spaced single notes moving one way) keep their direction, stay single notes, and stairs keep their one-column steps; trills and jumptrills alternate the same two chords for their whole length, in more or fewer keys. A roll with more notes than the new key count has columns becomes a full-width roll of the new key count over the same time span, its notes evenly spaced at whatever snap that gives (a 1/8 7K roll 1234567 becomes the 1/4 4K roll 1234; five ¼ notes become four ⅓ notes). Where the neighbouring notes leave no room for that, the roll gets one note fewer until it fits. The warnings count the notes left out and moved. Sliders skew it: **Density, weak rows** and **Density, accented rows** (chord sizes scale by (new ÷ old keys) to a power between the two, the weakest rows of each passage using the first and the most accented (downbeats, hitsounds, the source's bigger chords) the second: 0 keeps chord sizes, 1 scales them with the key count, so 4K → 8K doubles them), **Jacks** (how strongly to prefer dropping chord notes over adding jacks: 0 prefers dropping notes, 1 keeps chords and accepts jacks; it also sets the jack limit, 300 ms at 0 to 60 ms at 1. Below 0 the map's own jacks are steered away measure by measure: at −0.5 about half the chordjack measures become chordstream at the same chord sizes, at −1 all of them), **Variety** and the seed (which of the equally fitting patterns, and how often the chordstream split changes), **Largest chord**, and **Use song audio** (onset strength as a weak tie-breaker for where added chord notes go). Holds keep their length unless a note needs the column; keysounds of removed notes play as storyboard samples.
- **Difficulty**: HP, CS, AR and OD. By default AR and OD are recalculated so the copy plays with the original timing windows and approach time at the new rate; **Keep AR** and **Keep OD** keep the original values instead.
- **Trims**: Shift+drag on the timeline to keep only chosen sections. The cut audio gets a lead-in, a lead-out, gaps between sections and optional fades. For mania maps the timeline shows local MSD from the [Map analysis](../map-analysis/README.md) tool when it is installed; otherwise it shows notes per second.
- **Preview**: a render-core playfield ([`packages/render-core`](../../packages/render-core/README.md)) previews the result before anything is written. Space plays and pauses it, ←/→ jump 5 seconds (outside text fields, sliders and the focused timeline).
- **Profiles**: named sets of options, saved and loaded from the top bar.

Stable copies are written next to the original difficulty (host permission `songs:write`). Lazer copies are exported as `.osz` archives to the configured export folder, or kept in the tool's data folder. When the page finishes a lazer export it hands the `.osz` to the system (`gio open`, else `xdg-open`, on Linux; Explorer on Windows), so osu!lazer imports it when it is the registered `.osz` handler; the **Open lazer exports when generated** setting turns this off, and the CLI never opens anything. Stable copies are never imported for you (press F5 in osu!). Generated copies can be listed and safely deleted from the page or the CLI.

[Scope and provenance](PROVENANCE.md) records the inspected osu!lazer sources, the transforms' exact behaviour and the combination order.

## CLI

```sh
vosux practice --rate 1.2 --mods MR --json        # practice copy of the selected map
vosux practice --mods RD --seed 1                 # see --help for every option
vosux practice --keys 7 --key-density 0-0.5 --seed 3 # key conversion (beta)
vosux practice --keys 7+1 --mods MR               # 7K+1, scratch on the right (P2)
vosux practice list --json
vosux practice delete <id>
```

## Settings

Edited on the vosu dashboard (Tools → osu! practice tool → Settings): the trim lead-in, lead-out, gap and audio fade defaults, whether rate changes shift pitch by default, the lazer export folder, whether finished lazer exports are opened for import, and whether mania trims use the Map analysis timeline.
