//! The known-flag list: every flag name in the user's Roblox build, with its
//! prefix, type and compiled-in default, from the last local read
//! (`local_offsets.json`).

use std::collections::HashMap;
use std::path::Path;

use serde_json::Value;

use crate::fileio::{self, Expect};
use crate::names::{clean_flag_name, get_flag_prefix, infer_type_from_name, FlagType};

/// A read with fewer names than this is a failed read, not a small build.
pub const MIN_VALID_FLAGS: usize = 500;

/// Highest number tried when guessing a flag's new name.
const MAX_GUESSED: u32 = 99;

/// The name a flag goes by in this build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renamed {
    /// Full name.
    pub name: String,
    /// From Roblox's own list, not guessed from the name.
    pub sure: bool,
}

/// How a flag's value is stored in the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Compiled bool / int in the exe's `.data`.
    Number,
    /// String-backed: text in a heap descriptor (no built-in value).
    Text,
    /// Compiled `std::string`.
    String,
    /// Log level: ClientAppSettings.json only.
    Log,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::Text => "text",
            Self::String => "string",
            Self::Log => "log",
        }
    }
}

/// Name → position in `names`, without a second copy of each name
/// (open addressing over indices; ~40k names would otherwise cost ~20 MB in maps).
#[derive(Debug, Default, Clone)]
struct Index(Vec<u32>);

const EMPTY: u32 = u32::MAX;

fn fnv(s: &str) -> usize {
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)) as usize
}

