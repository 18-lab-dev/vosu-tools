use crate::schema;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

type Md5 = [u8; 16];
type Hash = [u8; 32];
fn hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    if text.len() != N * 2 {
        return None;
    }
    let mut out = [0; N];
    for (byte, pair) in out.iter_mut().zip(text.as_bytes().chunks_exact(2)) {
        let digit = |v: u8| match v {
            b'0'..=b'9' => Some(v - b'0'),
            b'a'..=b'f' => Some(v - b'a' + 10),
            b'A'..=b'F' => Some(v - b'A' + 10),
            _ => None,
        };
        *byte = digit(pair[0])? * 16 + digit(pair[1])?;
    }
    Some(out)
}
fn hex_text(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    text
}
fn text<'a>(v: &'a Value, field: &str) -> Option<&'a str> {
    v[field].as_str()
}
fn key(v: &Value) -> Cow<'_, str> {
    v.as_str()
        .map(Cow::Borrowed)
        .unwrap_or_else(|| Cow::Owned(v.to_string()))
}
fn positive(v: &Value) -> Option<i64> {
    v.as_i64().filter(|n| *n > 0)
}
fn deleted(v: &Value) -> bool {
    v["DeletePending"].as_bool() == Some(true)
}
fn store_path(base: &Path, hash: &str) -> PathBuf {
    let mut path = PathBuf::with_capacity(base.as_os_str().len() + 77);
    path.push(base);
    path.push("files");
    path.push(&hash[..1]);
    path.push(&hash[..2]);
    path.push(hash);
    path
}
#[derive(Default)]
struct Strings(HashSet<Arc<str>>);
impl Strings {
    fn intern(&mut self, s: &str) -> Arc<str> {
        if let Some(existing) = self.0.get(s) {
            return existing.clone();
        }
        let value: Arc<str> = Arc::from(s);
        self.0.insert(value.clone());
        value
    }
    fn field(&mut self, row: &Value, field: &str) -> Option<Arc<str>> {
        text(row, field).map(|s| self.intern(s))
    }
}
#[derive(Clone, Debug, Serialize)]
pub struct LibraryFile {
    pub name: String,
    pub hash: String,
    pub path: PathBuf,
}
struct StoredFile {
    name: Arc<str>,
    hash: Hash,
}
impl StoredFile {
    fn describe(&self, base: &Path) -> LibraryFile {
        let hash = hex_text(&self.hash);
        let path = store_path(base, &hash);
        LibraryFile {
            name: self.name.to_string(),
            hash,
            path,
        }
    }
    fn response(&self, base: &Path) -> Value {
        let hash = hex_text(&self.hash);
        let path = store_path(base, &hash)
            .into_os_string()
            .into_string()
            .expect("lazer file paths must be UTF-8 for JSON");
        Value::Object(
            [
                ("name".into(), Value::String(self.name.to_string())),
                ("hash".into(), Value::String(hash)),
                ("path".into(), Value::String(path)),
            ]
            .into_iter()
            .collect(),
        )
    }
}
fn files(row: &Value, strings: &mut Strings) -> Box<[StoredFile]> {
    row["Files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| {
            Some(StoredFile {
                name: strings.intern(text(f, "Filename").unwrap_or_default()),
                hash: hex(text(f, "File")?)?,
            })
        })
        .collect()
}
struct BeatmapSet {
    online_id: Option<i64>,
    files: Box<[StoredFile]>,
}
struct Metadata {
    artist: Option<Arc<str>>,
    title: Option<Arc<str>>,
    creator: Option<Arc<str>>,
    audio: Option<Arc<str>>,
    background: Option<Arc<str>>,
}
#[derive(Clone, Copy)]
enum Ruleset {
    Osu,
    Taiko,
    Fruits,
    Mania,
}
impl Ruleset {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "osu" => Self::Osu,
            "taiko" => Self::Taiko,
            "fruits" => Self::Fruits,
            "mania" => Self::Mania,
            _ => return None,
        })
    }
    fn name(self) -> &'static str {
        match self {
            Self::Osu => "osu",
            Self::Taiko => "taiko",
            Self::Fruits => "fruits",
            Self::Mania => "mania",
        }
    }
}
struct Beatmap {
    online_id: Option<i64>,
    set: usize,
    metadata: Option<usize>,
    ruleset: Ruleset,
    difficulty: Option<Arc<str>>,
    hash: Hash,
}
struct Skin {
    name: Option<Arc<str>>,
    creator: Option<Arc<str>>,
    /// lazer's skin hash (SHA-256 of its .ini/.json files): names the folder
    /// "Edit externally" mounts.
    hash: Option<Arc<str>>,
    content_hash: String,
    files: Box<[StoredFile]>,
}

