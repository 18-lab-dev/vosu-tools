//! Experimental key-mode conversion of native osu!mania charts. Rows keep
//! their times (a row with no playable column is dropped and reported);
//! chord sizes are rescaled for the target key count and every row is
//! re-laned by a beam search that scores how well the source's row-to-row
//! relations survive (jacks, trills/anchors, hand switches, motion, repeated
//! measures) together with target-native chord shapes, stream steps and
//! column balance. Only hold overlap and the minimum same-column gap are hard
//! rules; pattern relations are weighted preferences. Original vosu-tools
//! code; the method, priors and evaluation are in tools/practice/PROVENANCE.md
//! ("Key conversion").
use crate::map::{Options, csv, number, value};
use crate::onsets::Onsets;
use anyhow::{Context, Result, bail, ensure};
use mania_keys::{MAX_MANIA_KEYS, key_count, key_count_of};
use serde::Deserialize;
use std::collections::HashMap;

/// Beam width of the lane search.
const BEAM: usize = 16;
/// Candidate chord shapes per size, cheapest prior first.
const SHAPES: usize = 256;
/// Rows after which the best path's lane choice is committed (for repeats
/// further back than the beam's ancestry walk).
const COMMIT_LAG: usize = 64;

// Cost weights (one unit ≈ a clearly worse but acceptable choice).
const W_NEW_JACK: f64 = 10.0;
const W_JACK: f64 = 5.0;
const W_LAG2: f64 = 1.0;
const W_TRILL: f64 = 8.0;
const W_HAND: f64 = 1.5;
const W_SIDE: f64 = 0.3;
const W_DIRECTION: f64 = 1.0;
const W_SPAN: f64 = 0.5;
const W_SHAPE: f64 = 1.0;
const W_STEP: f64 = 0.8;
const W_BALANCE: f64 = 1.5;
/// Per chord note given up.
const W_REDUCE: f64 = 2.5;
const W_TWIN: f64 = 6.0;
/// Per one-column gap inside a chord (a bracket such as `[135]` or `[24]`)
/// the source row does not have: added and re-laned chord notes otherwise
/// drift to brackets, the single most common 2-note shape in the 7K prior,
/// and a converted chordstream turns into alternating brackets instead of
/// the clustered or widely spread chords that train finger control.
const W_BRACKET: f64 = 1.5;
/// A column may not be hit again sooner than this, in ms, unless the source
/// repeats a column that fast at that row too: 180 ms at Jacks 0.5, from
/// 300 ms at Jacks 0 down to 60 ms (about the jack floor) at Jacks 1. The
/// lane search drops chord notes instead, so a fast stream stays a stream
/// rather than becoming vibro.
/// Below 0 the limit stays at 300 ms: negative Jacks steers source jacks away
/// by cost, not by a longer limit, which would drop the rows of any
/// chordstream that reuses a column within a beat.
fn jack_limit(jack_bias: f64) -> f64 {
    60.0 + 240.0 * (1.0 - jack_bias.max(0.0))
}
/// Per note of a row with no playable column (only paths without any
/// alternative pay it, so other paths win whenever they can place the row).
const W_DROP: f64 = 50.0;
/// Per running hold ended early so a row's note fits.
const W_CUT: f64 = 4.0;
/// Per left-hand key on a row that also hits the scratch (in 7K+1 the left
/// hand also works the scratch).
const W_SCRATCH_HAND: f64 = 0.75;
/// Share of a 7K+1 chart's notes on the scratch: native 7K+1 charts in the
/// local library put 7.6% there.
const SCRATCH_SHARE: f64 = 0.08;

/// Whether osu! plays a chart written with `keys` columns as that many
/// (above 10 keys only even counts, as two equal stages).
pub fn valid_target(keys: u32) -> bool {
    (1..=MAX_MANIA_KEYS).contains(&keys) && key_count(keys as f32) == Ok(keys)
}

pub fn validate(o: &Options, mode: u8) -> Result<()> {
    let Some(keys) = o.keys else {
        ensure!(!o.key_scratch, "7K+1 needs a key conversion to 8 keys");
        return Ok(());
    };
    ensure!(
        !o.key_scratch || keys == 8,
        "the scratch (7K+1) layout is an 8-key target"
    );
    ensure!(mode == 3, "key conversion is for osu!mania maps");
    ensure!(
        valid_target(keys),
        "target key count must be 1–10, 12, 14, 16 or 18"
    );
    ensure!(
        o.cs.is_none(),
        "key conversion sets the key count; leave CS empty"
    );
    for v in [o.key_density_low, o.key_density_high] {
        ensure!(
            v.is_finite() && (0.0..=1.5).contains(&v),
            "key density must be 0–1.5"
        );
    }
    ensure!(
        o.key_density_low <= o.key_density_high,
        "the lower key density bound must not exceed the upper one"
    );
    ensure!(
        o.key_jacks.is_finite() && (-1.0..=1.0).contains(&o.key_jacks),
        "jack bias must be -1 to 1"
    );
    ensure!(
        o.key_variety.is_finite() && (0.0..=1.0).contains(&o.key_variety),
        "variety must be 0–1"
    );
    ensure!(
        o.key_max_chord.is_none_or(|m| (1..=keys).contains(&m)),
        "largest chord must be 1 to the target key count"
    );
    Ok(())
}

/// What a conversion did, for the user-facing summary.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub source_keys: u32,
    pub keys: u32,
    pub source_notes: usize,
    pub notes: usize,
    /// Rows whose notes found no playable column.
    pub dropped_rows: usize,
    /// Keysounds of dropped notes, kept as storyboard samples.
    pub keysounds: usize,
    /// Hitsound additions of dropped notes with no note left to carry them.
    pub lost_hitsounds: usize,
    /// Holds ended early so a later note fits in their column.
    pub cut_holds: usize,
    /// Notes left out of rolls longer than the target is wide.
    pub thinned_notes: usize,
    /// Kept notes of those rolls moved to space them evenly.
    pub retimed_notes: usize,
}
impl Report {
    /// What the user should know about: dropped rows, moved keysounds, lost
    /// hitsounds. Note counts are shown as statistics instead.
    pub fn warnings(&self) -> Vec<String> {
        let one = |n: usize, single: &str, plural: &str| {
            format!("{n} {}", if n == 1 { single } else { plural })
        };
        let mut out = Vec::new();
        if self.dropped_rows > 0 {
            out.push(format!(
                "Key conversion dropped {} with no column left that was neither held nor hit too recently.",
                one(self.dropped_rows, "row", "rows")
            ));
        }
        if self.thinned_notes > 0 {
            out.push(format!(
                "{} left out of rolls longer than the new key count is wide, so they stay rolls.",
                one(self.thinned_notes, "note", "notes")
            ));
        }
        if self.retimed_notes > 0 {
            out.push(format!(
                "{} of those rolls {} to keep the shorter rolls evenly spaced.",
                one(self.retimed_notes, "note", "notes"),
                if self.retimed_notes == 1 {
                    "moves"
                } else {
                    "move"
                }
            ));
        }
        if self.keysounds > 0 {
            out.push(format!(
                "{} of notes the conversion removed now {} as storyboard samples.",
                one(self.keysounds, "keysound", "keysounds"),
                if self.keysounds == 1 { "plays" } else { "play" }
            ));
        }
        if self.cut_holds > 0 {
            out.push(format!(
                "{} earlier than in the source so the notes after {} fit.",
                one(self.cut_holds, "hold ends", "holds end"),
                if self.cut_holds == 1 { "it" } else { "them" }
            ));
        }
        if self.lost_hitsounds > 0 {
            out.push(format!(
                "{} on removed notes with no note left to carry {}.",
                one(
                    self.lost_hitsounds,
                    "hitsound addition was",
                    "hitsound additions were"
                ),
                if self.lost_hitsounds == 1 {
                    "it"
                } else {
                    "them"
                }
            ));
        }
        out
    }
}

struct Note {
    time: f64,
    column: usize,
    end: Option<f64>,
    parts: Vec<String>,
}
impl Note {
    /// Moves the note to `time`. A hold whose end it would reach becomes a
    /// tap, as a zero or negative length hold is not playable.
    fn retime(&mut self, time: f64) {
        self.time = time;
        self.parts[2] = number(time);
        if self.end.is_some_and(|end| end <= time + 1.0) {
            self.end = None;
            let kind: u32 = self.parts[3].trim().parse().unwrap_or(128);
            self.parts[3] = ((kind & !128) | 1).to_string();
            if let Some(extras) = self.parts.get_mut(5) {
                *extras = extras
                    .split_once(':')
                    .map_or(String::new(), |(_, rest)| rest.to_owned());
            }
        }
    }
    fn hitsound(&self) -> u32 {
        self.parts[4].trim().parse().unwrap_or(0)
    }
    /// The sample fields after a hold's end time.
    fn extras(&self) -> Vec<String> {
        let raw = self.parts.get(5).map_or("", String::as_str);
        let mut fields: Vec<String> = raw.split(':').map(str::to_owned).collect();
        if self.end.is_some() && !fields.is_empty() {
            fields.remove(0);
        }
        fields
    }
    fn keysound(&self) -> Option<(String, u32)> {
        let extras = self.extras();
        let file = extras.get(4)?.trim();
        (!file.is_empty()).then(|| {
            (
                file.to_owned(),
                extras
                    .get(3)
                    .and_then(|v| v.trim().parse().ok())
                    .unwrap_or(0),
            )
        })
    }
}

#[derive(Clone, Copy)]
struct Red {
    time: f64,
    beat: f64,
    meter: i64,
}

fn red_at(reds: &[Red], t: f64) -> Red {
    reds[reds.partition_point(|r| r.time <= t).saturating_sub(1)]
}