impl Index {
    /// Index of `keys`; a key seen twice keeps its first position.
    fn build<'a>(n: usize, keys: impl Fn(usize) -> Option<&'a str>) -> Self {
        let mut slots = vec![EMPTY; (n * 2).next_power_of_two().max(2)];
        let mask = slots.len() - 1;
        for i in 0..n {
            let Some(k) = keys(i) else { continue };
            let mut at = fnv(k) & mask;
            loop {
                match slots[at] {
                    EMPTY => {
                        slots[at] = i as u32;
                        break;
                    }
                    j if keys(j as usize) == Some(k) => break,
                    _ => at = (at + 1) & mask,
                }
            }
        }
        Self(slots)
    }

    fn find<'a>(&self, k: &str, key: impl Fn(usize) -> Option<&'a str>) -> Option<usize> {
        if self.0.is_empty() {
            return None;
        }
        let mask = self.0.len() - 1;
        let mut at = fnv(k) & mask;
        loop {
            match self.0[at] {
                EMPTY => return None,
                j if key(j as usize) == Some(k) => return Some(j as usize),
                _ => at = (at + 1) & mask,
            }
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct KnownFlags {
    /// Full names, sorted.
    names: Vec<String>,
    /// Prefix of each name ("" when unknown).
    prefix: Vec<&'static str>,
    /// Full name → position.
    by_full: Index,
    /// Clean name → first position (in sorted order) whose prefix is known.
    by_clean: Index,
    /// Original (compiled-in) value per position.
    defaults: Vec<Option<Box<str>>>,
    /// How the value is stored, per clean name: at its `by_clean` position.
    kinds: Vec<Option<Kind>>,
    /// Defaults and kinds whose name isn't in `names` (normally none).
    extra_defaults: HashMap<String, String>,
    extra_kinds: HashMap<String, Kind>,
    /// Roblox build the read came from (see [`crate::build`]).
    build: Option<String>,
    bundled: bool,
    /// Name without its number → the number this build uses.
    versions: HashMap<String, u32>,
}

/// Snapshot shipped with the app for when no local read exists yet.
const BUNDLED: &[u8] = include_bytes!("../data/known_flags.json.gz");

impl KnownFlags {
    /// Load from `local_offsets.json`. Missing or too small → empty list.
    pub fn load(path: &Path) -> Self {
        match fileio::read_json(path, Expect::Object).into_value() {
            Some(v) => Self::from_dump(&v),
            None => Self::default(),
        }
    }

    /// The list shipped inside the app.
    pub fn bundled() -> Self {
        use std::io::Read;
        let mut text = String::new();
        if flate2::read::GzDecoder::new(BUNDLED).read_to_string(&mut text).is_err() {
            return Self::default();
        }
        match serde_json::from_str::<Value>(&text) {
            Ok(v) => Self { bundled: true, ..Self::from_dump(&v) },
            Err(_) => Self::default(),
        }
    }

    pub fn is_bundled(&self) -> bool {
        self.bundled
    }

    /// Build from a parsed local read (`{"flags": {...}, "meta": {...}, ...}`).
    pub fn from_dump(d: &Value) -> Self {
        let empty = serde_json::Map::new();
        let meta = d.get("meta").and_then(Value::as_object).unwrap_or(&empty);
        if meta.is_empty() {
            return Self::default();
        }
        let flags = d.get("flags").and_then(Value::as_object).unwrap_or(&empty);

        let mut full_names: Vec<String> = Vec::with_capacity(flags.len() + 1024);
        let mut defaults = Vec::new();
        for name in flags.keys() {
            let m = meta.get(name).and_then(Value::as_array);
            let prefix = m.and_then(|m| m.first()).and_then(Value::as_str).unwrap_or("");
            full_names.push(format!("{prefix}{name}"));
        }
        if full_names.len() < MIN_VALID_FLAGS {
            return Self::default();
        }
        let mut kinds = Vec::with_capacity(meta.len());
        for (name, m) in meta {
            let Some(m) = m.as_array() else { continue };
            let prefix = m.first().and_then(Value::as_str).unwrap_or("");
            if prefix.is_empty() {
                continue;
            }
            let kind = if prefix.ends_with("Log") {
                Some(Kind::Log)
            } else if prefix.ends_with("String") {
                Some(Kind::String)
            } else if prefix.ends_with("Flag") || prefix.ends_with("Int") {
                Some(Kind::Number)
            } else {
                None
            };
            if let Some(k) = kind {
                kinds.push((name.as_str(), k));
            }
            let val = match m.get(1) {
                None | Some(Value::Null) => continue,
                Some(Value::String(s)) => s.clone(),
                Some(other) => other.to_string(),
            };
            defaults.push((format!("{prefix}{name}"), val));
        }
        if let Some(strings) = d.get("string_flags").and_then(Value::as_object) {
            for (name, prefix) in strings {
                if let Some(p) = prefix.as_str().filter(|p| !p.is_empty()) {
                    full_names.push(format!("{p}{name}"));
                    if !meta.contains_key(name) {
                        kinds.push((name.as_str(), if p.ends_with("Log") { Kind::Log } else { Kind::Text }));
                    }
                }
            }
        }
        full_names.sort_unstable();
        full_names.dedup();
        full_names.shrink_to_fit();

        let n = full_names.len();
        let prefix: Vec<&'static str> = full_names.iter().map(|f| get_flag_prefix(f)).collect();
        let mut me = Self {
            by_full: Index::build(n, |i| Some(full_names[i].as_str())),
            by_clean: Index::build(n, |i| (!prefix[i].is_empty()).then(|| &full_names[i][prefix[i].len()..])),
            defaults: vec![None; n],
            kinds: vec![None; n],
            build: d.get("build").and_then(Value::as_str).map(str::to_string),
            names: full_names,
            prefix,
            versions: d
                .get("versions")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .filter_map(|(k, v)| Some((k.clone(), u32::try_from(v.as_u64()?).ok()?)))
                .collect(),
            ..Self::default()
        };
        for (full, val) in defaults {
            match me.full_pos(&full) {
                Some(i) => me.defaults[i] = Some(val.into_boxed_str()),
                None => {
                    me.extra_defaults.insert(full, val);
                }
            }
        }
        for (clean, k) in kinds {
            match me.clean_pos(clean) {
                Some(i) => me.kinds[i] = Some(k),
                None => {
                    me.extra_kinds.insert(clean.to_string(), k);
                }
            }
        }
        me
    }

    fn full_pos(&self, full: &str) -> Option<usize> {
        self.by_full.find(full, |i| Some(self.names[i].as_str()))
    }

    fn clean_pos(&self, clean: &str) -> Option<usize> {
        self.by_clean.find(clean, |i| (!self.prefix[i].is_empty()).then(|| &self.names[i][self.prefix[i].len()..]))
    }

    /// The prefix stored under `key` as a full name or as a clean name.
    fn prefix_key(&self, key: &str) -> Option<&'static str> {
        self.full_pos(key)
            .map(|i| self.prefix[i])
            .filter(|p| !p.is_empty())
            .or_else(|| self.clean_pos(key).map(|i| self.prefix[i]))
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }
    pub fn len(&self) -> usize {
        self.names.len()
    }
    pub fn names(&self) -> &[String] {
        &self.names
    }
    pub fn build(&self) -> Option<&str> {
        self.build.as_deref()
    }

    /// Whether `name` (full or clean) is in the list.
    pub fn contains(&self, name: &str) -> bool {
        self.full_pos(name).is_some() || self.prefix_key(clean_flag_name(name)).is_some()
    }
    pub fn type_of(&self, full: &str) -> Option<FlagType> {
        self.full_pos(full).and_then(|_| infer_type_from_name(full))
    }
    /// The prefix the list knows for a full or clean name.
    pub fn prefix_of(&self, name: &str) -> Option<&'static str> {
        self.prefix_key(name).or_else(|| self.prefix_key(clean_flag_name(name)))
    }
    /// How the flag (full or clean name) is stored; None: not in this read.
    pub fn kind_of(&self, name: &str) -> Option<Kind> {
        self.kind_of_clean(clean_flag_name(name))
    }

    /// [`KnownFlags::kind_of`] for a name that is already clean.
    pub fn kind_of_clean(&self, clean: &str) -> Option<Kind> {
        match self.clean_pos(clean) {
            Some(i) => self.kinds[i],
            None => self.extra_kinds.get(clean).copied(),
        }
    }

    /// Clean name, kind and prefix of every flag with a known storage.
    pub fn kinds(&self) -> impl Iterator<Item = (&str, Kind, &'static str)> {
        let here = self.kinds.iter().enumerate().filter_map(|(i, k)| {
            let p = self.prefix[i];
            k.map(|k| (&self.names[i][p.len()..], k, p))
        });
        let extra = self.extra_kinds.iter().map(|(n, k)| (n.as_str(), *k, self.prefix_key(n).unwrap_or("")));
        here.chain(extra)
    }

    /// What a flag this build doesn't have is called now, when Roblox only
    /// changed the number at the end of its name (`FFlagDev4` → `FFlagDev5`).
    /// The number comes from Roblox's own list of numbered flags, else from a
    /// flag of the same name and type with a higher number.
    pub fn renamed(&self, name: &str) -> Option<Renamed> {
        if self.bundled || self.contains(name) {
            return None;
        }
        let clean = clean_flag_name(name);
        let digits = clean.len() - clean.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        if digits == clean.len() {
            return None;
        }
        let ty = infer_type_from_name(name);
        let full = |clean: String| {
            let i = self.clean_pos(&clean)?;
            let same = ty.is_none() || infer_type_from_name(&self.names[i]) == ty;
            same.then(|| self.names[i].clone())
        };
        // `R62` may be R6's number 2 or R's number 62: the longer name first.
        for cut in (clean.len() - digits..=clean.len()).rev() {
            if let Some(n) = self.versions.get(&clean[..cut]) {
                return full(format!("{}{n}", &clean[..cut])).map(|name| Renamed { name, sure: true });
            }
        }
        let base = &clean[..clean.len() - digits];
        let old = &clean[base.len()..];
        if old.starts_with('0') || old.len() > 2 {
            return None;
        }
        let from = old.parse().unwrap_or(1) + 1;
        let n = (from..=MAX_GUESSED).rev().find(|n| self.clean_pos(&format!("{base}{n}")).is_some())?;
        full(format!("{base}{n}")).map(|name| Renamed { name, sure: false })
    }

    pub fn default_of(&self, full: &str) -> Option<&str> {
        match self.full_pos(full) {
            Some(i) => self.defaults[i].as_deref(),
            None => self.extra_defaults.get(full).map(String::as_str),
        }
    }

    /// The original value of a user flag: the dump default under its full
    /// name, or under the prefixed name the list knows for a bare name.
    pub fn scanned_original(&self, name: &str) -> Option<&str> {
        if let Some(v) = self.default_of(name) {
            return Some(v);
        }
        let clean = clean_flag_name(name);
        let p = self.prefix_of(clean)?;
        self.default_of(&format!("{p}{clean}"))
    }

    /// Indices of names containing `term` (case-insensitive), in list order.
    pub fn search(&self, term: &str) -> Vec<usize> {
        let t = term.to_lowercase();
        if t.is_empty() {
            return (0..self.names.len()).collect();
        }
        let hit = |n: &str| {
            if n.is_ascii() {
                n.len() >= t.len() && n.as_bytes().windows(t.len()).any(|w| w.eq_ignore_ascii_case(t.as_bytes()))
            } else {
                n.to_lowercase().contains(&t)
            }
        };
        self.names.iter().enumerate().filter(|(_, n)| hit(n)).map(|(i, _)| i).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    pub(crate) fn sample() -> KnownFlags {
        let mut flags = serde_json::Map::new();
        let mut meta = serde_json::Map::new();
        for i in 0..MIN_VALID_FLAGS {
            flags.insert(format!("Filler{i}"), json!(i));
            meta.insert(format!("Filler{i}"), json!(["FFlag", "False"]));
        }
        flags.insert("TaskSchedulerTargetFps".into(), json!(1));
        meta.insert("TaskSchedulerTargetFps".into(), json!(["DFInt", "60"]));
        flags.insert("DebugSkyGray".into(), json!(2));
        meta.insert("DebugSkyGray".into(), json!(["FFlag", "False"]));
        KnownFlags::from_dump(&json!({
            "build": "version-abc",
            "flags": flags,
            "meta": meta,
            "string_flags": {"SomeText": "FString"}
        }))
    }

    #[test]
    fn loads_names_prefixes_and_defaults() {
        let k = sample();
        assert_eq!(k.len(), MIN_VALID_FLAGS + 3);
        assert!(k.contains("DFIntTaskSchedulerTargetFps"));
        assert!(k.contains("TaskSchedulerTargetFps"));
        assert!(k.contains("FStringSomeText"));
        assert_eq!(k.prefix_of("TaskSchedulerTargetFps"), Some("DFInt"));
        assert_eq!(k.scanned_original("TaskSchedulerTargetFps"), Some("60"));
        assert_eq!(k.type_of("DFIntTaskSchedulerTargetFps"), Some(FlagType::Int));
        assert_eq!(k.build(), Some("version-abc"));
        assert!(k.names().windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn finds_the_new_number_of_a_flag() {
        let mut flags = serde_json::Map::new();
        let mut meta = serde_json::Map::new();
        for i in 0..MIN_VALID_FLAGS {
            flags.insert(format!("Filler{i}x"), json!(i));
            meta.insert(format!("Filler{i}x"), json!(["FFlag", "False"]));
        }
        for (n, p) in [
            ("Dev5", "FFlag"),
            ("SupportR62", "DFFlag"),
            ("Guess3", "FFlag"),
            ("Guess7", "FFlag"),
            ("Rate2", "DFInt"),
            ("Gone", "FFlag"),
        ] {
            flags.insert(n.into(), json!(1));
            meta.insert(n.into(), json!([p, "x"]));
        }
        let dump = json!({
            "build": "version-abc", "flags": flags, "meta": meta,
            "versions": {"Dev": 5, "SupportR6": 2, "Missing": 9}
        });
        let k = KnownFlags::from_dump(&dump);
        let r = |n: &str| k.renamed(n).map(|r| (r.name, r.sure));
        let to = |n: &str, sure| Some((n.to_string(), sure));
        assert_eq!(r("FFlagDev4"), to("FFlagDev5", true));
        assert_eq!(r("FFlagDev"), to("FFlagDev5", true));
        assert_eq!(r("Dev12"), to("FFlagDev5", true));
        assert_eq!(r("FFlagSupportR6"), to("DFFlagSupportR62", true), "the prefix may change with it");
        assert_eq!(r("FFlagGuess2"), to("FFlagGuess7", false));
        assert_eq!(r("FFlagDev5"), None, "still there");
        assert_eq!(r("FFlagGuess9"), None, "only higher numbers");
        assert_eq!(r("FFlagRate"), None, "another type");
        assert_eq!(r("DFIntRate"), to("DFIntRate2", false));
        assert_eq!(r("FFlagMissing3"), None);
        assert_eq!(r("FFlagNothing2"), None);
        assert_eq!(r("FFlagGone2"), None);
        assert_eq!(KnownFlags { bundled: true, ..k }.renamed("FFlagDev4"), None, "the built-in list may be old");
    }

    #[test]
    fn search_is_case_insensitive() {
        let k = sample();
        let hits = k.search("skygray");
        assert_eq!(hits.len(), 1);
        assert_eq!(k.names()[hits[0]], "FFlagDebugSkyGray");
        assert_eq!(k.search("").len(), k.len());
    }

    #[test]
    fn bundled_list_loads() {
        let k = KnownFlags::bundled();
        assert!(k.is_bundled() && k.len() > 10_000 && k.build().is_some());
    }

    #[test]
    fn a_tiny_read_is_rejected() {
        let k = KnownFlags::from_dump(&json!({"flags": {"A": 1}, "meta": {"A": ["FFlag", "True"]}}));
        assert!(k.is_empty());
    }
}