/// All filenames and file bytes, unlike lazer's ini/json-only skin hash.
fn content_hash(files: &[StoredFile]) -> String {
    use sha2::{Digest, Sha256};
    let mut ordered: Vec<_> = files.iter().collect();
    ordered.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    let mut hash = Sha256::new();
    for file in ordered {
        hash.update((file.name.len() as u64).to_le_bytes());
        hash.update(file.name.as_bytes());
        hash.update(file.hash);
    }
    hex_text(&hash.finalize())
}
struct Score {
    id: Option<Arc<str>>,
    username: Option<Arc<str>>,
    ruleset: Option<Arc<str>>,
    mods: Option<Arc<str>>,
    total_score: Option<i64>,
    date: Option<Arc<str>>,
    replay: Option<Hash>,
}
#[derive(Default)]
pub struct Index {
    pub schema: i64,
    base: PathBuf,
    beatmaps: HashMap<Md5, Beatmap>,
    sets: Vec<BeatmapSet>,
    metadata: Vec<Metadata>,
    skins: HashMap<Arc<str>, Skin>,
    scores: HashMap<Md5, Vec<Score>>,
    pub online_ids: Vec<i64>,
    pub counts: [usize; 4],
    pub missing_properties: Vec<String>,
}
#[derive(Debug)]
pub struct LoadError {
    pub schema: Option<i64>,
    pub missing_properties: Vec<String>,
    pub message: String,
}
impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for LoadError {}
/// Rows link to metadata and sets by key and scores to beatmaps by hash, so
/// each table is read before the tables that refer to it.
const TABLES: &[&str] = &[
    "metadata",
    "class_BeatmapMetadata",
    "class_BeatmapSet",
    "class_Beatmap",
    "class_Skin",
    "class_Score",
];
/// Indexes each Realm row as it is decoded and drops it, so a refresh holds
/// the compact index plus one row instead of every decoded row.
#[derive(Default)]
struct Builder {
    index: Index,
    schemas: Vec<Value>,
    compatibility: Option<schema::Compatibility>,
    version: Option<i64>,
    strings: Strings,
    metadata_ids: HashMap<String, usize>,
    set_ids: HashMap<String, usize>,
    online_ids: BTreeSet<i64>,
    hash_to_md5: HashMap<Hash, Md5>,
    score_count: usize,
    failure: Option<LoadError>,
}
impl Builder {
    /// Realm sends every table's schema before any data row, so the first data
    /// row after `metadata` decides compatibility before anything is indexed.
    fn check(&mut self) -> Result<(), LoadError> {
        if self.compatibility.is_none() {
            let compatibility = schema::inspect(&self.schemas);
            if !compatibility.errors.is_empty() {
                return Err(LoadError {
                    schema: self.version,
                    missing_properties: compatibility.missing,
                    message: format!(
                        "Incompatible Realm properties: {}",
                        compatibility.errors.join("; ")
                    ),
                });
            }
            self.schemas = Vec::new();
            self.compatibility = Some(compatibility);
        }
        Ok(())
    }
    fn row(&mut self, table: &str, mut row: Value) -> Result<(), String> {
        match table {
            "__schema" => {
                self.schemas.push(row);
                return Ok(());
            }
            "metadata" => {
                self.version = self.version.or(row["version"].as_i64());
                return Ok(());
            }
            _ => {}
        }
        if let Err(failure) = self.check() {
            let message = failure.message.clone();
            self.failure = Some(failure);
            return Err(message);
        }
        if let Some(compatibility) = &self.compatibility {
            compatibility.project_row(table, &mut row);
        }
        let index = &mut self.index;
        let strings = &mut self.strings;
        match table {
            "class_BeatmapMetadata" => {
                self.metadata_ids
                    .insert(key(&row["_key"]).into_owned(), index.metadata.len());
                index.metadata.push(Metadata {
                    artist: strings.field(&row, "Artist"),
                    title: strings.field(&row, "Title"),
                    creator: strings.field(&row["Author"], "Username"),
                    audio: strings.field(&row, "AudioFile"),
                    background: strings.field(&row, "BackgroundFile"),
                });
            }
            "class_BeatmapSet" if !deleted(&row) => {
                let online_id = positive(&row["OnlineID"]);
                if let Some(id) = online_id {
                    self.online_ids.insert(id);
                }
                self.set_ids
                    .insert(key(&row["ID"]).into_owned(), index.sets.len());
                index.sets.push(BeatmapSet {
                    online_id,
                    files: files(&row, strings),
                });
            }
            "class_Beatmap" => {
                let Some(&set) = self.set_ids.get(key(&row["BeatmapSet"]).as_ref()) else {
                    return Ok(());
                };
                let Some(md5) = text(&row, "MD5Hash").and_then(hex::<16>) else {
                    return Ok(());
                };
                let Some(hash) = text(&row, "Hash").and_then(hex::<32>) else {
                    return Ok(());
                };
                let Some(ruleset) = text(&row, "Ruleset").and_then(Ruleset::parse) else {
                    return Ok(());
                };
                self.hash_to_md5.insert(hash, md5);
                index.beatmaps.insert(
                    md5,
                    Beatmap {
                        online_id: positive(&row["OnlineID"]),
                        set,
                        metadata: self
                            .metadata_ids
                            .get(key(&row["Metadata"]).as_ref())
                            .copied(),
                        ruleset,
                        difficulty: strings.field(&row, "DifficultyName"),
                        hash,
                    },
                );
            }
            "class_Skin" if !deleted(&row) => {
                let files = files(&row, strings);
                let content_hash = content_hash(&files);
                index.skins.insert(
                    strings.intern(key(&row["ID"]).as_ref()),
                    Skin {
                        name: strings.field(&row, "Name"),
                        creator: strings.field(&row, "Creator"),
                        hash: strings.field(&row, "Hash"),
                        files,
                        content_hash,
                    },
                );
            }
            "class_Score" if !deleted(&row) => {
                self.score_count += 1;
                let Some(md5) = text(&row, "BeatmapHash")
                    .and_then(hex::<32>)
                    .and_then(|h| self.hash_to_md5.get(&h))
                else {
                    return Ok(());
                };
                let replay = row["Files"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|f| {
                        text(f, "Filename").is_some_and(|s| {
                            s.get(s.len().saturating_sub(4)..)
                                .is_some_and(|end| end.eq_ignore_ascii_case(".osr"))
                        })
                    })
                    .and_then(|f| text(f, "File"))
                    .and_then(hex::<32>);
                let date = text(&row, "Date")
                    .map(|s| strings.intern(&format!("{}Z", s.replacen(' ', "T", 1))));
                index.scores.entry(*md5).or_default().push(Score {
                    id: strings.field(&row, "ID"),
                    username: strings.field(&row["User"], "Username"),
                    ruleset: strings.field(&row, "Ruleset"),
                    mods: strings.field(&row, "Mods"),
                    total_score: row["TotalScore"].as_i64(),
                    date,
                    replay,
                });
            }
            _ => {}
        }
        Ok(())
    }
    fn finish(mut self) -> Result<Index, LoadError> {
        self.check()?;
        let schema = self.version.ok_or_else(|| LoadError {
            schema: None,
            missing_properties: vec!["metadata.version".into()],
            message: "metadata.version: missing schema version value".into(),
        })?;
        let mut index = self.index;
        index.schema = schema;
        index.missing_properties = self.compatibility.map(|c| c.missing).unwrap_or_default();
        index.online_ids = self.online_ids.into_iter().collect();
        index.counts = [
            index.sets.len(),
            index.beatmaps.len(),
            index.skins.len(),
            self.score_count,
        ];
        Ok(index)
    }
}
impl Index {
    pub fn load(base: &Path) -> Result<Self, LoadError> {
        let mut builder = Builder::default();
        builder.index.base = base.to_owned();
        let scanned = realm_reader::scan(&base.join("client.realm"), TABLES, &mut |table, row| {
            builder.row(table, row)
        });
        if let Some(failure) = builder.failure.take() {
            return Err(failure);
        }
        scanned.map_err(|e| LoadError {
            schema: None,
            missing_properties: vec![],
            message: e.to_string(),
        })?;
        builder.finish()
    }
    pub fn data_dir(&self) -> &Path {
        &self.base
    }
    pub fn md5s(&self) -> impl Iterator<Item = String> + '_ {
        self.beatmaps.keys().map(|md5| hex_text(md5))
    }
    pub fn contains_md5(&self, md5: &str) -> bool {
        hex::<16>(md5).is_some_and(|k| self.beatmaps.contains_key(&k))
    }
    pub fn beatmap(&self, md5: &str) -> Option<Value> {
        let md5 = hex::<16>(md5)?;
        let map = self.beatmaps.get(&md5)?;
        let set = &self.sets[map.set];
        let file = set.files.iter().find(|f| f.hash == map.hash)?;
        let metadata = map.metadata.and_then(|id| self.metadata.get(id));
        let named = |name: Option<&str>| {
            name.and_then(|name| {
                set.files
                    .iter()
                    .find(|f| unicase::UniCase::new(f.name.as_ref()) == unicase::UniCase::new(name))
            })
            .map(|f| store_path(&self.base, &hex_text(&f.hash)))
        };
        let mut response = json!({"md5":hex_text(&md5),"beatmap_id":map.online_id,"beatmapset_id":set.online_id,"ruleset":map.ruleset.name(),"difficulty_name":map.difficulty.as_deref(),"artist":metadata.and_then(|m|m.artist.as_deref()),"title":metadata.and_then(|m|m.title.as_deref()),"creator":metadata.and_then(|m|m.creator.as_deref()),"osu_path":store_path(&self.base,&hex_text(&file.hash)),"audio_path":named(metadata.and_then(|m|m.audio.as_deref())),"background_path":named(metadata.and_then(|m|m.background.as_deref()))});
        response["files"] =
            Value::Array(set.files.iter().map(|f| f.response(&self.base)).collect());
        Some(response)
    }
    pub fn skin_list(&self) -> Value {
        let mut skins:Vec<_> = self.skins.iter().map(|(id,skin)| {
            let builtin = match id.as_ref() {"2991cfd8-2140-469a-bcb9-2ec23fbce4ad"=>Some("triangles"),"cffa69de-b3e3-4dee-8563-3c4f425c05d0"=>Some("argon"),"9fc9cf5d-0f16-4c71-8256-98868321ac43"=>Some("argon-pro"),"81f02cd3-eec6-4865-ac23-fae26a386187"=>Some("legacy"),"0555c76a-cc6b-4bb4-9548-df76ba72ef25"=>Some("retro"),_=>None};
            json!({"id":id.as_ref(),"name":skin.name.as_deref(),"creator":skin.creator.as_deref(),"hash":skin.hash.as_deref(),"content_hash":skin.content_hash,"builtin":builtin,"files":skin.files.len()})
        }).collect();
        skins.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
        json!({"skins":skins})
    }
    pub fn skin_files(&self, id: &str) -> Option<Vec<LibraryFile>> {
        Some(
            self.skins
                .get(id)?
                .files
                .iter()
                .map(|f| f.describe(&self.base))
                .collect(),
        )
    }
    pub fn skin_file(&self, id: &str, name: &str) -> Option<LibraryFile> {
        self.skins
            .get(id)?
            .files
            .iter()
            .find(|f| unicase::UniCase::new(f.name.as_ref()) == unicase::UniCase::new(name))
            .map(|f| f.describe(&self.base))
    }
    pub fn skin_asset(&self, name: &str) -> Option<LibraryFile> {
        self.skins
            .values()
            .flat_map(|s| s.files.iter())
            .find(|f| unicase::UniCase::new(f.name.as_ref()) == unicase::UniCase::new(name))
            .map(|f| f.describe(&self.base))
    }
    fn score_json(&self, key: &Md5, score: &Score) -> Value {
        let replay_hash = score.replay.map(|h| hex_text(&h));
        json!({"id":score.id.as_deref(),"beatmap_md5":hex_text(key),"username":score.username.as_deref(),"ruleset":score.ruleset.as_deref(),"mods":score.mods.as_deref(),"total_score":score.total_score,"date":score.date.as_deref(),"replay_hash":replay_hash,"replay_path":replay_hash.as_ref().map(|h|store_path(&self.base,h))})
    }
    pub fn score_list(&self, md5: &str) -> Value {
        let key = hex::<16>(md5);
        let scores: Vec<_> = key
            .as_ref()
            .and_then(|k| self.scores.get(k).map(|list| (k, list)))
            .into_iter()
            .flat_map(|(k, list)| list.iter().map(move |score| self.score_json(k, score)))
            .collect();
        json!({"scores":scores})
    }
    /// The newest local scores with a replay file, newest first, optionally of
    /// one ruleset (lazer's short name, e.g. `mania`). Dates are lazer's UTC
    /// ISO-8601 strings, which order as text.
    pub fn recent_scores(&self, ruleset: Option<&str>, limit: usize) -> Value {
        let mut all: Vec<_> = self
            .scores
            .iter()
            .flat_map(|(k, list)| list.iter().map(move |score| (k, score)))
            .filter(|(_, s)| s.replay.is_some() && s.date.is_some())
            // A score without its own ruleset played the map's.
            .filter(|(k, s)| {
                ruleset.is_none_or(|r| {
                    s.ruleset.as_deref().map_or_else(
                        || self.beatmaps.get(*k).is_some_and(|b| b.ruleset.name() == r),
                        |own| own == r,
                    )
                })
            })
            .collect();
        all.sort_by(|a, b| b.1.date.cmp(&a.1.date));
        let scores: Vec<_> = all
            .into_iter()
            .take(limit)
            .map(|(k, s)| self.score_json(k, s))
            .collect();
        json!({"scores":scores})
    }
}

