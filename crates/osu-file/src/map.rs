use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub rate: f64,
    pub target_bpm: Option<f64>,
    pub pitch_preserving: bool,
    pub hp: Option<f64>,
    pub cs: Option<f64>,
    pub ar: Option<f64>,
    pub od: Option<f64>,
    pub lock_ar: bool,
    pub lock_od: bool,
    pub mods: Vec<String>,
    pub seed: i32,
    pub mirror: String,
    pub angle_sharpness: f32,
    /// Source-time ranges to keep. Empty keeps the whole map.
    pub trims: Vec<crate::trim::Range>,
    /// Silence kept before the first object of each trimmed section.
    pub lead_in_ms: f64,
    /// Time kept after the last object (including tails) of each section.
    pub lead_out_ms: f64,
    /// Silent break inserted between consecutive sections.
    pub gap_ms: f64,
    /// Audio fade at each section edge; 0 cuts hard.
    pub fade_ms: f64,
    /// Experimental key-mode conversion target for native mania maps; `None`
    /// keeps the key count.
    pub keys: Option<u32>,
    /// With `keys` 8: 7K+1 (IIDX-like, scratch on the left, P1 side; Mirror
    /// gives P2) instead of 4+4 8K.
    pub key_scratch: bool,
    /// Chord sizes scale by `(target keys / source keys)^density`: 0 keeps
    /// them, 1 scales them with the key count. Each row's density lies
    /// between `key_density_low` (the least accented rows) and
    /// `key_density_high` (the most accented: downbeats, hitsounds, the
    /// source's own bigger chords), dense chordstream pairs included.
    pub key_density_low: f64,
    pub key_density_high: f64,
    /// How strongly to prefer dropping a chord note over adding a jack the
    /// source lacks: 0 weighs new jacks heaviest, 1 keeps chord sizes and
    /// accepts the jacks they need. Below 0, down to −1, the source's own
    /// jacks are steered away too (at −1 they cost like new jacks), turning
    /// chordjack into chordstream. It also sets the jack limit
    /// (`keys::jack_limit`).
    pub key_jacks: f64,
    /// Randomness among equally fitting lane choices; the seed picks them.
    pub key_variety: f64,
    /// Largest chord in the converted map; `None` allows the target key count.
    pub key_max_chord: Option<u32>,
    /// Use the song's onsets to decide which rows carry the bigger chords.
    pub key_audio: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            rate: 1.0,
            target_bpm: None,
            pitch_preserving: true,
            hp: None,
            cs: None,
            ar: None,
            od: None,
            lock_ar: false,
            lock_od: false,
            mods: Vec::new(),
            seed: 0,
            mirror: "horizontal".into(),
            angle_sharpness: 7.0,
            trims: Vec::new(),
            lead_in_ms: 2000.0,
            lead_out_ms: 1000.0,
            gap_ms: 2000.0,
            fade_ms: 0.0,
            keys: None,
            key_density_low: 0.0,
            key_density_high: 0.5,
            key_jacks: 0.5,
            key_variety: 0.5,
            key_max_chord: None,
            key_audio: true,
            key_scratch: false,
        }
    }
}
/// Prefix of the settings a practice copy writes into `[Metadata] Tags`.
pub const TAG_NAMESPACE: &str = "vosu:";
pub fn number(v: f64) -> String {
    let s = format!("{v:.6}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}
pub fn ar_ms(ar: f64) -> f64 {
    if ar < 5.0 {
        1800.0 - 120.0 * ar
    } else {
        1200.0 - 150.0 * (ar - 5.0)
    }
}
pub fn ms_ar(ms: f64) -> f64 {
    if ms > 1200.0 {
        (1800.0 - ms) / 120.0
    } else {
        5.0 + (1200.0 - ms) / 150.0
    }
}
pub fn rate_from_bpm(bpm: f64, target: f64) -> Result<f64> {
    anyhow::ensure!(bpm > 0.0 && target.is_finite(), "invalid BPM");
    let r = target / bpm;
    anyhow::ensure!((0.5..=2.0).contains(&r), "rate must be 0.5–2.0");
    Ok(r)
}
pub fn value(text: &str, section: &str, key: &str) -> Option<String> {
    let mut current = "";
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.starts_with('[') {
            current = line;
        }
        if current == section
            && let Some((k, v)) = line.split_once(':')
            && k.trim() == key
        {
            return Some(v.trim().to_owned());
        }
    }
    None
}
pub fn bpm(text: &str) -> Result<f64> {
    let mut timing = false;
    let mut beats = Vec::<(f64, f64)>::new();
    for line in text.lines() {
        if line.starts_with('[') {
            timing = line.trim() == "[TimingPoints]";
        }
        if timing
            && let Some((_, rest)) = line.split_once(',')
            && let Some(v) = rest.split(',').next().and_then(|s| s.parse::<f64>().ok())
            && v > 0.0
        {
            beats.push((v, 60000.0 / v));
        }
    }
    beats
        .first()
        .map(|v| v.1)
        .context("map has no uninherited timing point")
}
pub fn effective(options: &Options, text: &str) -> Result<Options> {
    let mut o = options.clone();
    crate::mods::validate(&o, text)?;
    o.angle_sharpness = (o.angle_sharpness / 0.1).round_ties_even() * 0.1;
    if o.rate == 1.0 && o.target_bpm.is_none() {
        if o.mods.iter().any(|m| matches!(m.as_str(), "DT" | "NC")) {
            o.rate = 1.5;
        } else if o.mods.iter().any(|m| matches!(m.as_str(), "HT" | "DC")) {
            o.rate = 0.75;
        }
    }
    if let Some(target) = o.target_bpm {
        o.rate = rate_from_bpm(bpm(text)?, target)?;
    }
    anyhow::ensure!(
        o.rate.is_finite() && (0.5..=2.0).contains(&o.rate),
        "rate must be 0.5–2.0"
    );
    for x in [o.hp, o.cs, o.ar, o.od].into_iter().flatten() {
        anyhow::ensure!(
            x.is_finite() && (0.0..=10.0).contains(&x),
            "stats must be 0–10"
        );
    }
    crate::trim::validate(&o)?;
    Ok(o)
}
pub fn csv(line: &str) -> Vec<String> {
    let mut quote = false;
    let mut start = 0;
    let mut out = Vec::new();
    for (i, c) in line.char_indices() {
        if c == '"' {
            quote = !quote;
        }
        if c == ',' && !quote {
            out.push(line[start..i].to_owned());
            start = i + 1;
        }
    }
    out.push(line[start..].to_owned());
    out
}
fn scale(parts: &mut [String], i: usize, rate: f64) -> Result<()> {
    let p = parts.get_mut(i).context("missing timestamp")?;
    *p = number((p.trim().parse::<f64>().context("invalid timestamp")? / rate).round());
    Ok(())
}
/// A transformed map with its trim windows (source time; empty when untrimmed).
pub struct Output {
    pub text: String,
    pub windows: Vec<crate::trim::Window>,
    pub warnings: Vec<String>,
}
/// Key conversion, then mods (on the whole map, so a trimmed section matches
/// the same section of an untrimmed copy), then trims, then the rate change.
/// `onsets` are the song's, for key conversion's accents; `None` places
/// chords from the chart alone.
pub fn transform(
    text: &str,
    o: &Options,
    audio: &str,
    onsets: Option<&crate::onsets::Onsets>,
) -> Result<Output> {
    let mut o = effective(o, text)?;
    // The rate is resolved against the source map's BPM; trimming changes the
    // first red line, so the target must not be re-resolved later.
    o.target_bpm = None;
    let (converted, report) = crate::keys::convert(text, &o, onsets)?;
    let changed = crate::mods::apply(&converted, &o)?;
    let (trimmed, windows, mut warnings) = crate::trim::apply(&changed, &o)?;
    if let Some(report) = &report {
        warnings.splice(0..0, report.warnings());
    }
    Ok(Output {
        text: retime(&trimmed, &o, audio)?,
        windows,
        warnings,
    })
}

fn retime(text: &str, o: &Options, audio: &str) -> Result<String> {
    let o = effective(o, text)?;
    let mut section = String::new();
    let mut out = Vec::new();
    let mode = value(text, "[General]", "Mode").unwrap_or_default();
    let original_ar: f64 = value(text, "[Difficulty]", "ApproachRate")
        .or_else(|| value(text, "[Difficulty]", "OverallDifficulty"))
        .unwrap_or_else(|| "5".into())
        .parse()?;
    let original_od: f64 = value(text, "[Difficulty]", "OverallDifficulty")
        .unwrap_or_else(|| "5".into())
        .parse()?;
    let ar =
        o.ar.unwrap_or_else(|| {
            if o.lock_ar {
                original_ar
            } else {
                ms_ar(ar_ms(original_ar) / o.rate)
            }
        })
        .clamp(0.0, 10.0);
    let od_base = if mode == "1" {
        (50.0, 3.0)
    } else if mode == "3" {
        (64.0, 3.0)
    } else {
        (80.0, 6.0)
    };
    let od =
        o.od.unwrap_or_else(|| {
            if o.lock_od {
                original_od
            } else {
                (od_base.0 - (od_base.0 - od_base.1 * original_od) / o.rate) / od_base.1
            }
        })
        .clamp(0.0, 10.0);
    // The name stays short enough for song select: what tells copies of one
    // difficulty apart (key conversion, written by `keys::convert`, rate,
    // mods, trimmed sections). Every setting, the seed included, goes into
    // Tags, where osu! search finds them; copies differing only in seed share
    // a name (their files are named by content hash, so they never collide).
    let short = |v: f64| number((v * 10.0).round() / 10.0);
    let mut name = value(text, "[Metadata]", "Version").unwrap_or_default();
    if o.rate != 1.0 {
        name.push_str(&format!(" {}x", number(o.rate)));
    }
    if !o.mods.is_empty() {
        name.push_str(&format!(" +{}", o.mods.join("+")));
    }
    let seeded = o.keys.is_some() || o.mods.iter().any(|m| m == "RD");
    if !o.trims.is_empty() {
        name.push_str(&format!(" trim {}", crate::trim::label(&o)));
    }
    // Stats only where the ruleset uses them (no AR for mania/taiko, no OD
    // for catch), to one decimal like the rest of the UI; [Difficulty] and
    // timing values stay exact.
    let mut tags = vec![
        format!("rate={}", number(o.rate)),
        format!("bpm={}", short(bpm(text)? * o.rate)),
    ];
    if matches!(mode.as_str(), "0" | "2" | "") {
        tags.push(format!("ar={}", short(ar)));
    }
    if mode != "2" {
        tags.push(format!("od={}", short(od)));
    }
    if let Some(hp) = o.hp {
        tags.push(format!("hp={}", number(hp)));
    }
    if let Some(cs) = o.cs {
        tags.push(format!("cs={}", number(cs)));
    }
    if !o.mods.is_empty() {
        tags.push(format!("mods={}", o.mods.join(",")));
    }
    if seeded {
        tags.push(format!("seed={}", o.seed));
    }
    if mode == "0" && o.mods.iter().any(|m| m == "MR") {
        tags.push(format!("mirror={}", o.mirror));
    }
    if mode == "0" && o.mods.iter().any(|m| m == "RD") {
        tags.push(format!(
            "sharpness={}",
            number(f64::from(o.angle_sharpness))
        ));
    }
    if let Some(keys) = o.keys {
        tags.push(format!(
            "keys={}",
            if o.key_scratch {
                "7+1".to_owned()
            } else {
                keys.to_string()
            }
        ));
        tags.push(format!(
            "density={}-{}",
            number(o.key_density_low),
            number(o.key_density_high)
        ));
        tags.push(format!("jacks={}", number(o.key_jacks)));
        tags.push(format!("variety={}", number(o.key_variety)));
        if let Some(m) = o.key_max_chord {
            tags.push(format!("maxchord={m}"));
        }
        tags.push(format!("audio={}", if o.key_audio { "on" } else { "off" }));
    }
    if !o.trims.is_empty() {
        tags.push(format!("trim={}", crate::trim::label(&o)));
    }
    // Generated tags are namespaced (`vosu:key=value`) so a practice copy of a
    // practice copy replaces exactly the earlier settings and keeps every
    // other tag, including the mapper's own `key=value` ones.
    let mut all: Vec<String> = value(text, "[Metadata]", "Tags")
        .unwrap_or_default()
        .split_whitespace()
        .filter(|t| *t != "vosu-practice" && !t.starts_with(TAG_NAMESPACE))
        .map(str::to_owned)
        .collect();
    all.push("vosu-practice".into());
    all.extend(tags.into_iter().map(|t| format!("{TAG_NAMESPACE}{t}")));
    let tags = all.join(" ");
    let mut tagged = false;
    let variables = variables(text);
    for raw in text.lines() {
        let line = raw.trim().trim_start_matches('\u{feff}');
        if line.starts_with('[') {
            // A map without a Tags line gets one at the end of [Metadata].
            if section == "[Metadata]" && !tagged {
                let end = out
                    .iter()
                    .rposition(|l: &String| !l.trim().is_empty())
                    .map_or(0, |p| p + 1);
                out.insert(end, format!("Tags:{tags}"));
                tagged = true;
            }
            section = line.to_owned();
            out.push(raw.to_owned());
            continue;
        }
        if line.is_empty() || line.starts_with("//") {
            out.push(raw.to_owned());
            continue;
        }
        if let Some((key, val)) = line.split_once(':') {
            let replacement = match (section.as_str(), key.trim()) {
                ("[General]", "AudioFilename") => Some(audio.to_owned()),
                ("[General]", "AudioLeadIn") => {
                    Some(number((val.trim().parse::<f64>()? / o.rate).round()))
                }
                ("[General]", "PreviewTime") => Some(if val.trim() == "-1" {
                    "-1".into()
                } else {
                    number((val.trim().parse::<f64>()? / o.rate).round())
                }),
                ("[Editor]", "Bookmarks") => Some(
                    val.split(',')
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| {
                            s.trim()
                                .parse::<f64>()
                                .map(|n| number((n / o.rate).round()))
                        })
                        .collect::<std::result::Result<Vec<_>, _>>()?
                        .join(","),
                ),
                ("[Metadata]", "Version") => Some(name.clone()),
                ("[Metadata]", "Tags") => {
                    tagged = true;
                    Some(tags.clone())
                }
                ("[Metadata]", "BeatmapID") => Some("0".into()),
                ("[Difficulty]", "ApproachRate") => Some(number(ar)),
                ("[Difficulty]", "OverallDifficulty") => Some(number(od)),
                ("[Difficulty]", "HPDrainRate") => o.hp.map(number),
                ("[Difficulty]", "CircleSize") => o.cs.map(number),
                _ => None,
            };
            if let Some(v) = replacement {
                out.push(format!("{}:{v}", key.trim()));
                continue;
            }
        }
        let expanded = expand(line, &variables);
        let mut p = csv(&expanded);
        match section.as_str() {
            "[TimingPoints]" => {
                p[0] = number(p[0].parse::<f64>()? / o.rate);
                if p.get(1).context("missing beat length")?.parse::<f64>()? > 0.0 {
                    p[1] = number(p[1].parse::<f64>()? / o.rate);
                }
            }
            "[HitObjects]" => {
                scale(&mut p, 2, o.rate)?;
                let kind: u32 = p.get(3).context("missing object type")?.parse()?;
                if kind & 8 != 0 {
                    scale(&mut p, 5, o.rate)?;
                }
                if kind & 128 != 0 {
                    let end = p.get(5).context("missing hold end")?.clone();
                    let (time, rest) = end.split_once(':').unwrap_or((&end, ""));
                    p[5] = format!("{}:{rest}", number((time.parse::<f64>()? / o.rate).round()));
                }
            }
            "[Events]" => {
                if !retime_event(&mut p, o.rate)? {
                    out.push(raw.to_owned());
                    continue;
                }
            }
            _ => {
                out.push(raw.to_owned());
                continue;
            }
        }
        let indent = &raw[..raw.len() - raw.trim_start().len()];
        out.push(format!("{indent}{}", p.join(",")));
    }
    if value(text, "[General]", "AudioFilename").is_none() {
        bail!("missing AudioFilename");
    }
    // Old format maps omit AR; explicitly emit the rate-adjusted value.
    if value(text, "[Difficulty]", "ApproachRate").is_none() {
        let i = out
            .iter()
            .position(|l| l.trim() == "[Difficulty]")
            .context("missing Difficulty section")?;
        out.insert(i + 1, format!("ApproachRate:{}", number(ar)));
    }
    if value(text, "[Metadata]", "BeatmapID").is_none() {
        let i = out
            .iter()
            .position(|l| l.trim() == "[Metadata]")
            .context("missing Metadata section")?;
        out.insert(i + 1, "BeatmapID:0".into());
    }
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    Ok(out.join(newline) + newline)
}