fn parse(text: &str, keys: usize) -> Result<(Vec<Note>, Vec<Red>)> {
    let mut section = "";
    let mut notes = Vec::new();
    let mut reds = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            section = line;
            continue;
        }
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        let p = csv(line);
        match section {
            "[TimingPoints]" => {
                ensure!(p.len() >= 2, "invalid timing point");
                let beat: f64 = p[1].trim().parse()?;
                if beat > 0.0 && p.get(6).is_none_or(|v| v.trim() == "1") {
                    let meter = p.get(2).and_then(|v| v.trim().parse().ok()).unwrap_or(4);
                    reds.push(Red {
                        time: p[0].trim().parse()?,
                        // Gimmick charts stop or race the scroll with red
                        // lines of 1e308 or 0.08 ms; only the musical range
                        // means anything for beat positions and speeds.
                        beat: beat.clamp(60.0, 3000.0),
                        meter: if meter > 0 { meter } else { 4 },
                    });
                }
            }
            "[HitObjects]" => {
                ensure!(p.len() >= 5, "invalid hit object");
                let x: f64 = p[0].trim().parse().context("invalid hit object")?;
                let time: f64 = p[2].trim().parse().context("invalid hit object")?;
                let kind: u32 = p[3].trim().parse().context("invalid hit object")?;
                let end = if kind & 128 != 0 {
                    let end: f64 = p
                        .get(5)
                        .and_then(|v| v.split(':').next())
                        .context("missing hold end")?
                        .trim()
                        .parse()?;
                    Some(end.max(time))
                } else if kind & 1 != 0 {
                    None
                } else {
                    bail!("key conversion supports notes and holds only, not sliders or spinners");
                };
                notes.push(Note {
                    time,
                    column: ((x / 512.0 * keys as f64).max(0.0) as usize).min(keys - 1),
                    end,
                    parts: p,
                });
            }
            _ => {}
        }
    }
    reds.sort_by(|a, b| a.time.total_cmp(&b.time));
    ensure!(!reds.is_empty(), "no uninherited timing points");
    notes.sort_by(|a, b| a.time.total_cmp(&b.time).then(a.column.cmp(&b.column)));
    Ok((notes, reds))
}

/// Notes starting together (within 1 ms), in column order.
struct Row {
    time: f64,
    notes: Vec<usize>,
    mask: u32,
}

fn rows(notes: &[Note]) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::new();
    for (i, n) in notes.iter().enumerate() {
        match out.last_mut() {
            Some(row) if n.time - row.time <= 1.0 => {
                row.notes.push(i);
                row.mask |= 1 << n.column;
            }
            _ => out.push(Row {
                time: n.time,
                notes: vec![i],
                mask: 1 << n.column,
            }),
        }
    }
    out
}

/// Which hand plays each column: even counts split in half, odd counts have
/// a centre column either thumb may take, N+1 charts give the scratch column
/// to the left hand, and above 10 keys each stage is one hand.
#[derive(Clone, Copy)]
struct Layout {
    keys: usize,
    left: u32,
    right: u32,
    center: u32,
    /// The scratch column of a 7K+1 (N+1) layout, else 0.
    scratch: u32,
}
const LEFT: u8 = 1;
const RIGHT: u8 = 2;
const BOTH: u8 = 3;
const CENTER: u8 = 4;
impl Layout {
    fn new(keys: usize, scratch: bool) -> Self {
        let all = if keys >= 32 {
            u32::MAX
        } else {
            (1u32 << keys) - 1
        };
        if scratch && keys >= 3 {
            let inner = Self::new(keys - 1, false);
            return Self {
                keys,
                left: inner.left << 1 | 1,
                right: inner.right << 1,
                center: inner.center << 1,
                scratch: 1,
            };
        }
        let half = keys / 2;
        let left = (1u32 << half) - 1;
        let center = if keys % 2 == 1 && keys <= 10 {
            1 << half
        } else {
            0
        };
        let left = if keys > 10 {
            (1u32 << (keys / 2)) - 1
        } else {
            left
        };
        Self {
            keys,
            left,
            right: all & !(left | center),
            center,
            scratch: 0,
        }
    }
    fn side(&self, mask: u32) -> u8 {
        match (mask & self.left != 0, mask & self.right != 0) {
            (true, true) => BOTH,
            (true, false) => LEFT,
            (false, true) => RIGHT,
            _ if mask & self.center != 0 => CENTER,
            _ => 0,
        }
    }
    fn position(&self, column: usize) -> f64 {
        if self.keys <= 1 {
            0.5
        } else {
            column as f64 / (self.keys - 1) as f64
        }
    }
    fn centroid(&self, mask: u32) -> f64 {
        let n = mask.count_ones();
        if n == 0 {
            return 0.5;
        }
        (0..self.keys)
            .filter(|c| mask >> c & 1 == 1)
            .map(|c| self.position(c))
            .sum::<f64>()
            / f64::from(n)
    }
    fn span(&self, mask: u32) -> f64 {
        if mask.count_ones() < 2 {
            return 0.0;
        }
        let lo = mask.trailing_zeros() as usize;
        let hi = 31 - mask.leading_zeros() as usize;
        self.position(hi) - self.position(lo)
    }
}

// ---- Priors ------------------------------------------------------------------

#[derive(Deserialize)]
struct PriorFile {
    keys: HashMap<String, PriorData>,
}
#[derive(Deserialize)]
struct PriorData {
    charts: u64,
    rows: u64,
    /// `[mask, rows]` for every chord shape seen.
    shapes: Vec<(u32, u64)>,
    /// Notes per column.
    columns: Vec<u64>,
    /// `[column step, count]` between consecutive single notes ≤ ½ beat apart.
    steps: Vec<(i32, u64)>,
}
/// Aggregate pattern statistics of native charts per key count; see
/// PROVENANCE.md for how they are counted. No chart content is included.
const PRIOR: &str = include_str!("keys-prior.json");
/// Fewer charts or rows than this and a key count uses the structural
/// fallback (a handful of charts is one mapper's style, not the key count's).
const PRIOR_MIN_CHARTS: u64 = 20;
const PRIOR_MIN_ROWS: u64 = 5000;

struct Prior {
    /// `-ln P(shape | size)`, minus the cheapest shape of that size.
    shape: Vec<f32>,
    /// Expected share of notes per column.
    column: Vec<f64>,
    /// `-ln P(step)` for steps `-(k-1)..=k-1`, minus the cheapest.
    step: Vec<f32>,
    /// Candidate shapes per size, cheapest first, at most [`SHAPES`].
    candidates: Vec<Vec<u32>>,
}

fn data(keys: usize) -> Option<PriorData> {
    let file: PriorFile = serde_json::from_str(PRIOR).expect("bundled key prior parses");
    file.keys
        .into_iter()
        .find(|(k, d)| {
            k == &keys.to_string() && d.charts >= PRIOR_MIN_CHARTS && d.rows >= PRIOR_MIN_ROWS
        })
        .map(|(_, d)| d)
}

/// Raw `-ln P(mask | size)` for one stage of at most 10 columns.
fn stage_shape(keys: usize) -> Vec<f64> {
    let layout = Layout::new(keys, false);
    let mut out = vec![0.0; 1 << keys];
    match data(keys) {
        Some(d) => {
            let counts: HashMap<u32, u64> = d.shapes.into_iter().collect();
            let mut totals = vec![0.0; keys + 1];
            for (mask, n) in &counts {
                if (*mask as usize) < out.len() {
                    totals[mask.count_ones() as usize] += *n as f64;
                }
            }
            for (mask, v) in out.iter_mut().enumerate() {
                let size = mask.count_ones() as usize;
                let shapes = binomial(keys, size);
                let n = counts.get(&(mask as u32)).copied().unwrap_or(0) as f64;
                *v = -((n + 0.5) / (totals[size] + 0.5 * shapes)).ln();
            }
        }
        // Structural fallback: chords shared between hands, no preference
        // otherwise.
        None => {
            for (mask, v) in out.iter_mut().enumerate() {
                let m = mask as u32;
                let l = (m & layout.left).count_ones() as f64;
                let r = (m & layout.right).count_ones() as f64;
                *v = 0.4 * (l - r).abs();
            }
        }
    }
    out
}

fn binomial(n: usize, k: usize) -> f64 {
    (0..k).fold(1.0, |acc, i| acc * (n - i) as f64 / (i + 1) as f64)
}

impl Prior {
    /// `scratch`: a 7K+1 layout, whose keys use the 7K statistics and whose
    /// scratch column (0) is placed by the scratch plan, not by shape.
    fn new(keys: usize, scratch: bool) -> Self {
        let mut shape: Vec<f64> = if scratch {
            let stage = stage_shape(keys - 1);
            (0..1usize << keys).map(|m| stage[m >> 1]).collect()
        } else if keys <= 10 {
            stage_shape(keys)
        } else {
            let half = keys / 2;
            let stage = stage_shape(half);
            let low = (1usize << half) - 1;
            (0..1usize << keys)
                .map(|m| stage[m & low] + stage[m >> half])
                .collect()
        };
        let mut best = vec![f64::INFINITY; keys + 1];
        for (m, v) in shape.iter().enumerate() {
            let s = m.count_ones() as usize;
            best[s] = best[s].min(*v);
        }
        for (m, v) in shape.iter_mut().enumerate() {
            *v -= best[m.count_ones() as usize];
        }
        let mut candidates = vec![Vec::new(); keys + 1];
        for m in 0..shape.len() as u32 {
            candidates[m.count_ones() as usize].push(m);
        }
        for list in &mut candidates {
            list.sort_by(|a, b| {
                shape[*a as usize]
                    .total_cmp(&shape[*b as usize])
                    .then(a.cmp(b))
            });
            list.truncate(SHAPES);
        }
        let base = keys - usize::from(scratch);
        let d = if base <= 10 { data(base) } else { None };
        let mut column: Vec<f64> = match &d {
            Some(d) if d.columns.len() == base => {
                let total = d.columns.iter().sum::<u64>() as f64;
                d.columns
                    .iter()
                    .map(|n| (*n as f64 + 1.0) / (total + base as f64))
                    .collect()
            }
            _ => vec![1.0 / base as f64; base],
        };
        if scratch {
            for share in &mut column {
                *share *= 1.0 - SCRATCH_SHARE;
            }
            column.insert(0, SCRATCH_SHARE);
        }
        let mut step = vec![0.0f64; 2 * keys - 1];
        if let Some(d) = &d {
            let counts: HashMap<i32, u64> = d.steps.iter().copied().collect();
            let total = counts.values().sum::<u64>() as f64;
            let steps = step.len() as f64;
            for (i, v) in step.iter_mut().enumerate() {
                let n = counts
                    .get(&(i as i32 - keys as i32 + 1))
                    .copied()
                    .unwrap_or(0) as f64;
                *v = -((n + 1.0) / (total + steps)).ln();
            }
            let min = step.iter().copied().fold(f64::INFINITY, f64::min);
            step.iter_mut().for_each(|v| *v -= min);
        }
        Self {
            shape: shape.into_iter().map(|v| v as f32).collect(),
            column,
            step: step.into_iter().map(|v| v as f32).collect(),
            candidates,
        }
    }
}

