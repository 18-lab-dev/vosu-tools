//! Key conversion: playability invariants and skillset relations on
//! synthetic charts whose intended pattern is known.
use osu_file::{
    keys,
    map::{self, Options},
};

/// A chart at 120 BPM (500 ms beats). `rows` are (beat, columns, hold beats).
fn chart(keys: u32, rows: &[(f64, &[usize], Option<f64>)]) -> String {
    let mut out = format!(
        "osu file format v14\n\n[General]\nAudioFilename: audio.ogg\nMode: 3\n\n[Metadata]\nVersion:Test\n\n[Difficulty]\nHPDrainRate:5\nCircleSize:{keys}\nOverallDifficulty:8\n\n[Events]\n//Storyboard Sound Samples\n\n[TimingPoints]\n0,500,4,2,1,70,1,0\n\n[HitObjects]\n"
    );
    for (beat, columns, hold) in rows {
        let t = (beat * 500.0).round();
        for c in *columns {
            let x = ((*c as f64 + 0.5) * 512.0 / keys as f64).floor();
            match hold {
                Some(h) => out.push_str(&format!("{x},192,{t},128,0,{}:0:0:0:0:\n", t + h * 500.0)),
                None => out.push_str(&format!("{x},192,{t},1,0,0:0:0:0:\n")),
            }
        }
    }
    out
}

/// One density for every row.
fn flat(o: &mut Options, density: f64) {
    (o.key_density_low, o.key_density_high) = (density, density);
}

fn converted(text: &str, target: u32, f: impl FnOnce(&mut Options)) -> String {
    converted_with_report(text, target, f).0
}

fn converted_with_report(
    text: &str,
    target: u32,
    f: impl FnOnce(&mut Options),
) -> (String, keys::Report) {
    let mut o = Options {
        keys: Some(target),
        seed: 3,
        ..Default::default()
    };
    f(&mut o);
    let (text, report) = keys::convert(text, &o, None).unwrap();
    (text, report.unwrap())
}

/// `(time, column, end)` of every object.
fn objects(text: &str) -> Vec<(f64, usize, f64)> {
    let keys: f64 = map::value(text, "[Difficulty]", "CircleSize")
        .unwrap()
        .parse()
        .unwrap();
    let mut active = false;
    let mut out = Vec::new();
    for l in text.lines() {
        if l.starts_with('[') {
            active = l == "[HitObjects]";
            continue;
        }
        if active && !l.is_empty() {
            let p = map::csv(l);
            let x: f64 = p[0].parse().unwrap();
            let t: f64 = p[2].parse().unwrap();
            let end = if p[3] == "128" {
                p[5].split(':').next().unwrap().parse().unwrap()
            } else {
                t
            };
            let c = (x / 512.0 * keys) as usize;
            assert!((c as f64) < keys);
            out.push((t, c, end));
        }
    }
    out
}

/// Row masks in time order.
fn rows(text: &str) -> Vec<(f64, u32)> {
    let mut out: Vec<(f64, u32)> = Vec::new();
    let mut objects = objects(text);
    objects.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (t, c, _) in objects {
        match out.last_mut() {
            Some(r) if r.0 == t => {
                assert_eq!(r.1 >> c & 1, 0, "two notes in column {c} at {t}");
                r.1 |= 1 << c;
            }
            _ => out.push((t, 1 << c)),
        }
    }
    out
}

fn assert_playable(text: &str) {
    let mut objects = objects(text);
    objects.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.total_cmp(&b.0)));
    for w in objects.windows(2) {
        if w[0].1 == w[1].1 {
            assert!(w[1].0 > w[0].2, "column {} overlaps at {}", w[0].1, w[1].0);
        }
    }
    rows(text);
}

fn shared(a: u32, b: u32) -> u32 {
    (a & b).count_ones()
}

/// 4K jumpstream: 1/4 singles rolling across hands with a jump each beat.
fn jumpstream() -> String {
    let mut rows = Vec::new();
    let pattern: [&[usize]; 8] = [&[0, 2], &[1], &[3], &[0], &[1, 3], &[2], &[0], &[3]];
    for i in 0..128 {
        rows.push((i as f64 / 4.0, pattern[i % 8], None));
    }
    chart(4, &rows)
}

#[test]
fn rows_keep_their_times_and_output_is_playable() {
    let source = jumpstream();
    let times: Vec<f64> = rows(&source).iter().map(|r| r.0).collect();
    for target in [1, 2, 3, 5, 6, 7, 8, 9, 10, 12, 18] {
        let out = converted(&source, target, |_| {});
        assert!(out.contains(&format!("CircleSize:{target}\n")));
        assert!(out.contains("Version:Test (4K→"));
        assert_playable(&out);
        let out_times: Vec<f64> = rows(&out).iter().map(|r| r.0).collect();
        assert_eq!(out_times, times, "{target}K changed the rhythm");
    }
}