/// Release transient Realm/serde allocations after publishing a completed refresh.
/// This is not periodic trimming and never runs on a request/lookup hot path.
pub fn release_allocator_pages() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        malloc_trim(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_content_hash_tracks_images_names_and_not_realm_order() {
        let file = |name: &str, hash| StoredFile {
            name: name.into(),
            hash: [hash; 32],
        };
        let first = content_hash(&[file("skin.ini", 1), file("key.png", 2)]);
        assert_eq!(
            first,
            content_hash(&[file("key.png", 2), file("skin.ini", 1)])
        );
        assert_ne!(
            first,
            content_hash(&[file("skin.ini", 1), file("key.png", 3)])
        );
        assert_ne!(
            first,
            content_hash(&[file("skin.ini", 1), file("other.png", 2)])
        );
    }
    #[test]
    fn packed_hex_is_case_insensitive_and_checked() {
        assert_eq!(hex::<2>("aB01"), Some([0xab, 1]));
        assert_eq!(hex::<2>("../a"), None);
        assert_eq!(hex::<2>("abc"), None);
        assert_eq!(hex_text(&[0xab, 1]), "ab01");
    }
}

#[cfg(test)]
mod recent_tests {
    use super::*;
    fn score(date: &str, ruleset: &str, replay: bool) -> Score {
        Score {
            id: Some(date.into()),
            username: None,
            ruleset: Some(ruleset.into()),
            mods: None,
            total_score: None,
            date: Some(date.into()),
            replay: replay.then_some([7; 32]),
        }
    }
    #[test]
    fn recent_scores_are_newest_first_with_replays_only() {
        let mut index = Index::default();
        index.scores.insert(
            [1; 16],
            vec![
                score("2026-01-02T00:00:00Z", "mania", true),
                score("2026-03-01T00:00:00Z", "osu", true),
            ],
        );
        index.scores.insert(
            [2; 16],
            vec![
                score("2026-02-01T00:00:00Z", "mania", true),
                score("2026-04-01T00:00:00Z", "mania", false),
            ],
        );
        let recent = index.recent_scores(Some("mania"), 5);
        let dates: Vec<_> = recent["scores"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["date"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(dates, ["2026-02-01T00:00:00Z", "2026-01-02T00:00:00Z"]);
        assert_eq!(recent["scores"][0]["beatmap_md5"], hex_text(&[2u8; 16]));
        assert_eq!(
            index.recent_scores(None, 1)["scores"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }
}