// ---- Accents and chord sizes ------------------------------------------------

/// Metrical weight of a time: downbeat > half-measure beat > beat > ½ > ¼ >
/// ⅓/⅙ > ⅛ > anything finer.
fn metric(reds: &[Red], t: f64) -> f64 {
    let red = red_at(reds, t);
    let b = (t - red.time) / red.beat;
    let tolerance = 2.0 / red.beat;
    let on = |div: f64| ((b * div).round() - b * div).abs() / div <= tolerance;
    if on(1.0) {
        let beat = (b.round() as i64).rem_euclid(red.meter);
        if beat == 0 {
            1.0
        } else if red.meter % 2 == 0 && beat == red.meter / 2 {
            0.85
        } else {
            0.7
        }
    } else if on(2.0) {
        0.5
    } else if on(4.0) {
        0.35
    } else if on(3.0) || on(6.0) {
        0.3
    } else if on(8.0) {
        0.2
    } else {
        0.1
    }
}

/// How strongly each row is accented, 0–1: metrical position, hitsound
/// additions, the source's own chord size against its neighbourhood and, with
/// audio, the song's onset strength ranked within ±4 s. Weights follow how
/// well each cue predicts where native 4K/7K charts put chords (PROVENANCE.md):
/// metrical position strongly (AUC 0.72–0.76), onset strength barely (0.51–0.52,
/// so it only breaks ties between rows the chart weighs alike).
fn accents(rows: &[Row], notes: &[Note], reds: &[Red], onsets: Option<&Onsets>) -> Vec<f64> {
    let strength: Option<Vec<f64>> =
        onsets.map(|o| rows.iter().map(|r| o.strength(r.time)).collect());
    let mut out = Vec::with_capacity(rows.len());
    let (mut lo, mut hi, mut alo, mut ahi) = (0, 0, 0, 0);
    for (i, row) in rows.iter().enumerate() {
        let beat = red_at(reds, row.time).beat;
        while rows[lo].time < row.time - beat {
            lo += 1;
        }
        while hi + 1 < rows.len() && rows[hi + 1].time <= row.time + beat {
            hi += 1;
        }
        let widest = rows[lo..=hi.max(i)]
            .iter()
            .map(|r| r.notes.len())
            .max()
            .unwrap_or(1);
        let chord = row.notes.len() as f64 / widest as f64;
        let hitsound = row
            .notes
            .iter()
            .map(|n| {
                let h = notes[*n].hitsound();
                if h & 4 != 0 {
                    1.0
                } else if h & 8 != 0 {
                    0.7
                } else if h & 2 != 0 {
                    0.4
                } else {
                    0.0
                }
            })
            .fold(0.0, f64::max);
        let m = metric(reds, row.time);
        out.push(match &strength {
            Some(s) => {
                while rows[alo].time < row.time - 4000.0 {
                    alo += 1;
                }
                while ahi + 1 < rows.len() && rows[ahi + 1].time <= row.time + 4000.0 {
                    ahi += 1;
                }
                let window = &s[alo..=ahi.max(i)];
                let rank = window.iter().filter(|v| **v < s[i]).count() as f64
                    / (window.len().max(2) - 1) as f64;
                0.45 * m + 0.15 * hitsound + 0.3 * chord + 0.1 * rank.min(1.0)
            }
            None => 0.5 * m + 0.15 * hitsound + 0.35 * chord,
        });
    }
    out
}

/// Each row's twin: the same row of an earlier measure whose rows (beat
/// positions and lanes) repeat exactly, so repeated music gets repeated
/// patterns.
fn twins(rows: &[Row], reds: &[Red]) -> Vec<Option<usize>> {
    let mut out = vec![None; rows.len()];
    let mut seen: HashMap<Vec<(i64, u32)>, usize> = HashMap::new();
    let mut start = 0;
    while start < rows.len() {
        let red_index = reds
            .partition_point(|r| r.time <= rows[start].time)
            .saturating_sub(1);
        let red = reds[red_index];
        let length = red.beat * red.meter as f64;
        let measure = ((rows[start].time - red.time) / length + 1e-6).floor();
        let measure_start = red.time + measure * length;
        let mut end = start;
        while end < rows.len()
            && rows[end].time < measure_start + length - 1.0
            && reds
                .partition_point(|r| r.time <= rows[end].time)
                .saturating_sub(1)
                == red_index
        {
            end += 1;
        }
        let end = end.max(start + 1);
        if end - start >= 2 {
            let signature: Vec<(i64, u32)> = rows[start..end]
                .iter()
                .map(|r| {
                    (
                        ((r.time - measure_start) / red.beat * 48.0).round() as i64,
                        r.mask,
                    )
                })
                .collect();
            match seen.get(&signature) {
                Some(&first) => {
                    for (offset, twin) in out[start..end].iter_mut().enumerate() {
                        *twin = Some(first + offset);
                    }
                }
                None => {
                    seen.insert(signature, start);
                }
            }
        }
        start = end;
    }
    out
}

/// Where each row's accent ranks among the rows within two beats of it, 0
/// (weakest) to 1 (strongest), ties sharing the middle rank. Raw accents of a
/// dense section sit close together (a stream's off-beat chords are nearly as
/// accented as its beats), so the density range is spread over the rank.
fn ranks(rows: &[Row], reds: &[Red], accent: &[f64]) -> Vec<f64> {
    // The reach follows the tempo, so the window's bounds can move back
    // after a slowdown: each row searches its own.
    (0..rows.len())
        .map(|i| {
            let reach = 2.0 * red_at(reds, rows[i].time).beat;
            let lo = rows.partition_point(|r| r.time < rows[i].time - reach);
            let hi = rows.partition_point(|r| r.time <= rows[i].time + reach) - 1;
            let window = &accent[lo..=hi.max(i)];
            if window.len() < 2 {
                return 0.5;
            }
            let below = window.iter().filter(|a| **a < accent[i] - 1e-9).count();
            let equal = window
                .iter()
                .filter(|a| (**a - accent[i]).abs() <= 1e-9)
                .count();
            (below as f64 + (equal - 1) as f64 / 2.0) / (window.len() - 1) as f64
        })
        .collect()
}

/// The density exponent of a row of `rank` (see [`ranks`]): from `low` on
/// the weakest rows to `high` on the strongest.
fn density(rank: f64, (low, high): (f64, f64)) -> f64 {
    low + (high - low) * rank.clamp(0.0, 1.0)
}

/// Target chord size per row: the source size scaled by
/// `ratio^density` (`ratio` = target / source columns, density per row, see
/// [`density`]). Each beat's fractional notes are pooled (with
/// the remainder carried to the next beat, so density follows the scale) and
/// go to that beat's most accented rows: added chord notes land on the beat
/// and on hitsounded/loud rows rather than every few rows of a stream, and a
/// shrinking chart thins its weakest rows first. Rows never vanish here.
#[allow(clippy::too_many_arguments)]
fn sizes(
    rows: &[Row],
    reds: &[Red],
    accent: &[f64],
    twins: &[Option<usize>],
    rank: &[f64],
    ratio: f64,
    range: (f64, f64),
    cap: usize,
) -> Vec<usize> {
    let beat_of = |i: usize| {
        let index = reds
            .partition_point(|r| r.time <= rows[i].time)
            .saturating_sub(1);
        let red = reds[index];
        (
            index,
            ((rows[i].time - red.time) / red.beat + 0.02).floor() as i64,
        )
    };
    let mut out = vec![0; rows.len()];
    let mut carry = 0.0;
    let mut start = 0;
    while start < rows.len() {
        let beat = beat_of(start);
        let mut end = start + 1;
        while end < rows.len() && beat_of(end) == beat {
            end += 1;
        }
        let mut total = carry;
        let mut fractional = Vec::new();
        for i in start..end {
            if let Some(t) = twins[i] {
                out[i] = out[t];
                continue;
            }
            let factor = ratio.powf(density(rank[i], range));
            let expected = (rows[i].notes.len() as f64 * factor).clamp(1.0, cap as f64);
            out[i] = expected.floor() as usize;
            let fraction = expected - expected.floor();
            if fraction > 1e-9 {
                total += fraction;
                fractional.push(i);
            }
        }
        let extras = (total.round().max(0.0) as usize).min(fractional.len());
        fractional.sort_by(|a, b| accent[*b].total_cmp(&accent[*a]).then(a.cmp(b)));
        for &i in &fractional[..extras] {
            out[i] += 1;
        }
        carry = (total - extras as f64).clamp(-1.0, 1.0);
        start = end;
    }
    out
}