#[test]
fn jackless_source_gets_no_fast_jacks_and_jacks_survive() {
    // A jumpstream has no jacks; a chordjack repeats part of each chord.
    let js = jumpstream();
    for target in [5, 6, 7, 8, 10] {
        let out = rows(&converted(&js, target, |_| {}));
        for w in out.windows(2) {
            assert_eq!(shared(w[0].1, w[1].1), 0, "{target}K jack at {}", w[1].0);
        }
    }
    let shapes: [&[usize]; 4] = [&[0, 1, 2], &[1, 3], &[0, 1, 3], &[1, 2]];
    let cj = chart(
        4,
        &(0..64)
            .map(|i| (i as f64 / 2.0, shapes[i % 4], None))
            .collect::<Vec<_>>(),
    );
    for target in [6, 7, 10] {
        let out = rows(&converted(&cj, target, |_| {}));
        for w in out.windows(2) {
            assert!(
                shared(w[0].1, w[1].1) >= 1,
                "{target}K lost the jack at {}",
                w[1].0
            );
        }
    }
}

#[test]
fn trills_stay_trills() {
    // A single-note trill (two jump trills are dense chordstream pairs, which
    // rescale their chords; see below).
    let source = chart(
        4,
        &(0..64)
            .map(|i| {
                (
                    i as f64 / 4.0,
                    if i % 2 == 0 { &[0usize][..] } else { &[2][..] },
                    None,
                )
            })
            .collect::<Vec<_>>(),
    );
    for target in [5, 7, 8] {
        let out = rows(&converted(&source, target, |o| flat(o, 0.0)));
        for w in out.windows(3) {
            assert_eq!(shared(w[1].1, w[2].1), 0, "{target}K");
            assert_eq!(w[0].1, w[2].1, "{target}K trill broke at {}", w[2].0);
        }
    }
}

/// 4K handstream: a hand and a single alternating at ¼, covering all four
/// columns every half beat (with the minijack from each single into the next
/// hand that 4K handstream cannot avoid).
fn handstream(measures: usize) -> String {
    let shapes: [&[usize]; 4] = [&[0, 1, 2], &[3], &[0, 1, 3], &[2]];
    chart(
        4,
        &(0..measures * 16)
            .map(|i| (i as f64 / 4.0, shapes[i % 4], None))
            .collect::<Vec<_>>(),
    )
}

#[test]
fn dense_chordstream_fills_the_target_like_the_source() {
    // Each ½-beat pair covers 4 of 4 columns. A 7K pair covers that union
    // scaled like a chord, 4 × (7/4)^density: 4 at density 0, 5 at 0.5, all
    // 7 at 1. It splits as one, two or three notes against the rest, the
    // same split through a measure, with no jack inside a pair.
    for (density, total) in [(0.0, 4), (0.5, 5), (1.0, 7)] {
        for seed in 0..6 {
            let out = rows(&converted(&handstream(8), 7, |o| {
                flat(o, density);
                (o.seed, o.key_variety) = (seed, 1.0)
            }));
            assert_eq!(out.len(), 128);
            let mut splits = std::collections::BTreeSet::new();
            for (p, pair) in out.chunks(2).enumerate() {
                let (a, b) = (pair[0].1.count_ones(), pair[1].1.count_ones());
                assert_eq!(shared(pair[0].1, pair[1].1), 0, "jack at {}", pair[1].0);
                assert_eq!(a + b, total, "density {density}: pair at {}", pair[0].0);
                assert!(a >= b, "the source's hand stays the bigger row");
                splits.insert((p / 8, b));
            }
            // One split (1, 2 or 3 notes) per measure.
            let per_measure: std::collections::BTreeMap<usize, usize> =
                splits
                    .iter()
                    .fold(Default::default(), |mut m, (measure, _)| {
                        *m.entry(*measure).or_default() += 1;
                        m
                    });
            assert!(per_measure.values().all(|n| *n == 1), "{splits:?}");
            assert!(splits.iter().all(|(_, b)| (1..=3).contains(b)));
        }
    }
    // With a density range, accented pairs (on the beat) get the high end and
    // the rest less.
    let out = rows(&converted(&handstream(8), 7, |o| {
        (o.key_density_low, o.key_density_high) = (0.0, 1.0)
    }));
    let totals = |on: bool| -> Vec<u32> {
        out.chunks(2)
            .filter(|p| (p[0].0 % 500.0 == 0.0) == on)
            .map(|p| p[0].1.count_ones() + p[1].1.count_ones())
            .collect()
    };
    let mean = |v: Vec<u32>| f64::from(v.iter().sum::<u32>()) / v.len() as f64;
    let (on, off) = (mean(totals(true)), mean(totals(false)));
    assert!(
        on > off && (4.0..=7.0).contains(&off) && on <= 7.0,
        "{on} {off}"
    );
    // Different seeds pick different splits somewhere.
    let small = |seed| -> Vec<u32> {
        rows(&converted(&handstream(8), 7, |o| {
            (o.seed, o.key_variety) = (seed, 1.0)
        }))
        .iter()
        .skip(1)
        .step_by(2)
        .map(|r| r.1.count_ones())
        .collect()
    };
    assert!((1..8).any(|seed| small(seed) != small(0)));
}