fn retime_event(p: &mut [String], rate: f64) -> Result<bool> {
    match p[0].trim() {
        "3" | "Colour" => scale(p, 1, rate)?,
        "2" | "Break" => {
            scale(p, 1, rate)?;
            scale(p, 2, rate)?;
        }
        "0" | "1" | "Video" | "Background" | "Sample" | "5" => scale(p, 1, rate)?,
        "Animation" | "6" => {
            if p.len() > 7 {
                scale(p, 7, rate)?;
            }
        }
        "L" => scale(p, 1, rate)?,
        "T" => {
            if p.len() > 2 && !p[2].is_empty() {
                scale(p, 2, rate)?;
            }
            if p.len() > 3 && !p[3].is_empty() {
                scale(p, 3, rate)?;
            }
        }
        "F" | "M" | "MX" | "MY" | "S" | "V" | "R" | "C" | "P" => {
            scale(p, 2, rate)?;
            if p.len() > 3 && !p[3].is_empty() {
                scale(p, 3, rate)?;
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}

pub fn storyboard(text: &str, rate: f64) -> Result<String> {
    let mut out = Vec::new();
    let variables = variables(text);
    for raw in text.lines() {
        let expanded = expand(raw.trim(), &variables);
        let mut p = csv(&expanded);
        if raw.trim().starts_with("//") || !retime_event(&mut p, rate)? {
            out.push(raw.to_owned());
        } else {
            let indent = &raw[..raw.len() - raw.trim_start().len()];
            out.push(format!("{indent}{}", p.join(",")));
        }
    }
    Ok(out.join("\n") + "\n")
}

pub fn referenced_assets(text: &str) -> Vec<String> {
    let mut names = std::collections::BTreeSet::new();
    let mut section = "[Events]";
    let variables = variables(text);
    for line in text.lines() {
        if line.starts_with('[') {
            section = line.trim();
            continue;
        }
        let expanded = expand(line.trim(), &variables);
        let p = csv(&expanded);
        let field = match (section, p[0].trim()) {
            ("[Events]", "0" | "1" | "Video" | "Background") => p.get(2),
            ("[Events]", "Sprite" | "Animation" | "4" | "6" | "Sample" | "5") => p.get(3),
            _ => None,
        };
        if let Some(name) = field {
            let name = name.trim_matches('"').replace('\\', "/");
            if section == "[Events]" && matches!(p[0].trim(), "Animation" | "6") {
                if let Some(count) = p.get(6).and_then(|v| v.parse::<usize>().ok())
                    && let Some((base, ext)) = name.rsplit_once('.')
                {
                    for frame in 0..count {
                        names.insert(format!("{base}{frame}.{ext}"));
                    }
                }
            } else {
                names.insert(name);
            }
        }
        // Custom per-object sample filenames are the last hit-sample component.
        if section == "[HitObjects]"
            && p.len() >= 6
            && let Some(sample) = p.last().and_then(|s| s.rsplit(':').next())
            && !sample.is_empty()
            && sample.contains('.')
        {
            names.insert(sample.replace('\\', "/"));
        }
    }
    names.into_iter().collect()
}

fn variables(text: &str) -> Vec<(&str, &str)> {
    let mut section = "";
    let mut vars = Vec::new();
    for line in text.lines() {
        if line.starts_with('[') {
            section = line.trim();
        } else if section == "[Variables]"
            && let Some((k, v)) = line.split_once('=')
            && k.trim().starts_with('$')
        {
            vars.push((k.trim(), v.trim()));
        }
    }
    vars.sort_by_key(|(k, _)| std::cmp::Reverse(k.len()));
    vars
}
fn expand<'a>(line: &'a str, vars: &[(&str, &str)]) -> std::borrow::Cow<'a, str> {
    let mut result = std::borrow::Cow::Borrowed(line);
    for (key, value) in vars {
        if result.contains(key) {
            result = std::borrow::Cow::Owned(result.replace(key, value));
        }
    }
    result
}