/// Dense chordstream pairs. Where two consecutive source rows at most ½ beat
/// apart share no column, one of them is a chord, and together they cover
/// all or all but one of the source's columns (4K handstream `[123][4]`,
/// jumptrill `[12][34]`, jumpstream `[12][3]`), the pair's notes are planned
/// together: the source's union scaled like a chord (`ratio^density` at the
/// pair's mean rank), so at density 1 the target pair covers the same
/// share of its columns as the source pair covers of its own, and less dense
/// settings give smaller chordstream. The split follows how chordstreams are
/// charted: one, two or three notes against the rest (1-[5|6], 2-[4|5] and
/// 3-[3|4] in 7K), one such family per measure, kept or redrawn by the seed
/// (more often with more variety); equal source rows split evenly. The lane
/// search keeps these sizes (they always fit: a pair never needs more
/// columns than the target has). Returns which rows are planned this way.
#[allow(clippy::too_many_arguments)]
fn dense_pairs(
    rows: &[Row],
    reds: &[Red],
    twins: &[Option<usize>],
    rank: &[f64],
    sizes: &mut [usize],
    source_keys: usize,
    keys: usize,
    range: (f64, f64),
    cap: usize,
    seed: i32,
    variety: f64,
) -> Vec<bool> {
    let mut firm = vec![false; rows.len()];
    // Below 3 keys a pair cannot hold a chord against the rest.
    if keys < 3 {
        return firm;
    }
    let families = keys / 2;
    let mut family = 1;
    let mut current: Option<(usize, i64)> = None;
    let mut i = 0;
    while i + 1 < rows.len() {
        let (a, b) = (&rows[i], &rows[i + 1]);
        let red_index = reds.partition_point(|r| r.time <= a.time).saturating_sub(1);
        let red = reds[red_index];
        let (na, nb) = (a.mask.count_ones() as usize, b.mask.count_ones() as usize);
        let union = (a.mask | b.mask).count_ones() as usize;
        let dense = twins[i].is_none()
            && twins[i + 1].is_none()
            && b.time - a.time <= red.beat / 2.0 + 2.0
            && a.mask & b.mask == 0
            && na.max(nb) >= 2
            && union >= 3
            && union + 1 >= source_keys;
        if !dense {
            i += 1;
            continue;
        }
        let measure = ((a.time - red.time) / (red.beat * red.meter as f64) + 1e-6).floor() as i64;
        if current != Some((red_index, measure)) {
            let key = (red_index as u64) << 32 ^ measure as u64;
            if current.is_none() || unit(seed, key, 1) < 0.25 + 0.5 * variety {
                family = 1 + (unit(seed, key, 2) * families as f64) as usize;
            }
            current = Some((red_index, measure));
        }
        let ratio = keys as f64 / source_keys as f64;
        let d = density((rank[i] + rank[i + 1]) / 2.0, range);
        let total = ((union as f64 * ratio.powf(d)).round() as usize).clamp(2, keys);
        let (ma, mb) = (metric(reds, a.time), metric(reds, b.time));
        let (small, big) = if na == nb {
            (total / 2, total - total / 2)
        } else {
            let small = family.min(total / 2).max(1);
            (small, total - small)
        };
        let (small, big) = (small.min(cap), big.min(cap));
        let a_big = if na == nb { ma >= mb } else { na > nb };
        (sizes[i], sizes[i + 1]) = if a_big { (big, small) } else { (small, big) };
        (firm[i], firm[i + 1]) = (true, true);
        i += 2;
    }
    firm
}

/// What a row must keep from the source's rolls, stairs and trills.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
struct Motif {
    /// A single note moving this way (-1 left, +1 right) from the previous
    /// row's single note: one column when `adjacent` (a stair step), at
    /// least one otherwise (a roll).
    step: Option<(i8, bool)>,
    /// The first row of a roll or stair: room for this many more steps in
    /// this direction.
    room: Option<(i8, usize)>,
    /// The same lanes as two rows back (a trill or jumptrill).
    repeat: bool,
    /// Part of a roll, stair, trill or jumptrill, whose columns come back by
    /// its shape (exempt from the jack limit, see [`jack_limit`]).
    figure: bool,
}

/// Source rows that are evenly spaced (within 2 ms or 3%) and at most ½ beat
/// apart, so they read as one figure.
fn even(rows: &[Row], reds: &[Red], i: usize) -> bool {
    if i < 2 {
        return i == 1
            && rows[1].time - rows[0].time <= red_at(reds, rows[1].time).beat / 2.0 + 2.0;
    }
    let (a, b) = (
        rows[i - 1].time - rows[i - 2].time,
        rows[i].time - rows[i - 1].time,
    );
    b <= red_at(reds, rows[i].time).beat / 2.0 + 2.0 && (a - b).abs() <= 2.0_f64.max(0.03 * b)
}

/// Rolls and stairs: maximal runs of at least four evenly spaced single notes
/// moving one way, as `(first row, last row, direction)`. A bouncing stair
/// (1234321) is two runs sharing its turning note.
fn rolls(rows: &[Row], reds: &[Red]) -> Vec<(usize, usize, i64)> {
    let column = |i: usize| rows[i].mask.trailing_zeros() as i64;
    let single = |i: usize| rows[i].mask.count_ones() == 1;
    let mut out = Vec::new();
    let mut start = 0;
    while start < rows.len() {
        let mut end = start;
        let mut dir = 0;
        while end + 1 < rows.len() && single(start) && single(end + 1) && even(rows, reds, end + 1)
        {
            let step = (column(end + 1) - column(end)).signum();
            if step == 0 || (dir != 0 && step != dir) {
                break;
            }
            dir = step;
            end += 1;
        }
        if end + 1 - start >= 4 {
            out.push((start, end, dir));
            start = end;
        } else {
            start += 1;
        }
    }
    out
}

/// A roll thinned to fit the target, in the kept rows' indices.
struct Quantized {
    /// First row of the roll in the source, which keys its note count.
    source: usize,
    /// How many notes it was given.
    notes: usize,
    start: usize,
    end: usize,
    dir: i64,
    /// The source roll was a stair (one column per step), so its quantized
    /// notes are too.
    stair: bool,
}

/// Which source rows a conversion to `keys` columns keeps, the rolls it
/// quantized, and the kept rows it moved (`(row, new time)`). A roll with more
/// notes than the target has columns cannot stay a roll, so it becomes a
/// full-width roll of the target: `keys` notes spread evenly between its first
/// and last note, at whatever snap that gives (a 1/8 7K roll 1234567 becomes
/// the 1/4 4K roll 1234 on notes 1, 3, 5 and 7; five ¼ notes become four ⅓
/// notes). Each new time takes the nearest source note, with its sounds, and
/// moves it there; the others are left out rather than squeezed in, which
/// would turn the roll into jacks or reverse it. A run's ends stay where they
/// are, so a bouncing stair turns on its source note and every run of it
/// keeps one spacing. Every other row is kept.
fn thin(
    rows: &[Row],
    reds: &[Red],
    keys: usize,
    counts: &HashMap<usize, usize>,
) -> (Vec<bool>, Vec<Quantized>, Vec<(usize, f64)>) {
    let mut keep = vec![true; rows.len()];
    let mut thinned = Vec::new();
    let mut moved = Vec::new();
    if keys < 2 {
        return (keep, Vec::new(), moved);
    }
    let column = |i: usize| rows[i].mask.trailing_zeros() as i64;
    for (start, end, dir) in rolls(rows, reds) {
        if end - start < keys {
            continue;
        }
        let m = counts.get(&start).copied().unwrap_or(keys);
        let (first, last) = (rows[start].time, rows[end].time);
        let mut chosen = start;
        for k in 1..m - 1 {
            let t = first + (last - first) * k as f64 / (m - 1) as f64;
            // Nearest source note after the previous pick, leaving one for
            // each pick still to come.
            let i = (chosen + 1..end - (m - 2 - k))
                .min_by(|&a, &b| {
                    (rows[a].time - t)
                        .abs()
                        .total_cmp(&(rows[b].time - t).abs())
                })
                .unwrap_or(chosen + 1);
            for keep in &mut keep[chosen + 1..i] {
                *keep = false;
            }
            if (rows[i].time - t).abs() > 0.5 {
                moved.push((i, t.round()));
            }
            chosen = i;
        }
        for keep in &mut keep[chosen + 1..end] {
            *keep = false;
        }
        let stair = (start..end).all(|i| (column(i + 1) - column(i)).abs() == 1);
        thinned.push((start, end, dir, stair, m));
    }
    // Source row index -> kept row index.
    let mut index = vec![0; rows.len()];
    let mut n = 0;
    for (i, &k) in keep.iter().enumerate() {
        index[i] = n;
        n += usize::from(k);
    }
    let quantized = thinned
        .into_iter()
        .map(|(source, end, dir, stair, notes)| Quantized {
            source,
            notes,
            start: index[source],
            // The run's last note may be off the stride.
            end: index[(source..=end).rev().find(|&i| keep[i]).unwrap_or(source)],
            dir,
            stair,
        })
        .collect();
    (keep, quantized, moved)
}