#[test]
fn density_and_jack_bias_trade_chords_for_jacks() {
    // A single-note stream: no dense pairs, so density alone sets chord sizes.
    let stream = chart(
        4,
        &(0..256)
            .map(|i| (i as f64 / 4.0, &[[0usize], [2], [1], [3]][i % 4][..], None))
            .collect::<Vec<_>>(),
    );
    let notes = |t: &str| objects(t).len() as f64;
    let source = notes(&stream);
    assert_eq!(notes(&converted(&stream, 8, |o| flat(o, 0.0))), source);
    let doubled = notes(&converted(&stream, 8, |o| flat(o, 1.0))) / source;
    assert!((1.9..=2.0).contains(&doubled), "{doubled}");
    // 7K rows of three and two cannot follow each other in 4K without
    // repeating columns: jacks 0 drops notes instead, jacks 1 keeps them as
    // jacks. (Pairs cover 5 of 7 columns, too few to be a dense pair, and
    // never repeat two rows back, so they are no jumptrill either.)
    let shapes: [&[usize]; 4] = [&[0, 2, 4], &[1, 3], &[2, 4, 6], &[3, 5]];
    let dense = chart(
        7,
        &(0..64)
            .map(|i| (i as f64 / 4.0, shapes[i % 4], None))
            .collect::<Vec<_>>(),
    );
    let lean = converted(&dense, 4, |o| {
        flat(o, 0.0);
        o.key_jacks = 0.0
    });
    for w in rows(&lean).windows(2) {
        assert_eq!(shared(w[0].1, w[1].1), 0);
    }
    let jacky = converted(&dense, 4, |o| {
        flat(o, 0.0);
        o.key_jacks = 1.0
    });
    assert!(notes(&jacky) > notes(&lean));
    assert_playable(&jacky);
}

#[test]
fn running_holds_end_early_for_notes_that_need_their_column() {
    // Four 8-beat holds fill 4K; the taps beside them in 7K still need a
    // column, so one hold ends a release gap (⅛ beat) before the first tap,
    // whose column the second tap can then reuse.
    let source = chart(
        7,
        &[
            (0.0, &[0, 1, 2, 3], Some(8.0)),
            (2.0, &[5], None),
            (4.0, &[6], None),
        ],
    );
    let o = Options {
        keys: Some(4),
        key_density_low: 0.0,
        key_density_high: 0.0,
        ..Default::default()
    };
    let (out, report) = keys::convert(&source, &o, None).unwrap();
    let report = report.unwrap();
    assert_playable(&out);
    assert_eq!(report.dropped_rows, 0);
    let times: Vec<f64> = rows(&out).iter().map(|r| r.0).collect();
    assert_eq!(times, vec![0.0, 1000.0, 2000.0]);
    let mut ends: Vec<f64> = objects(&out)
        .iter()
        .filter(|o| o.2 > o.0)
        .map(|o| o.2)
        .collect();
    ends.sort_by(f64::total_cmp);
    assert_eq!(ends, vec![938.0, 4000.0, 4000.0, 4000.0]);
    assert_eq!(report.cut_holds, 1);
}

#[test]
fn added_chord_notes_land_on_the_beat() {
    // A 1/4 single-note stream gains about half a note per beat in 7K.
    let source = chart(
        4,
        &(0..256)
            .map(|i| (i as f64 / 4.0, &[[0usize], [2], [1], [3]][i % 4][..], None))
            .collect::<Vec<_>>(),
    );
    let out = rows(&converted(&source, 7, |o| flat(o, 0.25)));
    let chords: Vec<f64> = out
        .iter()
        .filter(|r| r.1.count_ones() > 1)
        .map(|r| r.0)
        .collect();
    assert!(!chords.is_empty());
    assert!(chords.iter().all(|t| t % 500.0 == 0.0), "{chords:?}");
}

#[test]
fn seeds_vary_lanes_deterministically() {
    let js = jumpstream();
    let a = converted(&js, 7, |o| o.seed = 1);
    assert_eq!(a, converted(&js, 7, |o| o.seed = 1));
    assert_ne!(a, converted(&js, 7, |o| o.seed = 2));
}

