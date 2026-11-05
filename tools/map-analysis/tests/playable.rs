//! Slider and spinner objects in native mania charts are converted as osu!
//! (lazer) plays them, and so is the Invert mod (tests/reference/lazer/
//! generate.py); every system then rates the chart.
use mania_keys::key_count;
use rosu_map::{Beatmap, section::hit_objects::HitObjectKind};
use serde_json::Value;
use vosu_map_analysis::{
    Params, calculate, checksum,
    playable::{invert, playable},
};

/// Notes and holds as lazer's oracle prints them: start, end, column, kind.
fn played(bytes: &[u8], inverted: bool) -> (u32, Vec<(f64, f64, u32, &'static str)>) {
    let mut converted = playable(bytes).unwrap().into_owned();
    if inverted {
        converted = invert(&converted).unwrap();
    }
    let map = Beatmap::from_bytes(&converted).unwrap();
    let keys = key_count(map.circle_size).unwrap();
    // lazer's decoder shifts pre-v5 charts by 24 ms; rosu-map does not. A
    // uniform shift changes no rating.
    let shift = if map.format_version < 5 { 24.0 } else { 0.0 };
    let mut objects: Vec<_> = map
        .hit_objects
        .iter()
        .map(|o| {
            let (x, end, kind) = match &o.kind {
                HitObjectKind::Circle(c) => (c.pos.x, o.start_time, "note"),
                HitObjectKind::Hold(h) => (h.pos_x, o.start_time + h.duration, "hold"),
                other => panic!("unconverted object {other:?}"),
            };
            let column = ((x * keys as f32 / 512.0).floor() as u32).min(keys - 1);
            (o.start_time + shift, end + shift, column, kind)
        })
        .collect();
    objects.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
    (keys, objects)
}

fn compare(reference: &[Value], path_of: impl Fn(&str) -> String) {
    for (r, (field, inverted)) in reference
        .iter()
        .flat_map(|r| [(r, ("objects", false)), (r, ("inverted", true))])
    {
        let path = path_of(r["chart"].as_str().unwrap());
        let (keys, ours) = played(&std::fs::read(&path).unwrap(), inverted);
        assert_eq!(u64::from(keys), r["columns"].as_u64().unwrap(), "{path}");
        let mut lazer: Vec<(f64, f64, u32, String)> = r[field]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| {
                (
                    o[0].as_f64().unwrap(),
                    o[1].as_f64().unwrap(),
                    o[2].as_u64().unwrap() as u32,
                    o[3].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        lazer.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
        assert_eq!(ours.len(), lazer.len(), "{path} {field}");
        for (o, l) in ours.iter().zip(&lazer) {
            assert_eq!((o.0, o.2, o.3), (l.0, l.2, l.3.as_str()), "{path} {field}");
            assert!(
                (o.1 - l.1).abs() < 1e-6,
                "{path} {field}: end {} vs {}",
                o.1,
                l.1
            );
        }
    }
}

#[test]
fn matches_lazer_on_fixtures() {
    let reference: Vec<Value> =
        serde_json::from_str(include_str!("fixtures/lazer-reference.json")).unwrap();
    assert_eq!(reference.len(), 12);
    compare(&reference, |chart| {
        format!("{}/tests/fixtures/{chart}", env!("CARGO_MANIFEST_DIR"))
    });
}

/// Real charts: `generate.py --oracle … --out FILE chart.osu ...`, then set
/// VOSU_LAZER_REFERENCE=FILE. Skipped when unset.
#[test]
fn matches_lazer_on_listed_charts() {
    let Ok(file) = std::env::var("VOSU_LAZER_REFERENCE") else {
        return;
    };
    let reference: Vec<Value> =
        serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    compare(&reference, str::to_owned);
    eprintln!("compared {} charts", reference.len());
}

/// Every system rates a chart with sliders and spinners, the file's checksum
/// is kept, and only the converted lines change.
#[test]
fn every_system_rates_charts_with_sliders_and_spinners() {
    for (chart, keys) in [("sliders-7k", 7), ("mixed-7k-v12", 7), ("spinners-8k", 8)] {
        let path = format!(
            "{}/tests/fixtures/objects/{chart}.osu",
            env!("CARGO_MANIFEST_DIR")
        );
        let bytes = std::fs::read(&path).unwrap();
        let d = calculate(&bytes, Params::new(1.0, None).unwrap()).unwrap();
        assert_eq!(d.checksum, checksum(&bytes), "{chart}");
        assert_eq!(d.keys, keys);
        assert!(d.unsupported.is_none(), "{chart}: {:?}", d.unsupported);
        assert!(d.stars.is_some() && d.quaver.is_some() && d.interlude.is_some());
        assert!(d.patterns.is_some() && d.ln.is_some(), "{chart}");
        assert!(d.ln.as_ref().unwrap().holds > 0, "{chart}");
        if keys == 7 {
            assert!(d.msd.is_some(), "{chart}: {:?}", d.unrated);
        }
        if keys == 8 {
            assert!(d.prism.is_some(), "{chart}");
        }
        let text = String::from_utf8(bytes.clone()).unwrap();
        let converted = String::from_utf8(playable(&bytes).unwrap().into_owned()).unwrap();
        assert_eq!(text.lines().count(), converted.lines().count(), "{chart}");
        assert_eq!(
            text.ends_with("\r\n"),
            converted.ends_with("\r\n"),
            "{chart}"
        );
        let mut objects = false;
        for (before, after) in text.lines().zip(converted.lines()) {
            if before.starts_with('[') {
                objects = before == "[HitObjects]";
            }
            let slider_or_spinner = objects
                && before
                    .split(',')
                    .nth(3)
                    .and_then(|k| k.parse::<i32>().ok())
                    .is_some_and(|k| k & 1 == 0 && k & 10 != 0);
            assert_eq!(before == after, !slider_or_spinner, "{chart}: {before}");
        }
    }
}

/// Under IN every system and the official stars rate the same inverted chart,
/// the checksum stays the file's, and the cache key tells it apart.
#[test]
fn invert_is_rated_by_every_system_and_the_official_stars() {
    use vosu_map_analysis::official::{self, mods};
    let demo = |name: &str| {
        std::fs::read(format!(
            "{}/tests/fixtures/demo/{name}.osu",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    };
    let plain = Params::new(1.0, None).unwrap();
    let inverted = plain.with_mods(mods("IN").unwrap());
    assert_ne!(plain.key("x"), inverted.key("x"));
    for keys in [4, 7] {
        let bytes = demo(&format!("mania-{keys}k"));
        let nm = calculate(&bytes, plain).unwrap();
        let d = calculate(&bytes, inverted).unwrap();
        assert!(d.invert && !nm.invert);
        assert_eq!((d.checksum.as_str(), d.keys), (nm.checksum.as_str(), keys));
        let ln = d.ln.as_ref().unwrap();
        assert_eq!(ln.holds, ln.notes, "{keys}K: every object is a hold");
        // A column's last object starts no hold.
        assert!(d.notes < nm.notes && d.notes >= nm.notes - keys as usize);
        assert!(d.msd.is_some() && d.quaver.is_some() && d.interlude.is_some());
        let official = official::calculate(&bytes, None, "IN", 1.0).unwrap();
        assert_eq!(official["invert"], true);
        assert_eq!(official["objects"].as_u64().unwrap() as usize, d.notes);
        assert!((official["stars"].as_f64().unwrap() - d.stars.unwrap()).abs() < 1e-9);
        assert_ne!(d.stars, nm.stars);
    }
    // A standard map played as mania: rosu-pp converts it, then it is inverted.
    let osu = demo("osu-1");
    let nm = official::calculate(&osu, Some("mania"), "NM", 1.0).unwrap();
    let d = official::calculate(&osu, Some("mania"), "IN", 1.0).unwrap();
    let (before, after) = (
        nm["objects"].as_u64().unwrap(),
        d["objects"].as_u64().unwrap(),
    );
    assert!(d["invert"] == true && after < before && after + 18 >= before);
    assert_ne!(d["stars"], nm["stars"]);
    // Invert is a mania mod: other rulesets are unchanged by it.
    let taiko = official::calculate(&osu, Some("taiko"), "IN", 1.0).unwrap();
    assert_eq!(taiko["invert"], false);
}

/// Timelines end at the chart's last release. Under Invert the last heads of
/// sliders-7k are at 3 s but its holds run to 16.925 s (lazer-reference.json);
/// every system's timeline and its LN releases cover them.
#[test]
fn inverted_timelines_reach_the_last_release() {
    let bytes = std::fs::read(format!(
        "{}/tests/fixtures/objects/sliders-7k.osu",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let inverted = Params::new(1.0, None)
        .unwrap()
        .with_mods(vosu_map_analysis::official::mods("IN").unwrap());
    for system in ["etterna", "ln", "nps"] {
        let t = vosu_map_analysis::analysis::timeline(&bytes, inverted, system, 1.0, 0.5).unwrap();
        let duration = t["duration"].as_f64().unwrap();
        assert!((duration - 16.926).abs() < 1e-3, "{system}: {duration}");
        let last = t["points"].as_array().unwrap().last().unwrap()["time"]
            .as_f64()
            .unwrap();
        assert!(last >= 16.5, "{system}: last point {last}");
    }
    let ln = vosu_map_analysis::analysis::timeline(&bytes, inverted, "ln", 1.0, 0.5).unwrap();
    let late_releases = ln["points"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["time"].as_f64().unwrap() > 3.5)
        .any(|p| p["value"].as_f64().unwrap() > 0.0);
    assert!(late_releases, "releases after the last head");
}

/// Fractional, odd-above-10 and missing CircleSize: the chart is rewritten
/// to lazer's key count and rated with it.
#[test]
fn every_system_uses_lazers_key_count() {
    for (chart, keys) in [
        ("cs-1.111111", 1),
        ("cs-6.5", 6),
        ("cs-7.49", 7),
        ("cs-7.5", 8),
        ("cs-11", 10),
        ("cs-missing", 5),
    ] {
        let path = format!(
            "{}/tests/fixtures/objects/{chart}.osu",
            env!("CARGO_MANIFEST_DIR")
        );
        let bytes = std::fs::read(&path).unwrap();
        let converted = String::from_utf8(playable(&bytes).unwrap().into_owned()).unwrap();
        assert_eq!(
            converted
                .lines()
                .filter(|l| l.starts_with("CircleSize:"))
                .collect::<Vec<_>>(),
            [format!("CircleSize:{keys}")],
            "{chart}"
        );
        let d = calculate(&bytes, Params::new(1.0, None).unwrap()).unwrap();
        assert_eq!(d.keys, keys, "{chart}");
        assert_eq!(d.checksum, checksum(&bytes), "{chart}");
        assert!(d.unsupported.is_none(), "{chart}: {:?}", d.unsupported);
        assert!(
            d.stars.is_some() && d.quaver.is_some() && d.ln.is_some(),
            "{chart}"
        );
        assert_eq!(d.msd.is_some(), (4..=7).contains(&keys), "{chart}");
        assert_eq!(d.interlude.is_some(), (3..=10).contains(&keys), "{chart}");
        assert_eq!(d.patterns.is_some(), (3..=10).contains(&keys), "{chart}");
        assert_eq!(d.prism.is_some(), (6..=8).contains(&keys), "{chart}");
        for system in [
            "etterna",
            "quaver",
            "interlude",
            "osu",
            "prism",
            "ln",
            "nps",
        ] {
            let t = vosu_map_analysis::analysis::timeline(
                &bytes,
                Params::new(1.0, None).unwrap(),
                system,
                4.0,
                1.0,
            );
            let supported = vosu_map_analysis::support(system, keys).is_ok();
            assert_eq!(t.is_ok(), supported, "{chart} {system}: {t:?}");
        }
    }
}