/// Rolls, stairs and (jump)trills of the source, the figures a key change
/// most easily scrambles into bursts. Rolls and stairs: at least four evenly
/// spaced single notes moving one way (stairs by one column each step). They
/// keep their direction, a stair keeps its single steps, the first note is
/// placed with room for the whole run, and every note stays a single note
/// (no chord is added inside it). Trills and jumptrills: at least four evenly
/// spaced rows alternating two disjoint lane sets. Each side gets a fixed
/// size for the whole run (trills stay single notes; jumptrills share the
/// source's coverage like dense pairs) and repeats its lanes exactly. Sizes
/// are written to `sizes`/`firm`; the rest is returned per row.
#[allow(clippy::too_many_arguments)]
fn motifs(
    rows: &[Row],
    reds: &[Red],
    sizes: &mut [usize],
    firm: &mut [bool],
    source_keys: usize,
    keys: usize,
    cap: usize,
    quantized: &[Quantized],
    rank: &[f64],
    range: (f64, f64),
) -> Vec<Motif> {
    let mut out = vec![Motif::default(); rows.len()];
    let column = |i: usize| rows[i].mask.trailing_zeros() as i64;
    // Quantized rolls are kept even when thinning left them under four notes
    // or more than ½ beat apart, where detection alone would miss them.
    let runs = rolls(rows, reds)
        .into_iter()
        .map(|(start, end, dir)| (start, end, dir, None))
        .chain(
            quantized
                .iter()
                .map(|q| (q.start, q.end, q.dir, Some(q.stair))),
        );
    for (start, end, dir, stair) in runs {
        for i in start..=end {
            out[i].figure = true;
            if !firm[i] {
                sizes[i] = 1;
                firm[i] = true;
            }
            if i > start {
                let adjacent = stair.unwrap_or((column(i) - column(i - 1)).abs() == 1);
                out[i].step = Some((dir as i8, adjacent));
            }
        }
        out[start].room = Some((dir as i8, end - start));
    }
    // Trills and jumptrills.
    let mut start = 0;
    while start + 1 < rows.len() {
        let (a, b) = (rows[start].mask, rows[start + 1].mask);
        let mut end = start + 1;
        if a & b == 0 && even(rows, reds, start + 1) {
            while end + 1 < rows.len()
                && rows[end + 1].mask == rows[end - 1].mask
                && even(rows, reds, end + 1)
            {
                end += 1;
            }
        }
        if end + 1 - start < 4 {
            start += 1;
            continue;
        }
        let (na, nb) = (a.count_ones() as usize, b.count_ones() as usize);
        let (sa, sb) = if na.max(nb) == 1 {
            (1, 1)
        } else {
            // Scaled like a dense pair (see `dense_pairs`).
            let ratio = keys as f64 / source_keys as f64;
            let d = density((rank[start] + rank[start + 1]) / 2.0, range);
            let high = (((na + nb) as f64 * ratio.powf(d)).round() as usize).clamp(2, keys);
            let sa = ((high * na) as f64 / (na + nb) as f64)
                .round()
                .clamp(1.0, (high - 1) as f64) as usize;
            (sa.min(cap), (high - sa).min(cap))
        };
        for i in start..=end {
            sizes[i] = if (i - start) % 2 == 0 { sa } else { sb };
            firm[i] = true;
            out[i].repeat = i >= start + 2;
            out[i].figure = true;
            // A trill is not also a roll.
            out[i].step = None;
            out[i].room = None;
        }
        start = end;
    }
    out
}

/// 7K+1 scratch rows: the most accented rows, at least a beat apart, until
/// about [`SCRATCH_SHARE`] of the notes are on the scratch. A beat apart keeps
/// the scratch an accent rather than a stream of its own (scratch streams are
/// an IIDX skill this does not invent). A scratch row gains a note (up to
/// `cap`) for it, so the keys keep their chord.
///
/// Rows of repeated measures copy their original's plan, then the whole chart
/// is checked in time order: a repeat can follow a different measure whose
/// last scratch is less than a beat earlier, and that repeated scratch is
/// dropped (with the note it added). `sizes` must already hold the twins'
/// copied sizes.
fn scratch_rows(
    rows: &[Row],
    reds: &[Red],
    accent: &[f64],
    twins: &[Option<usize>],
    sizes: &mut [usize],
    cap: usize,
) -> Vec<bool> {
    let spaced = |a: f64, b: f64| (b - a).abs() >= red_at(reds, a.max(b)).beat - 1.0;
    let own: Vec<usize> = (0..rows.len()).filter(|i| twins[*i].is_none()).collect();
    let notes: usize = own.iter().map(|i| sizes[*i]).sum();
    let wanted = (notes as f64 * SCRATCH_SHARE / (1.0 - SCRATCH_SHARE)).round() as usize;
    let mut order = own;
    order.sort_by(|a, b| accent[*b].total_cmp(&accent[*a]).then(a.cmp(b)));
    let mut taken: std::collections::BTreeMap<i64, f64> = std::collections::BTreeMap::new();
    let mut scratch = vec![false; rows.len()];
    for i in order {
        if taken.len() >= wanted {
            break;
        }
        let t = rows[i].time;
        let reach = red_at(reds, t).beat.ceil() as i64 + 1;
        let key = t.round() as i64;
        if taken
            .range(key - reach..=key + reach)
            .any(|(_, &u)| !spaced(u, t))
        {
            continue;
        }
        taken.insert(key, t);
        scratch[i] = true;
    }
    let mut last = f64::NEG_INFINITY;
    for i in 0..rows.len() {
        if let Some(t) = twins[i] {
            scratch[i] = scratch[t];
        }
        if !scratch[i] {
            continue;
        }
        if spaced(last, rows[i].time) {
            last = rows[i].time;
            sizes[i] = (sizes[i] + 1).min(cap);
        } else {
            scratch[i] = false;
        }
    }
    scratch
}

/// Which source notes of a row fill `m` target slots (target columns in
/// ascending order): duplicates spread evenly when growing, holds and
/// hitsounded notes first when shrinking. `true` marks a duplicate.
fn pick(notes: &[Note], row: &Row, m: usize) -> Vec<(usize, bool)> {
    let n = row.notes.len();
    if m >= n {
        return (0..m)
            .map(|i| {
                let s = i * n / m;
                (row.notes[s], i > 0 && (i - 1) * n / m == s)
            })
            .collect();
    }
    let mut order: Vec<usize> = (0..n).collect();
    let middle = (n as f64 - 1.0) / 2.0;
    let weight = |i: usize| {
        let note = &notes[row.notes[i]];
        2.0 * f64::from(u8::from(note.end.is_some()))
            + f64::from(u8::from(note.hitsound() != 0 || note.keysound().is_some()))
            - 0.01 * (i as f64 - middle).abs()
    };
    order.sort_by(|a, b| weight(*b).total_cmp(&weight(*a)).then(a.cmp(b)));
    order.truncate(m);
    order.sort_unstable();
    order.into_iter().map(|i| (row.notes[i], false)).collect()
}

// ---- Lane search ---------------------------------------------------------------

/// Source relations of a row to the previous two rows.
struct Relation {
    /// How much the previous row / the one before matters (1 within half a
    /// beat, fading to 0 at two beats).
    near1: f64,
    near2: f64,
    gap1: f64,
    jacks1: usize,
    jacks2: usize,
    trill: bool,
    same_hand: Option<bool>,
    direction: Option<i8>,
    single_run: bool,
    span: Option<f64>,
    side: u8,
    /// The source row has a one-column gap between two of its notes.
    bracket: bool,
}

/// For each row, the shortest gap from one of its notes back to the previous
/// note in the same source column (∞ when none).
fn repeats(rows: &[Row], notes: &[Note], keys: usize) -> Vec<f64> {
    let mut last = vec![f64::NEG_INFINITY; keys];
    rows.iter()
        .map(|row| {
            let gap = row
                .notes
                .iter()
                .map(|&n| row.time - last[notes[n].column])
                .fold(f64::INFINITY, f64::min);
            for &n in &row.notes {
                last[notes[n].column] = row.time;
            }
            gap
        })
        .collect()
}

/// Rows whose source jacks the conversion steers away: with Jacks below 0,
/// each measure is released with probability −Jacks (seeded), so −0.5 turns
/// about half the chordjack measures into chordstream and −1 all of them.
/// Whole measures, not single rows: a released row between kept ones would
/// only break a jack pattern into fragments. A weight on the jack cost
/// instead acts as a switch (on the library's 4K chordjack into 7K, rows
/// sharing a column went from 52% to 4% between Jacks −0.15 and −0.35).
fn released(rows: &[Row], reds: &[Red], jack_bias: f64, seed: i32) -> Vec<bool> {
    if jack_bias >= 0.0 {
        return vec![false; rows.len()];
    }
    rows.iter()
        .map(|row| {
            let index = reds
                .partition_point(|r| r.time <= row.time)
                .saturating_sub(1);
            let red = reds[index];
            let measure =
                ((row.time - red.time) / (red.beat * red.meter as f64) + 1e-6).floor() as i64;
            unit(seed, (index as u64) << 32 ^ measure as u64, 3) < -jack_bias
        })
        .collect()
}

/// One-column gaps between consecutive notes of `mask`.
fn brackets(mask: u32) -> u32 {
    (mask & (mask >> 2) & !(mask >> 1)).count_ones()
}

fn closeness(gap: f64, beat: f64) -> f64 {
    if gap <= beat / 2.0 {
        1.0
    } else {
        (1.0 - (gap - beat / 2.0) / (1.5 * beat)).max(0.0)
    }
}

fn sign(v: f64) -> i8 {
    if v > 1e-6 {
        1
    } else if v < -1e-6 {
        -1
    } else {
        0
    }
}