#[test]
fn repeated_measures_repeat_their_lanes() {
    // Two-beat measures (meter 2) of an irregular motif, repeated.
    let motif: [(f64, &[usize]); 5] = [
        (0.0, &[0, 3]),
        (0.5, &[1]),
        (0.75, &[2]),
        (1.0, &[0, 1]),
        (1.5, &[3]),
    ];
    let mut rows_in = Vec::new();
    for m in 0..8 {
        for (b, c) in motif {
            rows_in.push((m as f64 * 2.0 + b, c, None));
        }
    }
    let source = chart(4, &rows_in).replace("0,500,4,2", "0,500,2,2");
    let out = rows(&converted(&source, 7, |_| {}));
    let first: Vec<u32> = out[..5].iter().map(|r| r.1).collect();
    for m in 1..8 {
        let later: Vec<u32> = out[m * 5..m * 5 + 5].iter().map(|r| r.1).collect();
        assert_eq!(later, first, "measure {m}");
    }
}

#[test]
fn holds_keep_their_ends_and_hitsounds_are_not_duplicated() {
    let source = chart(
        4,
        &[
            (0.0, &[0, 3], Some(1.0)),
            (2.0, &[1, 2], None),
            (2.5, &[0, 3], None),
        ],
    )
    .replace("64,192,0,128,0,500", "64,192,0,128,4,500");
    let out = converted(&source, 8, |o| flat(o, 1.0));
    assert_playable(&out);
    let holds: Vec<(f64, usize, f64)> = objects(&out).into_iter().filter(|o| o.2 > o.0).collect();
    assert_eq!(holds.len(), 4);
    assert!(holds.iter().all(|h| h.2 == 500.0));
    let finishes = out
        .lines()
        .filter(|l| l.split(',').nth(4) == Some("4"))
        .count();
    assert_eq!(finishes, 1, "{out}");
}

#[test]
fn removed_notes_keep_their_sounds() {
    // A 4-note chord with a finish and a keysound shrinks to one note in 1K.
    let source = chart(4, &[(0.0, &[0, 1, 2, 3], None)])
        .replace("64,192,0,1,0,0:0:0:0:", "64,192,0,1,0,0:0:0:80:kick.wav")
        .replace("448,192,0,1,0,0:0:0:0:", "448,192,0,1,4,0:0:0:0:");
    let (out, report) = keys::convert(
        &source,
        &Options {
            keys: Some(1),
            ..Default::default()
        },
        None,
    )
    .unwrap();
    let report = report.unwrap();
    assert_eq!((report.notes, report.lost_hitsounds), (1, 0));
    let kept: Vec<&str> = out
        .lines()
        .filter(|l| l.starts_with("256,192,0,"))
        .collect();
    assert_eq!(kept.len(), 1);
    // The kept note carries either the keysound or the finish; whichever was
    // removed is still heard.
    if kept[0].contains("kick.wav") {
        assert!(kept[0].split(',').nth(4) == Some("4"));
    } else {
        assert!(out.contains("Sample,0,0,\"kick.wav\",80"));
    }
}

#[test]
fn conversion_runs_before_other_transforms_and_names_the_copy() {
    let js = jumpstream();
    let o = Options {
        keys: Some(7),
        mods: vec!["MR".into()],
        seed: 5,
        ..Default::default()
    };
    let out = map::transform(&js, &o, "out.ogg", None).unwrap().text;
    assert_playable(&out);
    assert_eq!(
        map::value(&out, "[Metadata]", "Version").unwrap(),
        "Test (4K→7K) +MR"
    );
    assert!(
        map::value(&out, "[Metadata]", "Tags")
            .unwrap()
            .ends_with(" vosu:mods=MR vosu:seed=5 vosu:keys=7 vosu:density=0-0.5 vosu:jacks=0.5 vosu:variety=0.5 vosu:audio=on")
    );
    let plain = converted(&js, 7, |o| o.seed = 5);
    let mirrored: Vec<u32> = rows(&out)
        .iter()
        .map(|r| r.1.reverse_bits() >> 25)
        .collect();
    assert_eq!(
        mirrored,
        rows(&plain).iter().map(|r| r.1).collect::<Vec<_>>()
    );
}

#[test]
fn invalid_requests_are_rejected() {
    let js = jumpstream();
    let check = |o: Options, text: &str| map::transform(text, &o, "out.ogg", None).is_err();
    let keys = |k| Options {
        keys: Some(k),
        ..Default::default()
    };
    assert!(check(keys(11), &js));
    assert!(check(keys(0), &js));
    assert!(check(
        Options {
            cs: Some(7.0),
            ..keys(7)
        },
        &js
    ));
    assert!(check(
        Options {
            key_density_low: 2.0,
            key_density_high: 2.0,
            ..keys(7)
        },
        &js
    ));
    assert!(check(
        Options {
            key_max_chord: Some(8),
            ..keys(7)
        },
        &js
    ));
    assert!(check(keys(7), &js.replace("Mode: 3", "Mode: 0")));
    let slider = js.replace(
        "[HitObjects]\n",
        "[HitObjects]\n64,192,0,2,0,L|64:100,1,70\n",
    );
    assert!(check(keys(7), &slider));
    assert!(check(
        Options {
            key_scratch: true,
            ..keys(7)
        },
        &js
    ));
    assert!(check(
        Options {
            key_scratch: true,
            ..Default::default()
        },
        &js
    ));
}

#[test]
fn seven_plus_one_puts_accents_on_a_left_scratch() {
    let source = handstream(8);
    // Density 1 so the keys fill like the source's (see the end).
    let o = Options {
        keys: Some(8),
        key_scratch: true,
        seed: 2,
        key_density_low: 1.0,
        key_density_high: 1.0,
        ..Default::default()
    };
    let out = map::transform(&source, &o, "out.ogg", None).unwrap().text;
    assert_playable(&out);
    assert!(out.contains("SpecialStyle: 1"), "N+1 maps are marked");
    assert!(out.contains("CircleSize:8"));
    assert!(
        map::value(&out, "[Metadata]", "Version")
            .unwrap()
            .contains("(4K→7K+1)")
    );
    let placed = objects(&out);
    let scratch: Vec<f64> = placed.iter().filter(|o| o.1 == 0).map(|o| o.0).collect();
    let share = scratch.len() as f64 / placed.len() as f64;
    assert!((0.04..=0.12).contains(&share), "{share}");
    // On accents (beats here), at least a beat apart.
    assert!(scratch.iter().all(|t| t % 500.0 == 0.0), "{scratch:?}");
    assert!(scratch.windows(2).all(|w| w[1] - w[0] >= 499.0));
    // The keys stay a 7K chordstream: dense pairs of 6–7 on columns 1–7.
    for pair in rows(&out).chunks(2) {
        let keys = (pair[0].1 & !1).count_ones() + (pair[1].1 & !1).count_ones();
        assert!((6..=7).contains(&keys), "{pair:?}");
    }
    // Mirror is the P2 side: the scratch moves to the right.
    let mirrored = map::transform(
        &source,
        &Options {
            mods: vec!["MR".into()],
            ..o.clone()
        },
        "out.ogg",
        None,
    )
    .unwrap()
    .text;
    let right: Vec<f64> = objects(&mirrored)
        .iter()
        .filter(|o| o.1 == 7)
        .map(|o| o.0)
        .collect();
    assert_eq!(right, scratch);
    // The source had no SpecialStyle line and gained one above; native 8K
    // is not N+1.
    let native = map::transform(
        &source,
        &Options {
            key_scratch: false,
            ..o
        },
        "out.ogg",
        None,
    )
    .unwrap()
    .text;
    assert!(!native.contains("SpecialStyle: 1"));
}

/// Column of a single-note row.
fn single(mask: u32) -> Option<i64> {
    (mask.count_ones() == 1).then(|| i64::from(mask.trailing_zeros()))
}

#[test]
fn stairs_keep_their_single_steps_and_direction() {
    // A bouncing 4K stair 1234321… at ¼, then a jumpstream measure so the
    // stair has to be found among other patterns.
    let cycle = [0usize, 1, 2, 3, 2, 1];
    let mut source: Vec<(f64, &[usize], Option<f64>)> = Vec::new();
    for i in 0..96 {
        source.push((i as f64 / 4.0, std::slice::from_ref(&cycle[i % 6]), None));
    }
    let text = chart(4, &source);
    for target in [5, 7, 8, 10] {
        for (density, seed) in [(0.25, 1), (1.0, 4)] {
            let out = rows(&converted(&text, target, |o| {
                flat(o, density);
                o.seed = seed
            }));
            assert_eq!(out.len(), 96);
            for (i, w) in out.windows(2).enumerate() {
                let (a, b) = (
                    single(w[0].1).unwrap(),
                    single(w[1].1).expect("no chord added"),
                );
                let want = cycle[(i + 1) % 6] as i64 - cycle[i % 6] as i64;
                assert_eq!(
                    b - a,
                    want,
                    "{target}K density {density}: step at {}",
                    w[1].0
                );
            }
        }
    }
}

#[test]
fn jumptrills_alternate_two_fixed_chords() {
    // [12][34] at ¼ in 4K.
    let text = chart(
        4,
        &(0..64)
            .map(|i| {
                (
                    i as f64 / 4.0,
                    if i % 2 == 0 {
                        &[0usize, 1][..]
                    } else {
                        &[2, 3][..]
                    },
                    None,
                )
            })
            .collect::<Vec<_>>(),
    );
    let cases = [6, 7, 8].map(|t| (t, 1.0)).into_iter().chain([(7, 0.0)]);
    for (target, density) in cases {
        for seed in 0..4 {
            let out = rows(&converted(&text, target, |o| {
                flat(o, density);
                (o.seed, o.key_variety) = (seed, 1.0)
            }));
            let (a, b) = (out[0].1, out[1].1);
            assert_eq!(a & b, 0);
            // Together they cover the keyboard as [12][34] covers 4K at
            // density 1, and keep [12][34]'s four notes at density 0.
            let union = if density == 1.0 { target } else { 4 };
            assert_eq!((a | b).count_ones(), union, "{target}K density {density}");
            for (i, r) in out.iter().enumerate() {
                assert_eq!(
                    r.1,
                    if i % 2 == 0 { a } else { b },
                    "{target}K seed {seed} at {}",
                    r.0
                );
            }
        }
    }
}