fn relations(rows: &[Row], reds: &[Red], layout: &Layout) -> Vec<Relation> {
    rows.iter()
        .enumerate()
        .map(|(i, row)| {
            let beat = red_at(reds, row.time).beat;
            let p1 = i.checked_sub(1).map(|j| &rows[j]);
            let p2 = i.checked_sub(2).map(|j| &rows[j]);
            let gap1 = p1.map_or(f64::INFINITY, |p| row.time - p.time);
            let n = row.notes.len();
            Relation {
                near1: p1.map_or(0.0, |p| closeness(row.time - p.time, beat)),
                near2: p2.map_or(0.0, |p| closeness(row.time - p.time, beat)),
                gap1,
                jacks1: p1.map_or(0, |p| (row.mask & p.mask).count_ones() as usize),
                jacks2: p2.map_or(0, |p| (row.mask & p.mask).count_ones() as usize),
                trill: matches!((p1, p2), (Some(a), Some(b)) if b.mask == row.mask && a.mask & row.mask == 0),
                same_hand: p1.map(|p| layout.side(p.mask) == layout.side(row.mask)),
                direction: p1.map(|p| sign(layout.centroid(row.mask) - layout.centroid(p.mask))),
                single_run: p1.is_some_and(|p| p.notes.len() == 1 && n == 1 && gap1 <= beat / 2.0),
                span: (n >= 2).then(|| layout.span(row.mask)),
                side: layout.side(row.mask),
                bracket: brackets(row.mask & !layout.scratch) > 0,
            }
        })
        .collect()
}

#[derive(Clone)]
struct State {
    node: u32,
    cost: f64,
    last: [f64; MAX_MANIA_KEYS as usize],
    busy: [f64; MAX_MANIA_KEYS as usize],
    /// Start of the hold running in each column (−∞ when none).
    held: [f64; MAX_MANIA_KEYS as usize],
    usage: [f32; MAX_MANIA_KEYS as usize],
    prev: u32,
    prev2: u32,
}

/// Uniform in (0, 1) from splitmix64 of (seed, a, b): the same question gets
/// the same answer whichever beam path or pass asks it.
fn unit(seed: i32, a: u64, b: u64) -> f64 {
    let mut z = (seed as u32 as u64) << 32 ^ a << 18 ^ b;
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    ((z >> 11) as f64 + 0.5) / (1u64 << 53) as f64
}

/// Gumbel noise for choosing `mask` at `row`.
fn noise(seed: i32, row: usize, mask: u32) -> f64 {
    -(-unit(seed, row as u64, u64::from(mask)).ln()).ln()
}

struct Search<'a> {
    rows: &'a [Row],
    notes: &'a [Note],
    reds: &'a [Red],
    relations: &'a [Relation],
    twins: &'a [Option<usize>],
    sizes: &'a [usize],
    /// Rows whose notes include the 7K+1 scratch (all false otherwise).
    scratch: &'a [bool],
    /// Rows whose planned size is not traded for fewer jacks (dense pairs,
    /// rolls, stairs, trills).
    firm: &'a [bool],
    /// What each row keeps of the source's rolls, stairs and trills.
    motif: &'a [Motif],
    accent: &'a [f64],
    layout: Layout,
    prior: &'a Prior,
    jack_bias: f64,
    /// See [`jack_limit`].
    jack_limit: f64,
    /// Rows whose source jacks are steered away (see [`released`]).
    released: &'a [bool],
    /// How soon the source hits a column again at each row: the shortest gap
    /// from any of the row's notes back to the previous note in its column.
    repeat: &'a [f64],
    temperature: f64,
    seed: i32,
}

impl Search<'_> {
    /// Lane mask and cut holds (columns whose running hold ends early to
    /// make room) per row.
    fn run(&self) -> Vec<(u32, u32)> {
        let keys = self.layout.keys;
        let mut arena: Vec<(u32, u32, u32)> = Vec::with_capacity(self.rows.len() * BEAM);
        let mut committed: Vec<Option<u32>> = vec![None; self.rows.len()];
        let mut beam = vec![State {
            node: u32::MAX,
            cost: 0.0,
            last: [f64::NEG_INFINITY; MAX_MANIA_KEYS as usize],
            busy: [f64::NEG_INFINITY; MAX_MANIA_KEYS as usize],
            held: [f64::NEG_INFINITY; MAX_MANIA_KEYS as usize],
            usage: [0.0; MAX_MANIA_KEYS as usize],
            prev: 0,
            prev2: 0,
        }];
        let mut children: Vec<(f64, usize, u32, u32)> = Vec::new();
        for (r, row) in self.rows.iter().enumerate() {
            let red = red_at(self.reds, row.time);
            let floor = (red.beat / 6.0).clamp(45.0, 100.0);
            let release = (red.beat / 8.0).clamp(30.0, 90.0);
            let shortest_hold = (red.beat / 4.0).max(floor);
            let size = self.sizes[r].min(keys);
            children.clear();
            for (b, state) in beam.iter().enumerate() {
                let twin =
                    self.twins[r].and_then(|t| self.ancestor(&arena, &committed, state, r, t));
                let licensed = if self.relations[r].jacks1 > 0 {
                    state.prev
                } else {
                    0
                };
                // Columns hit again faster than the source repeats any of
                // this row's columns (and faster than the jack limit) are
                // closed like the jack floor: the row gives up notes, or is
                // dropped when every column is that recent, rather than
                // turning a stream into vibro.
                // Below 3 columns every stream repeats them, and rolls,
                // stairs and trills repeat columns by their shape, so only the
                // floor applies to those.
                let recent = if keys < 3 || self.motif[r].figure {
                    floor
                } else {
                    floor.max(self.jack_limit.min(self.repeat[r] - 2.0))
                };
                let mut blocked = 0u32;
                // Fewer columns than the source's holds need: a hold already
                // held long enough may end early (release gap before this
                // row) rather than this row losing its note.
                let mut cuttable = 0u32;
                for c in 0..keys {
                    if row.time < state.busy[c] {
                        if row.time - release - state.held[c] >= shortest_hold {
                            cuttable |= 1 << c;
                        } else {
                            blocked |= 1 << c;
                        }
                    } else if row.time - state.last[c] < recent && licensed >> c & 1 == 0 {
                        blocked |= 1 << c;
                    }
                }
                // 7K+1: only planned scratch rows use the scratch, and they
                // must unless a hold occupies it.
                let mut required = 0u32;
                if self.scratch[r] && blocked & self.layout.scratch == 0 {
                    required = self.layout.scratch;
                } else {
                    blocked |= self.layout.scratch;
                }
                // The planned size or one note less (the jack-bias trade,
                // not offered on firm rows); smaller only when nothing else
                // fits, and the row is dropped only when no column is
                // playable at all.
                let mut tried: Vec<u32> = Vec::new();
                for s in (1..=size).rev() {
                    if !tried.is_empty() && (s + 1 < size || self.firm[r]) {
                        break;
                    }
                    let extras = [twin, Some(state.prev), Some(state.prev2)];
                    for mask in self.prior.candidates[s].iter().copied().chain(
                        extras
                            .into_iter()
                            .flatten()
                            .filter(|m| m.count_ones() as usize == s),
                    ) {
                        if mask & blocked != 0
                            || mask & required != required
                            || tried.contains(&mask)
                        {
                            continue;
                        }
                        tried.push(mask);
                        let cuts = mask & cuttable;
                        let cost = state.cost
                            + self.cost(r, state, mask, size, twin)
                            + W_CUT * f64::from(cuts.count_ones())
                            - self.temperature * noise(self.seed, r, mask);
                        children.push((cost, b, mask, cuts));
                    }
                }
                if tried.is_empty() {
                    children.push((state.cost + W_DROP * size as f64, b, 0, 0));
                }
            }
            // Rolls, stairs and trills keep their shape whenever any path
            // can; paths that cannot are dropped, so the beam does not drift
            // back into a scrambled figure. With no path able to, the costs
            // alone decide.
            let keeps = |c: &(f64, usize, u32, u32)| c.2 != 0 && self.keeps(r, &beam[c.1], c.2);
            if children.iter().any(keeps) {
                children.retain(keeps);
            }
            children.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)).then(a.1.cmp(&b.1)));
            let mut next: Vec<State> = Vec::with_capacity(BEAM);
            let mut kept: Vec<(u32, u32)> = Vec::with_capacity(BEAM);
            for &(cost, b, mask, cuts) in &children {
                let parent = &beam[b];
                if kept.contains(&(mask, parent.prev)) {
                    continue;
                }
                kept.push((mask, parent.prev));
                arena.push((mask, parent.node, cuts));
                let mut state = parent.clone();
                state.node = (arena.len() - 1) as u32;
                state.cost = cost;
                state.prev2 = parent.prev;
                state.prev = mask;
                for u in &mut state.usage[..keys] {
                    *u *= 0.98;
                }
                let slots = pick(self.notes, row, mask.count_ones() as usize);
                for (c, (note, _)) in (0..keys).filter(|c| mask >> c & 1 == 1).zip(slots) {
                    state.last[c] = row.time;
                    state.usage[c] += 1.0;
                    match self.notes[note].end {
                        Some(end) => {
                            state.busy[c] = end + release;
                            state.held[c] = row.time;
                        }
                        None => {
                            state.busy[c] = row.time + 1.0;
                            state.held[c] = f64::NEG_INFINITY;
                        }
                    }
                }
                next.push(state);
                if next.len() == BEAM {
                    break;
                }
            }
            beam = next;
            if r >= COMMIT_LAG {
                let mut node = beam[0].node;
                for _ in 0..COMMIT_LAG {
                    node = arena[node as usize].1;
                }
                committed[r - COMMIT_LAG].get_or_insert(arena[node as usize].0);
            }
        }
        let mut out = vec![(0, 0); self.rows.len()];
        let mut node = beam[0].node;
        for r in (0..self.rows.len()).rev() {
            let (mask, parent, cuts) = arena[node as usize];
            out[r] = (mask, cuts);
            node = parent;
        }
        out
    }

    /// Whether `mask` at row `r` keeps the source's roll, stair or trill.
    fn keeps(&self, r: usize, state: &State, mask: u32) -> bool {
        let motif = &self.motif[r];
        let keys = self.layout.keys as i64;
        let col = mask.trailing_zeros() as i64;
        if motif.repeat && state.prev2 != 0 && mask != state.prev2 {
            return false;
        }
        if let Some((dir, adjacent)) = motif.step
            && mask.count_ones() == 1
            && state.prev.count_ones() == 1
        {
            let step = col - state.prev.trailing_zeros() as i64;
            if step.signum() != i64::from(dir) || (adjacent && step.abs() != 1) {
                return false;
            }
        }
        if let Some((dir, steps)) = motif.room
            && mask.count_ones() == 1
        {
            let last = col + i64::from(dir) * steps as i64;
            if !(0..keys).contains(&last) {
                return false;
            }
        }
        true
    }

    /// The lane mask this beam path chose for earlier row `twin`.
    fn ancestor(
        &self,
        arena: &[(u32, u32, u32)],
        committed: &[Option<u32>],
        state: &State,
        r: usize,
        twin: usize,
    ) -> Option<u32> {
        let back = r - 1 - twin;
        if back > 4 * COMMIT_LAG {
            return committed[twin];
        }
        let mut node = state.node;
        for _ in 0..back {
            node = arena[node as usize].1;
        }
        Some(arena[node as usize].0)
    }

    fn cost(&self, r: usize, state: &State, mask: u32, size: usize, twin: Option<u32>) -> f64 {
        let rel = &self.relations[r];
        let source = &self.rows[r];
        let layout = &self.layout;
        let n = mask.count_ones() as usize;
        let mut cost = W_SHAPE * f64::from(self.prior.shape[mask as usize]);
        if mask & layout.scratch != 0 {
            let left_keys = mask & layout.left & !layout.scratch;
            cost += W_SCRATCH_HAND * f64::from(left_keys.count_ones());
        }
        // Jacks above 0 trades chord notes for jacks; below 0 it does not
        // make dropping chord notes cheaper still, so the density holds while
        // source jacks are steered away.
        let positive = self.jack_bias.max(0.0);
        if n < size {
            cost += W_REDUCE * (size - n) as f64 * (0.5 + positive) * (1.0 + self.accent[r]);
        }
        if state.prev != 0 {
            let jacks = (mask & state.prev).count_ones() as usize;
            let speed = (250.0 / rel.gap1).clamp(0.5, 4.0);
            if rel.jacks1 == 0 {
                cost += rel.near1 * W_NEW_JACK * (1.0 - positive) * speed * jacks as f64;
            } else {
                // In a released measure (see `released`) the source's jack
                // is not kept and costs like a new one, so chordjack can
                // become chordstream.
                let avoid = if self.released[r] { 1.0 } else { 0.0 };
                let keep = 1.0 - avoid;
                let want = ((rel.jacks1 * n) as f64 / source.notes.len() as f64)
                    .round()
                    .clamp(1.0, n.min(state.prev.count_ones() as usize) as f64);
                cost += keep * rel.near1.max(0.5) * W_JACK * (jacks as f64 - want).abs();
                if jacks == 0 {
                    // Losing the jack entirely changes the pattern's kind.
                    cost += keep * rel.near1.max(0.5) * W_JACK;
                }
                cost += avoid * rel.near1 * W_NEW_JACK * speed * jacks as f64;
            }
            if let Some(same) = rel.same_hand {
                let target = layout.side(mask) == layout.side(state.prev);
                if same != target {
                    cost += rel.near1 * W_HAND;
                }
            }
            if let Some(dir) = rel.direction {
                let target = sign(layout.centroid(mask) - layout.centroid(state.prev));
                if dir != target && rel.jacks1 == 0 {
                    cost += rel.near1 * W_DIRECTION;
                }
            }
            if rel.single_run
                && n == 1
                && state.prev.count_ones() == 1
                && (mask | state.prev) & layout.scratch == 0
            {
                let step = mask.trailing_zeros() as i64 - state.prev.trailing_zeros() as i64;
                cost +=
                    W_STEP * f64::from(self.prior.step[(step + layout.keys as i64 - 1) as usize]);
            }
        }
        if state.prev2 != 0 {
            let repeats = (mask & state.prev2).count_ones() as f64;
            if rel.trill {
                cost += rel.near2 * W_TRILL * (1.0 - repeats / n.max(1) as f64);
            } else {
                let want = (rel.jacks2 * n) as f64 / source.notes.len() as f64;
                cost += rel.near2 * W_LAG2 * (repeats - want).abs() / n.max(1) as f64;
            }
        }
        if rel.side != layout.side(mask) {
            cost += W_SIDE;
        }
        if let Some(span) = rel.span {
            cost += W_SPAN * (span - layout.span(mask)).abs();
        }
        if !rel.bracket && layout.keys >= 6 {
            cost += W_BRACKET * f64::from(brackets(mask & !layout.scratch));
        }
        // Column balance is a long-run style; a trill or jack the source asks
        // for repeats columns by definition, and a repeated measure repeats
        // its lanes, so balance fights none of them.
        let total: f32 = state.usage[..layout.keys].iter().sum();
        if total > 16.0 && !rel.trill && rel.jacks1 == 0 && twin.is_none() {
            for c in (0..layout.keys).filter(|c| mask >> c & 1 == 1) {
                let over = f64::from(state.usage[c] / total) - self.prior.column[c];
                cost += W_BALANCE * (over * layout.keys as f64).max(0.0);
            }
        }
        // Any other lane set than the repeated measure's (a smaller one too)
        // costs, unless repeating it would add a jack the source lacks (the
        // row before a repeat can differ from the row before the original).
        if let Some(t) = twin
            && t != mask
            && (rel.jacks1 > 0 || t & state.prev == 0)
        {
            cost += W_TWIN;
        }
        cost
    }
}