#[test]
fn rolls_keep_their_direction_in_fewer_keys() {
    // A 7K roll 1-3-5-7 / 7-5-3-1 at ¼: in 4K each run of four still moves
    // the same way (in 4K necessarily one column per note), whatever the
    // seed and variety.
    let up = [0usize, 2, 4, 6];
    let down = [6usize, 4, 2, 0];
    let mut source: Vec<(f64, &[usize], Option<f64>)> = Vec::new();
    for i in 0..64 {
        let run = if (i / 4) % 2 == 0 { &up } else { &down };
        source.push((i as f64 / 4.0, std::slice::from_ref(&run[i % 4]), None));
    }
    // Runs meet without a gap, so each run's first note follows the last
    // note of the run before (7→7 is a jack the source has).
    for target in [4, 5, 6] {
        for seed in 0..8 {
            let out = rows(&converted(&chart(7, &source), target, |o| {
                (o.seed, o.key_variety) = (seed, 1.0)
            }));
            for (r, run) in out.chunks(4).enumerate() {
                let dir = if r % 2 == 0 { 1 } else { -1 };
                for w in run.windows(2) {
                    let (a, b) = (single(w[0].1).unwrap(), single(w[1].1).unwrap());
                    assert_eq!(
                        (b - a).signum(),
                        dir,
                        "{target}K seed {seed} run {r} at {}",
                        w[1].0
                    );
                    if target == 4 {
                        assert_eq!(b - a, dir, "4K has room for one column per note only");
                    }
                }
            }
        }
    }
}

#[test]
fn rolls_wider_than_the_target_are_quantized_to_fit() {
    // A bouncing 7K stair 1234567654321… at 1/8 beat: in 4K every second
    // note of each run stays, giving the 1/4 roll 1234321… with one-column
    // steps (beats are 500 ms, so 1/4 is 125 ms).
    let cycle = [0usize, 1, 2, 3, 4, 5, 6, 5, 4, 3, 2, 1];
    let source: Vec<(f64, &[usize], Option<f64>)> = (0..97)
        .map(|i| (i as f64 / 8.0, std::slice::from_ref(&cycle[i % 12]), None))
        .collect();
    for seed in 0..4 {
        let (text, report) = converted_with_report(&chart(7, &source), 4, |o| o.seed = seed);
        let out = rows(&text);
        let times: Vec<f64> = out.iter().map(|r| r.0).collect();
        assert_eq!(times, (0..49).map(|i| i as f64 * 125.0).collect::<Vec<_>>());
        assert_eq!(report.thinned_notes, 48);
        let want = [0i64, 1, 2, 3, 2, 1];
        for (i, r) in out.iter().enumerate() {
            assert_eq!(single(r.1), Some(want[i % 6]), "seed {seed} at {}", r.0);
        }
    }
}

#[test]
fn jumptrills_stay_jumptrills_in_fewer_keys() {
    // [1234][567] in 7K: 4K alternates two chords covering all four columns.
    let text = chart(
        7,
        &(0..64)
            .map(|i| {
                (
                    i as f64 / 4.0,
                    if i % 2 == 0 {
                        &[0usize, 1, 2, 3][..]
                    } else {
                        &[4, 5, 6][..]
                    },
                    None,
                )
            })
            .collect::<Vec<_>>(),
    );
    for target in [4, 5, 6] {
        for seed in 0..4 {
            let out = rows(&converted(&text, target, |o| {
                flat(o, 1.0);
                (o.seed, o.key_variety) = (seed, 1.0)
            }));
            let (a, b) = (out[0].1, out[1].1);
            assert_eq!((a & b, (a | b).count_ones()), (0, target), "{target}K");
            for (i, r) in out.iter().enumerate() {
                assert_eq!(
                    r.1,
                    if i % 2 == 0 { a } else { b },
                    "{target}K seed {seed} at {}",
                    r.0
                );
            }
        }
    }
}

#[test]
fn rolls_wider_than_the_target_become_full_width_evenly_spaced_rolls() {
    // Bouncing stairs of 5, 8 and 10 keys at ¼ beat (125 ms): every run of
    // the bounce becomes a 4K roll over all four columns, its four notes
    // spread evenly between the source's turning notes, whatever snap that
    // gives (⅓ beat from 5K, 7/12 from 8K, ¾ from 10K).
    for source_keys in [5usize, 8, 10] {
        let cycle: Vec<usize> = (0..source_keys).chain((1..source_keys - 1).rev()).collect();
        let runs = 6;
        let notes = runs * (source_keys - 1) + 1;
        let source: Vec<(f64, &[usize], Option<f64>)> = (0..notes)
            .map(|i| {
                (
                    i as f64 / 4.0,
                    std::slice::from_ref(&cycle[i % cycle.len()]),
                    None,
                )
            })
            .collect();
        let span = (source_keys - 1) as f64 * 125.0;
        for seed in 0..6 {
            let (text, report) =
                converted_with_report(&chart(source_keys as u32, &source), 4, |o| {
                    (o.seed, o.key_variety) = (seed, 1.0)
                });
            let out = rows(&text);
            assert_eq!(out.len(), runs * 3 + 1, "{source_keys}K seed {seed}");
            assert_eq!(report.thinned_notes, notes - out.len());
            for (i, r) in out.iter().enumerate() {
                let want = (i / 3) as f64 * span + span * (i % 3) as f64 / 3.0;
                assert!(
                    (r.0 - want).abs() <= 1.0,
                    "{source_keys}K seed {seed}: {} vs {want}",
                    r.0
                );
            }
            for (i, w) in out.windows(2).enumerate() {
                let (a, b) = (single(w[0].1).unwrap(), single(w[1].1).unwrap());
                let dir = if (i / 3) % 2 == 0 { 1 } else { -1 };
                assert_eq!(b - a, dir, "{source_keys}K seed {seed} at {}", w[1].0);
            }
        }
    }
}

#[test]
fn moved_roll_notes_keep_their_holds_unless_the_move_reaches_the_end() {
    // A 5K roll at ¼ into 4K: notes 2 and 4 move to ⅓ and ⅔ of it (167 and
    // 333 ms). Note 2 is a hold ending at 150 ms, which a head at 167 would
    // pass, so it becomes a tap; note 4's hold (to 1000 ms) keeps its end.
    let source: Vec<(f64, &[usize], Option<f64>)> = vec![
        (0.0, &[0], None),
        (0.25, &[1], Some(0.05)),
        (0.5, &[2], None),
        (0.75, &[3], Some(1.25)),
        (1.0, &[4], None),
    ];
    let out = objects(&converted(&chart(5, &source), 4, |_| {}));
    let shape: Vec<(f64, f64)> = out.iter().map(|o| (o.0, o.2)).collect();
    assert_eq!(
        shape,
        // `objects` gives a tap its own start as its end.
        vec![(0.0, 0.0), (167.0, 167.0), (333.0, 1000.0), (500.0, 500.0)]
    );
}

#[test]
fn a_roll_that_cannot_be_placed_full_width_is_shortened_instead_of_scrambled() {
    // From a 7K chart at 250 BPM (240 ms beats, 45 ms jack floor): a stair
    // 1234567 at 15 ms, a chord [1 7], then the stair 234567. In 4K the
    // second stair's full-width roll would put a note 40 ms after the
    // chord's note in that column for some lane choices; the conversion then
    // plans it with fewer notes rather than letting the beam scramble it.
    // (Jacks 1 lowers the jack limit to 60 ms, so the roll is not simply
    // thinned away by it at 15 ms a note.)
    let ms = |t: f64| t / 500.0;
    let mut source: Vec<(f64, &[usize], Option<f64>)> = Vec::new();
    let cols = [[0usize], [1], [2], [3], [4], [5], [6]];
    for (i, c) in cols.iter().enumerate().take(6) {
        source.push((ms(15.0 * i as f64), c, None));
    }
    source.push((ms(90.0), &[0, 6], None));
    for (i, c) in cols.iter().enumerate().skip(1) {
        source.push((ms(90.0 + 15.0 * i as f64), c, None));
    }
    source.push((ms(240.0), &[3], None));
    let text = chart(7, &source).replace("0,500,4,2,1,70,1,0", "0,240,4,2,1,70,1,0");
    for seed in 0..16 {
        let out = rows(&converted(&text, 4, |o| {
            (o.seed, o.key_variety, o.key_jacks) = (seed, 1.0, 1.0)
        }));
        let roll: Vec<i64> = out
            .iter()
            .filter(|r| (100.0..=181.0).contains(&r.0))
            .map(|r| single(r.1).expect("roll notes stay single"))
            .collect();
        assert!(roll.len() >= 2, "seed {seed}: {roll:?}");
        assert!(
            roll.windows(2).all(|w| w[1] - w[0] == 1),
            "seed {seed}: {roll:?}"
        );
    }
}