// ---- Conversion ----------------------------------------------------------------

fn scratch(text: &str) -> bool {
    value(text, "[General]", "SpecialStyle").is_some_and(|v| v.trim() == "1")
}

/// Converts a native mania chart to `o.keys` columns. Without a target the
/// text is returned unchanged with no report.
pub fn convert(
    text: &str,
    o: &Options,
    onsets: Option<&Onsets>,
) -> Result<(String, Option<Report>)> {
    let Some(target) = o.keys else {
        return Ok((text.to_owned(), None));
    };
    let source_keys = key_count_of(value(text, "[Difficulty]", "CircleSize").as_deref())
        .map_err(anyhow::Error::msg)? as usize;
    let keys = target as usize;
    let target_scratch = o.key_scratch;
    // A 7K+1 chart is charted as 7K on its keys, then gains its scratch.
    let key_columns = keys - usize::from(target_scratch);
    let source_layout = Layout::new(source_keys, scratch(text));
    // A full-width roll the beam cannot place (a jack floor from the row
    // before it, a held column) is planned again one note shorter, until the
    // beam keeps every quantized roll or they are down to two notes.
    let mut counts: HashMap<usize, usize> = HashMap::new();
    let (notes, reds, rows, thinned, masks, retimed_notes) = loop {
        let (mut notes, reds) = parse(text, source_keys)?;
        let mut all_rows = rows(&notes);
        // Rolls too wide for the target are quantized first; the left-out rows'
        // notes count as removed (their keysounds still play).
        let (keep, quantized, moved) = thin(&all_rows, &reds, key_columns, &counts);
        let mut retimed_notes = 0;
        for &(i, time) in &moved {
            all_rows[i].time = time;
            for &n in &all_rows[i].notes {
                notes[n].retime(time);
                retimed_notes += 1;
            }
        }
        let (mut rows, mut thinned) = (Vec::new(), Vec::new());
        for (row, keep) in all_rows.into_iter().zip(keep) {
            if keep {
                rows.push(row);
            } else {
                thinned.push(row);
            }
        }

        let layout = Layout::new(keys, target_scratch);
        let prior = Prior::new(keys, target_scratch);
        let accent = accents(&rows, &notes, &reds, onsets.filter(|_| o.key_audio));
        let twins = twins(&rows, &reds);
        let ratio = key_columns as f64 / source_keys as f64;
        let range = (o.key_density_low, o.key_density_high);
        let cap = o.key_max_chord.map_or(keys, |m| m as usize).min(keys);
        let key_cap = cap.min(key_columns);
        let rank = ranks(&rows, &reds, &accent);
        let mut sizes = sizes(&rows, &reds, &accent, &twins, &rank, ratio, range, key_cap);
        let mut firm = dense_pairs(
            &rows,
            &reds,
            &twins,
            &rank,
            &mut sizes,
            source_keys,
            key_columns,
            range,
            key_cap,
            o.seed,
            o.key_variety,
        );
        let motif = motifs(
            &rows,
            &reds,
            &mut sizes,
            &mut firm,
            source_keys,
            key_columns,
            key_cap,
            &quantized,
            &rank,
            range,
        );
        for i in 0..rows.len() {
            if let Some(t) = twins[i] {
                sizes[i] = sizes[t];
                firm[i] = firm[t];
            }
        }
        let scratch_row = if target_scratch {
            scratch_rows(&rows, &reds, &accent, &twins, &mut sizes, cap)
        } else {
            vec![false; rows.len()]
        };
        let relations = relations(&rows, &reds, &source_layout);
        let repeat = repeats(&rows, &notes, source_keys);
        let released = released(&rows, &reds, o.key_jacks, o.seed);
        let masks: Vec<(u32, u32)> = Search {
            rows: &rows,
            notes: &notes,
            reds: &reds,
            relations: &relations,
            twins: &twins,
            sizes: &sizes,
            scratch: &scratch_row,
            firm: &firm,
            motif: &motif,
            accent: &accent,
            layout,
            prior: &prior,
            jack_bias: o.key_jacks,
            jack_limit: jack_limit(o.key_jacks),
            released: &released,
            repeat: &repeat,
            temperature: o.key_variety,
            seed: o.seed,
        }
        .run();
        let mut shorter = false;
        for q in &quantized {
            let kept = (q.start..q.end).all(|i| {
                let (a, b) = (masks[i].0, masks[i + 1].0);
                let step = i64::from(b.trailing_zeros()) - i64::from(a.trailing_zeros());
                a.count_ones() == 1
                    && b.count_ones() == 1
                    && step.signum() == q.dir
                    && (!q.stair || step.abs() == 1)
            });
            if !kept && q.notes > 2 {
                counts.insert(q.source, q.notes - 1);
                shorter = true;
            }
        }
        if !shorter {
            break (notes, reds, rows, thinned, masks, retimed_notes);
        }
    };

    let mut report = Report {
        source_keys: source_keys as u32,
        keys: target,
        source_notes: notes.len(),
        retimed_notes,
        ..Report::default()
    };
    let mut lines: Vec<(f64, usize, Vec<String>)> = Vec::new();
    let mut samples: Vec<String> = Vec::new();
    // The last object placed in each column, for holds a later row cuts short.
    let mut open: [Option<usize>; MAX_MANIA_KEYS as usize] = [None; MAX_MANIA_KEYS as usize];
    for (row, &(mask, cuts)) in rows.iter().zip(&masks) {
        let release = (red_at(&reds, row.time).beat / 8.0).clamp(30.0, 90.0);
        for c in (0..keys).filter(|c| cuts >> c & 1 == 1) {
            let p = &mut lines[open[c].expect("a cut column holds a note")].2;
            let (_, rest) = p[5].split_once(':').unwrap_or(("", "0:0:0:0:"));
            p[5] = format!("{}:{rest}", number((row.time - release).round()));
            report.cut_holds += 1;
        }
        let columns: Vec<usize> = (0..keys).filter(|c| mask >> c & 1 == 1).collect();
        let slots = pick(&notes, row, columns.len());
        let mut placed: Vec<(usize, Vec<String>)> = Vec::new();
        for (&column, (index, copy)) in columns.iter().zip(&slots) {
            let note = &notes[*index];
            let mut p = note.parts.clone();
            p[0] = number(((column as f64 + 0.5) * 512.0 / keys as f64).floor());
            if *copy {
                // A chord shares one hitsound (ranking criteria: avoid the
                // same hitsound on several notes of a chord).
                p[4] = "0".into();
                p.truncate(5);
                p.push(match note.end {
                    Some(end) => format!("{}:0:0:0:0:", number(end)),
                    None => "0:0:0:0:".into(),
                });
            }
            placed.push((column, p));
        }
        let kept: Vec<usize> = slots.iter().map(|s| s.0).collect();
        for &index in row.notes.iter().filter(|i| !kept.contains(i)) {
            let note = &notes[index];
            if let Some((file, volume)) = note.keysound() {
                samples.push(format!(
                    "Sample,{},0,\"{}\",{}",
                    number(note.time),
                    file,
                    if volume == 0 { 100 } else { volume }
                ));
                report.keysounds += 1;
                continue;
            }
            let additions = note.hitsound() & 14;
            if additions == 0 {
                continue;
            }
            match placed
                .iter_mut()
                .find(|(_, p)| p[4].trim().parse::<u32>().unwrap_or(0) & 14 == 0)
            {
                Some((_, p)) => {
                    let h = p[4].trim().parse::<u32>().unwrap_or(0);
                    p[4] = (h | additions).to_string();
                }
                None => report.lost_hitsounds += 1,
            }
        }
        if columns.is_empty() {
            report.dropped_rows += 1;
        }
        report.notes += placed.len();
        for (c, p) in placed {
            open[c] = Some(lines.len());
            lines.push((row.time, c, p));
        }
    }
    // Rows thinned out of rolls: their sounds are handled like those of any
    // removed note (keysounds as samples; hitsounds have no note left).
    for row in &thinned {
        for &index in &row.notes {
            let note = &notes[index];
            report.thinned_notes += 1;
            if let Some((file, volume)) = note.keysound() {
                samples.push(format!(
                    "Sample,{},0,\"{}\",{}",
                    number(note.time),
                    file,
                    if volume == 0 { 100 } else { volume }
                ));
                report.keysounds += 1;
            } else if note.hitsound() & 14 != 0 {
                report.lost_hitsounds += 1;
            }
        }
    }
    lines.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));

    let version = value(text, "[Metadata]", "Version").unwrap_or_default();
    let label = |keys: usize, scratch: bool| {
        if scratch {
            format!("{}K+1", keys - 1)
        } else {
            format!("{keys}K")
        }
    };
    let (from, to) = (
        label(source_keys, source_layout.scratch != 0),
        label(keys, target_scratch),
    );
    // osu! marks N+1 charts with SpecialStyle (ranking criteria require it
    // for 7K+1); a source without the line gets one in [General].
    let style = format!("SpecialStyle: {}", u8::from(target_scratch));
    let mut styled = false;
    let mut out: Vec<String> = Vec::new();
    let mut section = "";
    let mut wrote = false;
    let mut events = false;
    for raw in text.lines() {
        let line = raw.trim().trim_start_matches('\u{feff}');
        if line.starts_with('[') {
            if section == "[Events]" && !samples.is_empty() {
                out.append(&mut samples);
            }
            if section == "[General]" && !styled && target_scratch {
                let end = out
                    .iter()
                    .rposition(|l| !l.trim().is_empty())
                    .map_or(0, |p| p + 1);
                out.insert(end, style.clone());
                styled = true;
            }
            section = line;
            events |= line == "[Events]";
        }
        if section == "[HitObjects]" {
            if !wrote {
                out.push(raw.to_owned());
                out.extend(lines.iter().map(|l| l.2.join(",")));
                wrote = true;
            }
            continue;
        }
        let replaced = match (section, line.split_once(':').map(|(k, _)| k.trim())) {
            ("[Difficulty]", Some("CircleSize")) => Some(format!("CircleSize:{target}")),
            ("[General]", Some("SpecialStyle")) => {
                styled = true;
                Some(style.clone())
            }
            ("[Metadata]", Some("Version")) => Some(format!("Version:{version} ({from}→{to})")),
            _ => None,
        };
        out.push(replaced.unwrap_or_else(|| raw.to_owned()));
    }
    if section == "[Events]" && !samples.is_empty() {
        out.append(&mut samples);
    }
    ensure!(
        samples.is_empty() || events,
        "map has no [Events] section for dropped keysounds"
    );
    ensure!(wrote, "map has no [HitObjects] section");
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    Ok((out.join(newline) + newline, Some(report)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accent_ranks_use_each_rows_own_two_beats_across_tempo_changes() {
        // 500 ms beats until 4000, 100 ms until 4500, then 500 ms again: a
        // ±1000 ms window, ±200 ms after the speedup (later rows drop out)
        // and ±1000 ms again after the slowdown (earlier rows come back).
        // Accents rise with time except the last two rows, whose accents sit
        // among the rows each window must include or leave out.
        let reds = [
            Red {
                time: 0.0,
                beat: 500.0,
                meter: 4,
            },
            Red {
                time: 4000.0,
                beat: 100.0,
                meter: 4,
            },
            Red {
                time: 4500.0,
                beat: 500.0,
                meter: 4,
            },
        ];
        let times: Vec<f64> = (0..40)
            .map(|i| f64::from(i) * 100.0)
            .chain([4050.0, 4600.0])
            .collect();
        let rows: Vec<Row> = times
            .iter()
            .map(|&time| Row {
                time,
                notes: vec![0],
                mask: 1,
            })
            .collect();
        let mut accent: Vec<f64> = (0..rows.len()).map(|i| i as f64).collect();
        (accent[40], accent[41]) = (38.5, 36.5);
        let got = ranks(&rows, &reds, &accent);
        for (i, row) in rows.iter().enumerate() {
            let reach = 2.0 * red_at(&reds, row.time).beat;
            let window: Vec<usize> = (0..rows.len())
                .filter(|&j| (rows[j].time - row.time).abs() <= reach)
                .collect();
            let want = if window.len() < 2 {
                0.5
            } else {
                window.iter().filter(|&&j| accent[j] < accent[i]).count() as f64
                    / (window.len() - 1) as f64
            };
            assert!(
                (got[i] - want).abs() < 1e-9,
                "row at {}: {} vs {want}",
                row.time,
                got[i]
            );
        }
    }

    #[test]
    fn a_repeated_scratch_too_close_to_the_previous_measure_is_dropped() {
        // Measure B (0–2000 ms), a different measure A ending with its
        // strongest accent ½ beat before the next downbeat (3750),
        // then B again (4000–6000, a repeat). B's own plan scratches its
        // downbeat; copied to the repeat, that lands 250 ms after A's scratch.
        let row = |time: f64| Row {
            time,
            notes: vec![0],
            mask: 1,
        };
        let rows: Vec<Row> = [0.0, 1000.0, 2000.0, 3750.0, 4000.0, 5000.0]
            .into_iter()
            .map(row)
            .collect();
        let reds = [Red {
            time: 0.0,
            beat: 500.0,
            meter: 4,
        }];
        let accent = [0.9, 0.1, 0.1, 1.0, 0.9, 0.1];
        let twins = [None, None, None, None, Some(0), Some(1)];
        let mut sizes = vec![6; rows.len()];
        let scratch = scratch_rows(&rows, &reds, &accent, &twins, &mut sizes, 7);
        assert_eq!(scratch, [true, false, false, true, false, false]);
        // Only kept scratches added their note.
        assert_eq!(sizes, [7, 6, 6, 7, 6, 6]);
        let times: Vec<f64> = (0..rows.len())
            .filter(|i| scratch[*i])
            .map(|i| rows[i].time)
            .collect();
        assert!(times.windows(2).all(|w| w[1] - w[0] >= 499.0));
    }
}