#[test]
fn a_fast_stream_in_fewer_keys_gives_up_notes_rather_than_turning_into_vibro() {
    // A 7K stream of 2-note chords every 75 ms (¼ at 200 BPM, 300 ms beats)
    // whose columns come back after at least 225 ms. In 4K, two notes a row
    // would hit some column every 150 ms (jumptrill-speed jacks); the
    // converter keeps every column at least the 180 ms jack limit apart
    // instead, so most rows keep one note, and no row is lost.
    let cycle: [&[usize]; 7] = [
        &[0, 3],
        &[1, 4],
        &[2, 5],
        &[3, 6],
        &[0, 4],
        &[1, 5],
        &[2, 6],
    ];
    let source: Vec<(f64, &[usize], Option<f64>)> = (0..140)
        .map(|i| (i as f64 * 75.0 / 500.0, cycle[i % 7], None))
        .collect();
    for seed in 0..4 {
        let out = rows(&converted(&chart(7, &source), 4, |o| {
            flat(o, 0.0);
            (o.seed, o.key_variety) = (seed, 1.0)
        }));
        assert_eq!(out.len(), 140, "seed {seed}");
        let mut last = [f64::NEG_INFINITY; 4];
        for r in &out {
            for (c, l) in last.iter_mut().enumerate() {
                if r.1 >> c & 1 == 1 {
                    assert!(
                        r.0 - *l >= 180.0,
                        "seed {seed}: column {c} again at {}",
                        r.0
                    );
                    *l = r.0;
                }
            }
        }
    }
}

#[test]
fn notes_added_to_chords_avoid_brackets_the_source_does_not_have() {
    // A 4K single-note stream doubled into 8K at density 1: every row gets a
    // second note. Brackets (`[13]`, one empty column between) are the most
    // common 2-note shape in the 7K/8K priors, but nothing in the source asks
    // for them.
    let cycle = [0usize, 2, 1, 3];
    let source: Vec<(f64, &[usize], Option<f64>)> = (0..128)
        .map(|i| (i as f64 / 2.0, std::slice::from_ref(&cycle[i % 4]), None))
        .collect();
    for seed in 0..4 {
        let out = rows(&converted(&chart(4, &source), 8, |o| {
            flat(o, 1.0);
            (o.seed, o.key_variety) = (seed, 1.0)
        }));
        let chords: Vec<u32> = out
            .iter()
            .map(|r| r.1)
            .filter(|m| m.count_ones() >= 2)
            .collect();
        let brackets = chords
            .iter()
            .filter(|m| *m & (*m >> 2) & !(*m >> 1) != 0)
            .count();
        assert!(chords.len() > 100, "seed {seed}: {}", chords.len());
        assert!(
            brackets * 10 <= chords.len(),
            "seed {seed}: {brackets} of {}",
            chords.len()
        );
    }
}

#[test]
fn negative_jacks_turn_chordjack_into_chordstream_at_the_same_density() {
    // 4K chordjack at ¼ (125 ms): every row shares a column with the one
    // before. Into 7K at density 0 the chord sizes stay; at Jacks 0.5 the
    // jacks stay too, at −1 consecutive rows share no column.
    let shapes: [&[usize]; 4] = [&[0, 1, 3], &[1, 3], &[1, 2], &[0, 2, 3]];
    let source = chart(
        4,
        &(0..128)
            .map(|i| (i as f64 / 4.0, shapes[i % 4], None))
            .collect::<Vec<_>>(),
    );
    let shared_rows = |out: &[(f64, u32)]| out.windows(2).filter(|w| w[0].1 & w[1].1 != 0).count();
    for seed in 0..4 {
        let run = |jacks: f64| {
            rows(&converted(&source, 7, |o| {
                flat(o, 0.0);
                (o.seed, o.key_jacks) = (seed, jacks)
            }))
        };
        let (kept, steered) = (run(0.5), run(-1.0));
        assert!(
            shared_rows(&kept) >= 100,
            "seed {seed}: {}",
            shared_rows(&kept)
        );
        assert!(
            shared_rows(&steered) == 0,
            "seed {seed}: {}",
            shared_rows(&steered)
        );
        // Same rows, same chord sizes: only the lanes changed.
        let sizes = |out: &[(f64, u32)]| out.iter().map(|r| r.1.count_ones()).collect::<Vec<_>>();
        assert_eq!(sizes(&steered), sizes(&kept), "seed {seed}");
        // Halfway, about half the measures keep their jacks; a measure is
        // released whole or not at all.
        let half = run(-0.5);
        let per_measure: Vec<usize> = half.chunks(16).map(shared_rows).collect();
        let released = per_measure.iter().filter(|n| **n <= 1).count();
        assert!((2..=6).contains(&released), "seed {seed}: {per_measure:?}");
        assert!(
            per_measure.iter().all(|n| *n <= 1 || *n >= 12),
            "seed {seed}: {per_measure:?}"
        );
        assert_playable(&converted(&source, 7, |o| {
            (o.seed, o.key_jacks) = (seed, -1.0)
        }));
    }
}
