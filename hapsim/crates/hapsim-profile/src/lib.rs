//! Device profiles (DESIGN §9.1).
//!
//! A profile is the only source of device facts for the launcher: display
//! size/density, locale, colour mode, input devices, sensors, location and
//! camera.  `hapsim run --config-only` renders it into `launcher.conf`
//! `param =` lines.
//!
//! Profiles are looked up by name in, in order, `$HAPSIM_PROFILES`, paths
//! derived from the running executable's *marked* ancestors (`<dir>/config/
//! profiles` and `<dir>/lib/hapsim/config/profiles`; see [`search_dirs`]),
//! the installed packs under `$HAPSIM_HOME/packs/*/hapsim`, and finally
//! `$HAPSIM_HOME/profiles`.  `--profile` also accepts a path to a JSON file.
//! An unmarked ancestor directory is never a source, even if it contains a
//! `config/profiles` tree.  Listing degrades an unreadable file to a warning
//! ([`ProfileWarning`]) while healthy sources still list; the specifically
//! requested profile remains a hard error.  No compile-time repository path
//! decides where profiles come from.

pub mod json;

use std::collections::BTreeMap;
use std::env;
use std::path::{Path, PathBuf};

use hapsim_dscore::{Error, Result};
use json::Json;

pub const DEVICE_TYPES: &[&str] = &["phone", "tablet", "2in1", "tv", "wear", "car"];
pub const COLOR_MODES: &[&str] = &["light", "dark"];

#[derive(Debug, Clone, PartialEq)]
pub struct Location {
    pub enabled: bool,
    pub latitude: f64,
    pub longitude: f64,
    pub altitude: f64,
    pub accuracy: f64,
}

impl Default for Location {
    fn default() -> Self {
        Location {
            enabled: false,
            latitude: 0.0,
            longitude: 0.0,
            altitude: 0.0,
            accuracy: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub name: String,
    pub description: String,
    pub device_type: String,
    pub width: u32,
    pub height: u32,
    pub density_dpi: u32,
    pub locale: String,
    pub color_mode: String,
    pub font_scale: f64,
    pub refresh_rate: u32,
    pub model: String,
    pub system_bars: bool,
    pub status_bar_height: u32,
    pub navigation_bar_height: u32,
    pub round: bool,
    pub fold_status: String,
    pub fold_statuses: Vec<String>,
    /// Keyboard/mouse/touch/dpad switches.  A key absent from the profile is
    /// absent here; `input_enabled` therefore reports only explicit `true`.
    pub input: BTreeMap<String, bool>,
    /// Raw `sensors` object; individual profiles mix booleans, arrays and
    /// scalars, so the launcher only needs `enabled_sensors` summary.
    pub sensors: Json,
    pub location: Location,
    pub camera: String,
}

impl Profile {
    /// Display size in dp (160 dpi = 1 dp/px), for window sizing and logs.
    pub fn dp_size(&self) -> (u32, u32) {
        let scale = self.density_dpi as f64 / 160.0;
        (
            (self.width as f64 / scale).round() as u32,
            (self.height as f64 / scale).round() as u32,
        )
    }

    pub fn input_enabled(&self, name: &str) -> bool {
        self.input.get(name).copied().unwrap_or(false)
    }

    /// Sensor names that are not explicitly disabled.
    pub fn enabled_sensors(&self) -> Vec<String> {
        match self.sensors.as_obj() {
            Some(map) => map
                .iter()
                .filter(|(_, v)| !matches!(v, Json::Bool(false)))
                .map(|(k, _)| k.clone())
                .collect(),
            None => Vec::new(),
        }
    }

    /// `const.hapsim.location.fix` value, or `None` when location is off.
    pub fn location_fix(&self) -> Option<String> {
        if !self.location.enabled {
            return None;
        }
        Some(format!(
            "{:.4},{:.4},{},{}",
            self.location.latitude,
            self.location.longitude,
            trim_num(self.location.altitude),
            trim_num(self.location.accuracy)
        ))
    }

    pub fn parse(text: &str, origin: &str) -> Result<Profile> {
        let root = json::parse(text).map_err(|e| Error::profile(format!("{origin}: {e}")))?;
        if root.as_obj().is_none() {
            return Err(Error::profile(format!(
                "{origin}: top level must be an object"
            )));
        }
        let ctx = |field: &str, msg: &str| Error::profile(format!("{origin}: {field}: {msg}"));

        let name = req_str(&root, "name", &ctx)?;
        let description = opt_str(&root, "description").unwrap_or_default();
        let device_type = req_str(&root, "deviceType", &ctx)?;
        if !DEVICE_TYPES.contains(&device_type.as_str()) {
            return Err(ctx(
                "deviceType",
                &format!(
                    "unknown device type '{device_type}' (expected one of {})",
                    DEVICE_TYPES.join(", ")
                ),
            ));
        }
        let width = req_u32(&root, "width", &ctx)?;
        let height = req_u32(&root, "height", &ctx)?;
        if width == 0 || height == 0 || width > 16384 || height > 16384 {
            return Err(ctx("width/height", "must be between 1 and 16384"));
        }
        let density_dpi = req_u32(&root, "densityDpi", &ctx)?;
        if !(80..=640).contains(&density_dpi) {
            return Err(ctx("densityDpi", "must be between 80 and 640"));
        }
        let locale = opt_str(&root, "locale").unwrap_or_else(|| "en-US".to_string());
        let color_mode = opt_str(&root, "colorMode").unwrap_or_else(|| "light".to_string());
        if !COLOR_MODES.contains(&color_mode.as_str()) {
            return Err(ctx("colorMode", "must be light or dark"));
        }
        let font_scale = root.get("fontScale").and_then(Json::as_f64).unwrap_or(1.0);
        if !(0.5..=3.0).contains(&font_scale) {
            return Err(ctx("fontScale", "must be between 0.5 and 3.0"));
        }
        let refresh_rate = opt_u32(&root, "refreshRate").unwrap_or(60);
        if !(1..=240).contains(&refresh_rate) {
            return Err(ctx("refreshRate", "must be between 1 and 240"));
        }
        let model = opt_str(&root, "model").unwrap_or_else(|| format!("hapsim {device_type}"));
        let system_bars = root
            .get("systemBars")
            .and_then(Json::as_bool)
            .unwrap_or(false);
        let status_bar_height = opt_u32(&root, "statusBarHeight").unwrap_or(0);
        let navigation_bar_height = opt_u32(&root, "navigationBarHeight").unwrap_or(0);
        let round = root.get("round").and_then(Json::as_bool).unwrap_or(false);
        let fold_status = opt_str(&root, "foldStatus").unwrap_or_else(|| "unfolded".to_string());
        let fold_statuses = root
            .get("foldStatuses")
            .and_then(Json::as_arr)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();

        let mut input = BTreeMap::new();
        if let Some(map) = root.get("input").and_then(Json::as_obj) {
            for (key, value) in map {
                if let Some(on) = value.as_bool() {
                    input.insert(key.clone(), on);
                }
            }
        }

        let sensors = root
            .get("sensors")
            .cloned()
            .unwrap_or(Json::Obj(BTreeMap::new()));
        if sensors.as_obj().is_none() {
            return Err(ctx("sensors", "must be an object"));
        }

        let location = match root.get("location") {
            Some(value) if value.as_obj().is_some() => Location {
                enabled: value
                    .get("enabled")
                    .and_then(Json::as_bool)
                    .unwrap_or(false),
                latitude: value.get("latitude").and_then(Json::as_f64).unwrap_or(0.0),
                longitude: value.get("longitude").and_then(Json::as_f64).unwrap_or(0.0),
                altitude: value.get("altitude").and_then(Json::as_f64).unwrap_or(0.0),
                accuracy: value.get("accuracy").and_then(Json::as_f64).unwrap_or(0.0),
            },
            Some(_) => return Err(ctx("location", "must be an object")),
            None => Location::default(),
        };

        let camera = opt_str(&root, "camera").unwrap_or_else(|| "none".to_string());

        Ok(Profile {
            name,
            description,
            device_type,
            width,
            height,
            density_dpi,
            locale,
            color_mode,
            font_scale,
            refresh_rate,
            model,
            system_bars,
            status_bar_height,
            navigation_bar_height,
            round,
            fold_status,
            fold_statuses,
            input,
            sensors,
            location,
            camera,
        })
    }

    /// Load `--profile` given either a name or a JSON path.
    pub fn load(spec: &str) -> Result<Profile> {
        load_path(&locate(spec)?)
    }

    pub fn to_json(&self) -> Json {
        let mut root = BTreeMap::new();
        let s = |v: &str| Json::Str(v.to_string());
        root.insert("name".into(), s(&self.name));
        root.insert("description".into(), s(&self.description));
        root.insert("deviceType".into(), s(&self.device_type));
        root.insert("width".into(), Json::Num(self.width as f64));
        root.insert("height".into(), Json::Num(self.height as f64));
        root.insert("densityDpi".into(), Json::Num(self.density_dpi as f64));
        root.insert("locale".into(), s(&self.locale));
        root.insert("colorMode".into(), s(&self.color_mode));
        root.insert("fontScale".into(), Json::Num(self.font_scale));
        root.insert("refreshRate".into(), Json::Num(self.refresh_rate as f64));
        root.insert("model".into(), s(&self.model));
        root.insert("systemBars".into(), Json::Bool(self.system_bars));
        root.insert(
            "statusBarHeight".into(),
            Json::Num(self.status_bar_height as f64),
        );
        root.insert(
            "navigationBarHeight".into(),
            Json::Num(self.navigation_bar_height as f64),
        );
        root.insert("round".into(), Json::Bool(self.round));
        root.insert("foldStatus".into(), s(&self.fold_status));
        if !self.fold_statuses.is_empty() {
            root.insert(
                "foldStatuses".into(),
                Json::Arr(self.fold_statuses.iter().map(|v| s(v)).collect()),
            );
        }
        let input = self
            .input
            .iter()
            .map(|(k, v)| (k.clone(), Json::Bool(*v)))
            .collect();
        root.insert("input".into(), Json::Obj(input));
        root.insert("sensors".into(), self.sensors.clone());
        let mut location = BTreeMap::new();
        location.insert("enabled".into(), Json::Bool(self.location.enabled));
        location.insert("latitude".into(), Json::Num(self.location.latitude));
        location.insert("longitude".into(), Json::Num(self.location.longitude));
        location.insert("altitude".into(), Json::Num(self.location.altitude));
        location.insert("accuracy".into(), Json::Num(self.location.accuracy));
        root.insert("location".into(), Json::Obj(location));
        root.insert("camera".into(), s(&self.camera));
        Json::Obj(root)
    }
}

/// Directories searched for profiles, in order (DESIGN §7.1 / §9.1):
///
/// 1. `$HAPSIM_PROFILES` (path-list, highest priority);
/// 2. per *trusted* ancestor of the running executable, nearest first:
///    `<ancestor>/config/profiles` and `<ancestor>/lib/hapsim/config/profiles`
///    (covers both a development checkout and `<pack>/bin/hapsim` /
///    `<pack>/lib/hapsim/tools/hapsim`).  An ancestor is trusted only when it
///    carries the development markers (`Cargo.toml` + `config/profiles`) or
///    the pack markers (`host/` + `sysroot/`); an existing but unmarked
///    candidate directory is skipped and reported as
///    `HAPSIM-WARN profile-source-skipped dir="<path>" reason="unmarked"`.
///    An ancestor that is world-writable (`S_IWOTH`, regardless of owner) is
///    refused even when marked, with `reason="world-writable"`; when the
///    effective uid cannot be determined the ancestor is refused with
///    `reason="uid-unknown"` instead of being trusted (fail closed);
/// 3. every `$HAPSIM_HOME/packs/*/hapsim`, trying `lib/hapsim/config/profiles`
///    then `config/profiles` (plus a bare `<pack>/config/profiles` when the
///    glob entry is itself the pack), **highest version first** (O1: numeric
///    dot components, e.g. `0.10.0` > `0.9.0`; non-versions last; equal
///    versions by name).  A world-writable glob entry, pack directory or
///    candidate directory is refused with `reason="world-writable"`;
/// 4. `$HAPSIM_HOME/profiles`, likewise refused when world-writable.
///    All implicit sources are checked by [`hapsim_dscore::source_problem`],
///    which also walks the ancestor chain to the filesystem root: a
///    world-writable **non-sticky** ancestor refuses the source with
///    `reason="world-writable-ancestor"`, while sticky ancestors (`/tmp`,
///    `/var/tmp`, `/dev/shm`) are accepted because sticky prevents
///    non-owners from renaming or unlinking our entries.  A source's own
///    directories never get the sticky exemption.
///    These two implicit sources are not named by the user; `HAPSIM_PROFILES`
///    (1) is explicit and stays trusted, matching `--host`/`--sysroot`.
///
/// Duplicates are removed while preserving order.  All of this is resolved at
/// run time; the compile-time manifest directory is never consulted.
pub fn search_dirs() -> Vec<PathBuf> {
    search_outcome().dirs
}

/// An existing candidate profile directory that was refused, with the reason
/// shown in `HAPSIM-WARN profile-source-skipped`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedSource {
    /// `dir` names the refused source member itself for `world-writable`/
    /// `unmarked`/`uid-unknown`, but the offending **ancestor** for
    /// `world-writable-ancestor` (see [`hapsim_dscore::SkippedSource`]).
    pub dir: PathBuf,
    /// One token from `hapsim_dscore::reason`: `unmarked`, `world-writable`,
    /// `world-writable-ancestor` or `uid-unknown`.
    pub reason: &'static str,
}

/// A source that was adopted even though it was discovered by listing a
/// sticky, world-writable (1777) container.  Sticky only stops non-owners
/// from replacing or removing existing entries; it does **not** stop them
/// from adding new ones (a new `<home>/packs/<version>` that then wins on
/// version, or a new `<home>/profiles`).  This is an observational warning:
/// the source is still used and the exit code is unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StickySource {
    /// The enumerated source: a `<home>/packs/*` version directory or
    /// `<home>/profiles`.
    pub dir: PathBuf,
    /// The 1777 container that was listed to find it: `<home>/packs` for a
    /// version directory, `<home>` for `<home>/profiles`.
    pub parent: PathBuf,
}

/// The resolved search path plus the ancestor directories that were refused.
/// Callers report the latter on stderr; the library never prints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchOutcome {
    pub dirs: Vec<PathBuf>,
    /// Existing candidate profile directories skipped because their ancestor
    /// lacks a trust marker, is world-writable, or has an unknown euid.
    pub skipped: Vec<SkippedSource>,
    /// Adopted sources that were found by listing a sticky, world-writable
    /// container (see [`StickySource`]).  Never refuses a source.
    pub sticky: Vec<StickySource>,
}

pub fn search_outcome() -> SearchOutcome {
    let mut dirs = Vec::new();
    if let Some(list) = env::var_os("HAPSIM_PROFILES") {
        for part in env::split_paths(&list) {
            if !part.as_os_str().is_empty() {
                push_unique(&mut dirs, part);
            }
        }
    }
    let (ancestor_dirs, ancestor_skipped) = ancestor_profile_dirs(&hapsim_dscore::exe_ancestors(8));
    for dir in ancestor_dirs {
        push_unique(&mut dirs, dir);
    }
    let mut skipped: Vec<SkippedSource> = Vec::new();
    for source in ancestor_skipped {
        if !skipped.contains(&source) {
            skipped.push(source);
        }
    }
    let mut sticky: Vec<StickySource> = Vec::new();
    if let Ok(root) = hapsim_dscore::data_root() {
        let (home_dirs, home_skipped, home_sticky) = home_profile_dirs(&root);
        for dir in home_dirs {
            push_unique(&mut dirs, dir);
        }
        for source in home_skipped {
            if !skipped.contains(&source) {
                skipped.push(source);
            }
        }
        for source in home_sticky {
            if !sticky.contains(&source) {
                sticky.push(source);
            }
        }
    }
    SearchOutcome {
        dirs,
        skipped,
        sticky,
    }
}

/// Profile directories contributed by the implicit `HAPSIM_HOME` sources
/// (`<home>/packs/*` and `<home>/profiles`), plus the ones refused because a
/// directory on the way to them is world-writable or has a world-writable
/// non-sticky ancestor (V4/W-B/W-D), plus adopted sources that were found by
/// listing a sticky world-writable (1777) container.
///
/// The container boundary is exactly the two enumeration entries: the
/// `<home>/packs` and `<home>` directories are listed, and their entries
/// (`<home>/packs/<version>` and `<home>/profiles`) are the sources.  A
/// 1777 `<home>/packs` or `<home>` lets another local user *add* a source
/// (a higher version that then wins, or a new `profiles/`) even though
/// sticky prevents replacing existing entries.  Sources and members below
/// the entry (`<version>/hapsim`, `config/profiles`, ...) are covered by the
/// `world-writable`/`world-writable-ancestor` refusal rules, not by this
/// listing warning; it never refuses anything or changes the exit code.
///
/// These sources are *implicit*: unlike `HAPSIM_PROFILES` (explicit, trusted
/// like `--host`/`--sysroot`), nobody named them on the command line, so a
/// world-writable pack entry or `<home>/profiles` is refused with
/// `reason="world-writable"`.  Otherwise any local user could drop a rewritten
/// `phone.json` into the data root and have it picked up as a lower-priority
/// source.  Split out so the rule is unit-testable without process-wide env.
fn home_profile_dirs(root: &Path) -> (Vec<PathBuf>, Vec<SkippedSource>, Vec<StickySource>) {
    let mut dirs = Vec::new();
    let mut skipped = Vec::new();
    let mut sticky = Vec::new();
    let packs = root.join("packs");
    let packs_sticky = sticky_world_writable(&packs);
    if let Ok(entries) = std::fs::read_dir(&packs) {
        let mut pack_dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        // Highest version first (O1), so `locate` picks the newest installed
        // pack; the rule is deterministic even for non-version names.
        pack_dirs.sort_by(|a, b| {
            pack_version_priority(dir_name(b), dir_name(a))
        });
        for entry in pack_dirs {
            let pack = if entry.join("hapsim").is_dir() {
                entry.join("hapsim")
            } else {
                entry.clone()
            };
            // The glob entry (`packs/*`), the pack directory it resolves to
            // and the candidate profile directory are all part of the same
            // implicit source: their own mode bits are checked without a
            // sticky exemption, and the chain above `packs/*` is checked too
            // (W-B/W-D).
            let mut own: Vec<&Path> = vec![entry.as_path()];
            if pack != entry {
                own.push(pack.as_path());
            }
            for source in [
                pack.join("lib/hapsim/config/profiles"),
                pack.join("config/profiles"),
            ] {
                let mut checked = own.clone();
                checked.push(source.as_path());
                match hapsim_dscore::source_problem(&checked, hapsim_dscore::SourceMarker::None) {
                    Some(refusal) => {
                        if source.is_dir() {
                            push_skipped(&mut skipped, source, refusal.problem.reason());
                        }
                    }
                    None => {
                        // Y1: `checked` starts at the glob entry, so the
                        // directories between the pack root and the candidate
                        // (`config`, `lib`, `lib/hapsim`, ...) are never
                        // walked.  Re-run the predicate with the candidate as
                        // `own[0]` so its whole real ancestor chain is
                        // stat'ed to the filesystem root; a non-sticky
                        // world-writable intermediate refuses the source as
                        // `world-writable-ancestor`.  The glob entry and pack
                        // were already checked above without the sticky
                        // exemption, so this only adds the missing interior.
                        match hapsim_dscore::source_problem(
                            &[source.as_path()],
                            hapsim_dscore::SourceMarker::None,
                        ) {
                            Some(refusal) => {
                                if source.is_dir() {
                                    push_skipped(&mut skipped, source, refusal.problem.reason());
                                }
                            }
                            None => {
                                if packs_sticky && source.is_dir() {
                                    push_sticky(&mut sticky, entry.clone(), packs.clone());
                                }
                                push_unique(&mut dirs, source);
                            }
                        }
                    }
                }
            }
        }
    }
    let home_profiles = root.join("profiles");
    match hapsim_dscore::source_problem(
        &[home_profiles.as_path()],
        hapsim_dscore::SourceMarker::None,
    ) {
        Some(refusal) => {
            if home_profiles.is_dir() {
                push_skipped(&mut skipped, home_profiles, refusal.problem.reason());
            }
        }
        None => {
            if home_profiles.is_dir() && sticky_world_writable(root) {
                push_sticky(&mut sticky, home_profiles.clone(), root.to_path_buf());
            }
            push_unique(&mut dirs, home_profiles);
        }
    }
    (dirs, skipped, sticky)
}

/// True when `path` exists and carries both `S_IWOTH` and the sticky bit
/// (`1777`): others may add entries, but cannot rename or unlink ours.
fn sticky_world_writable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match std::fs::metadata(path) {
            Ok(meta) => meta.mode() & 0o002 != 0 && meta.mode() & 0o1000 != 0,
            Err(_) => false,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

fn dir_name(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or("")
}

/// Numeric part of a pack directory name: one or more dot-separated digit
/// groups (`0.1.0`, `0.10.0`), optionally followed by a suffix (`0.1.0-rc1`).
/// A name that does not start with a digit (`latest`, `v1.2`) is not a
/// version.
fn pack_version_key(name: &str) -> Option<Vec<u64>> {
    let mut numbers = Vec::new();
    let mut rest = name;
    loop {
        let digits = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        if digits == 0 {
            return None;
        }
        numbers.push(rest[..digits].parse().ok()?);
        rest = &rest[digits..];
        if rest.is_empty() {
            return Some(numbers);
        }
        match rest.strip_prefix('.') {
            Some(after) if !after.is_empty() => rest = after,
            // A non-dot tail is a suffix (`0.1.0-rc1`); the numeric prefix
            // still orders the version.  A dot followed by a non-digit
            // (`1.x`) is not a suffix: the next pass finds no leading digit,
            // so the whole name is unparsable and sorts after every version.
            _ => return Some(numbers),
        }
    }
}

fn cmp_version_numbers(a: &[u64], b: &[u64]) -> std::cmp::Ordering {
    for i in 0..a.len().max(b.len()) {
        let ai = a.get(i).copied().unwrap_or(0);
        let bi = b.get(i).copied().unwrap_or(0);
        match ai.cmp(&bi) {
            std::cmp::Ordering::Equal => continue,
            other => return other,
        }
    }
    std::cmp::Ordering::Equal
}

/// Priority of a pack directory name: greater means higher priority.
///
/// Parsable versions beat non-versions; versions compare by their numeric
/// components (so `0.10.0` > `0.9.0`); equal numeric versions and two
/// non-versions fall back to a lexicographic name comparison with the
/// smaller name first, which keeps the order stable across runs.
fn pack_version_priority(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (pack_version_key(a), pack_version_key(b)) {
        (Some(av), Some(bv)) => cmp_version_numbers(&av, &bv).then_with(|| b.cmp(a)),
        (Some(_), None) => Ordering::Greater,
        (None, Some(_)) => Ordering::Less,
        (None, None) => b.cmp(a),
    }
}

fn push_skipped(skipped: &mut Vec<SkippedSource>, dir: PathBuf, reason: &'static str) {
    let source = SkippedSource { dir, reason };
    if !skipped.contains(&source) {
        skipped.push(source);
    }
}

fn push_sticky(sticky: &mut Vec<StickySource>, dir: PathBuf, parent: PathBuf) {
    let source = StickySource { dir, parent };
    if !sticky.contains(&source) {
        sticky.push(source);
    }
}

/// Split executable ancestors into trusted profile directories and refused
/// candidates.  Split out so the trust rule is unit-testable without
/// controlling the test binary's own location.
///
/// An ancestor is refused *before* its markers are considered when it is
/// world-writable (`S_IWOTH`, regardless of owner) or when the effective uid
/// cannot be determined (S1-R/U2/U3): a marker inside a directory another
/// local user can write proves nothing, and the marker is not a security
/// boundary anyway.  The unmarked case is refused second.
fn ancestor_profile_dirs(ancestors: &[PathBuf]) -> (Vec<PathBuf>, Vec<SkippedSource>) {
    let mut dirs = Vec::new();
    let mut skipped = Vec::new();
    for ancestor in ancestors {
        let refusal = hapsim_dscore::source_problem(
            &[ancestor.as_path()],
            hapsim_dscore::SourceMarker::None,
        );
        if let Some(refusal) = refusal {
            for candidate in [
                ancestor.join("config/profiles"),
                ancestor.join("lib/hapsim/config/profiles"),
            ] {
                if candidate.is_dir() {
                    skipped.push(SkippedSource {
                        dir: candidate,
                        reason: refusal.problem.reason(),
                    });
                }
            }
        } else if !(hapsim_dscore::is_dev_tree(ancestor) || hapsim_dscore::is_pack_root(ancestor))
        {
            for candidate in [
                ancestor.join("config/profiles"),
                ancestor.join("lib/hapsim/config/profiles"),
            ] {
                if candidate.is_dir() {
                    skipped.push(SkippedSource {
                        dir: candidate,
                        reason: hapsim_dscore::reason::UNMARKED,
                    });
                }
            }
        } else {
            for candidate in [
                ancestor.join("config/profiles"),
                ancestor.join("lib/hapsim/config/profiles"),
            ] {
                // A marked ancestor does not vouch for the candidate
                // directory itself: check it (and its chain) as a source too.
                if let Some(refusal) = hapsim_dscore::source_problem(
                    &[candidate.as_path()],
                    hapsim_dscore::SourceMarker::None,
                ) {
                    if candidate.is_dir() {
                        skipped.push(SkippedSource {
                            dir: candidate,
                            reason: refusal.problem.reason(),
                        });
                    }
                    continue;
                }
                if !dirs.contains(&candidate) {
                    dirs.push(candidate);
                }
            }
        }
    }
    // A candidate inside a refused ancestor can still be accepted through a
    // marked ancestor above it (e.g. `<pack>/lib/hapsim/config/profiles` seen
    // from `<pack>/lib/hapsim`); only truly unused candidates are reported.
    skipped.retain(|source| !dirs.contains(&source.dir));
    (dirs, skipped)
}

fn push_unique(dirs: &mut Vec<PathBuf>, dir: PathBuf) {
    if !dirs.iter().any(|seen| seen == &dir) {
        dirs.push(dir);
    }
}

/// True when a `--profile` argument is a path rather than a profile name.
/// Path specs never search [`search_dirs`], so they also never warn about
/// skipped sources.
pub fn spec_is_path(spec: &str) -> bool {
    spec.contains('/') || spec.ends_with(".json")
}

/// Resolve a profile name or path.
pub fn locate(spec: &str) -> Result<PathBuf> {
    if spec.is_empty() {
        return Err(Error::usage("--profile needs a name or a JSON path"));
    }
    let candidates: Vec<PathBuf> = if spec_is_path(spec) {
        vec![PathBuf::from(spec), PathBuf::from(format!("{spec}.json"))]
    } else {
        search_dirs()
            .into_iter()
            .map(|dir| dir.join(format!("{spec}.json")))
            .collect()
    };
    for path in &candidates {
        if path.is_file() {
            return Ok(path.clone());
        }
    }
    let searched = candidates
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Err(Error::profile(format!(
        "profile '{spec}' not found (searched: {searched})"
    )))
}

/// A profile source that could not be used while listing.  Reported as
/// `HAPSIM-WARN profile-source-unreadable` on stderr and in the `--json`
/// `warnings` array; it never aborts a listing by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileWarning {
    /// Directory the unreadable file came from.
    pub dir: String,
    /// File name, or `None` for a directory-level problem.
    pub file: Option<String>,
    pub reason: String,
}

/// A healthy profile found while listing, with the exact file it came from.
/// The file is kept so `profiles` does not re-resolve the name and land on a
/// higher-priority file that listing already reported as unreadable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedProfile {
    pub name: String,
    pub path: PathBuf,
}

/// Result of a listing: the healthy names plus every degraded source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileListing {
    /// Sorted, de-duplicated names (same order as `profiles`).
    pub names: Vec<String>,
    /// One entry per listed name, in the same order as `names`.
    pub profiles: Vec<ListedProfile>,
    pub warnings: Vec<ProfileWarning>,
}

/// Load a profile from an exact path.  Unlike [`locate`] this never searches,
/// so a listing can load the healthy file it already validated.
pub fn load_path(path: &std::path::Path) -> Result<Profile> {
    let text = hapsim_dscore::read_to_string(path)?;
    Profile::parse(&text, &path.display().to_string())
}

/// Profile names available on disk, sorted and de-duplicated.
///
/// Missing data is an error, never an empty list: a bare `profiles` (or
/// `profiles --names`) exiting 0 with no output would look like a healthy
/// installation that simply has no profiles.  An unreadable file in one
/// source degrades to a warning while healthy sources still list.
pub fn list_names() -> Result<Vec<String>> {
    Ok(list_names_report()?.names)
}

/// Like [`list_names`], but also returns the warnings for degraded sources.
pub fn list_names_report() -> Result<ProfileListing> {
    collect_names_report(&search_dirs())
}

/// Existing ancestor profile directories refused because their ancestor is
/// not a marked development tree or pack, is world-writable, or has an
/// unknown euid.  Callers print one `HAPSIM-WARN profile-source-skipped` line
/// per entry, including the reason token.
pub fn skipped_sources() -> Vec<SkippedSource> {
    search_outcome().skipped
}

/// Adopted sources that were found by listing a sticky world-writable (1777)
/// `HAPSIM_HOME` or `HAPSIM_HOME/packs`.  Callers print one
/// `HAPSIM-WARN sticky-listing-source` line per entry; the warning never
/// refuses the source or changes the exit code.
pub fn sticky_listing_sources() -> Vec<StickySource> {
    search_outcome().sticky
}

/// `list_names_report` over an explicit search path, separated out so the
/// error semantics can be unit-tested without mutating process-wide env vars.
fn collect_names_report(dirs: &[PathBuf]) -> Result<ProfileListing> {
    let mut listed: Vec<ListedProfile> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut warnings: Vec<ProfileWarning> = Vec::new();
    let mut searched: Vec<String> = Vec::new();
    let mut found_dir = false;
    for dir in dirs {
        searched.push(dir.display().to_string());
        match std::fs::metadata(dir) {
            Ok(meta) if meta.is_dir() => found_dir = true,
            Ok(_) => {
                // A source-level problem degrades like a bad file: report it
                // with `file = null` and keep listing healthy sources (S2-R,
                // DESIGN §9.1).  Only "no readable profile anywhere" is fatal.
                warnings.push(ProfileWarning {
                    dir: dir.display().to_string(),
                    file: None,
                    reason: "not a directory".to_string(),
                });
                continue;
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => {
                warnings.push(ProfileWarning {
                    dir: dir.display().to_string(),
                    file: None,
                    reason: err.to_string(),
                });
                continue;
            }
        }
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(err) => {
                warnings.push(ProfileWarning {
                    dir: dir.display().to_string(),
                    file: None,
                    reason: err.to_string(),
                });
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(err) => {
                    warnings.push(ProfileWarning {
                        dir: dir.display().to_string(),
                        file: None,
                        reason: err.to_string(),
                    });
                    continue;
                }
            };
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                warnings.push(ProfileWarning {
                    dir: dir.display().to_string(),
                    file: None,
                    reason: format!(
                        "{}: file name is not valid UTF-8",
                        path.display()
                    ),
                });
                continue;
            };
            // Degrade a bad file to a warning and keep listing healthy
            // sources (DESIGN §9.1).  The requested profile is still loaded
            // through `locate`, so a bad file that *is* the requested profile
            // remains a hard error rather than a silent fallback.
            let parsed = hapsim_dscore::read_to_string(&path)
                .and_then(|text| Profile::parse(&text, &path.display().to_string()));
            match parsed {
                Ok(_) => {
                    if !names.iter().any(|n| n == stem) {
                        names.push(stem.to_string());
                        listed.push(ListedProfile {
                            name: stem.to_string(),
                            path: path.clone(),
                        });
                    }
                }
                Err(err) => warnings.push(ProfileWarning {
                    dir: dir.display().to_string(),
                    file: Some(
                        path.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                    ),
                    reason: match err {
                        Error::Profile(msg) => msg,
                        other => other.to_string(),
                    },
                }),
            }
        }
    }
    if names.is_empty() {
        let where_ = if searched.is_empty() {
            "<no profile directories were resolved>".to_string()
        } else {
            searched.join(", ")
        };
        if let Some(first) = warnings.first() {
            return Err(Error::profiles_unreadable(format!(
                "no readable device profiles: {}: {}: {} (searched: {where_})",
                first.dir,
                first.file.as_deref().unwrap_or("<source>"),
                first.reason
            )));
        }
        let why = if found_dir {
            "the profile directory exists but contains no profile JSON"
        } else {
            "no profile directory exists (incomplete installation?)"
        };
        return Err(Error::profiles_missing(format!(
            "no device profiles found: {why} (searched: {where_}); \
             install a complete pack or set HAPSIM_PROFILES"
        )));
    }
    names.sort();
    listed.sort_by(|a, b| a.name.cmp(&b.name));
    warnings.sort_by(|a, b| (&a.dir, &a.file, &a.reason).cmp(&(&b.dir, &b.file, &b.reason)));
    Ok(ProfileListing {
        names,
        profiles: listed,
        warnings,
    })
}

impl Default for Profile {
    fn default() -> Self {
        Profile::parse(PHONE_FALLBACK, "built-in phone").expect("built-in profile is valid")
    }
}

const PHONE_FALLBACK: &str = r#"{
  "name": "phone",
  "description": "A phone in portrait",
  "deviceType": "phone",
  "width": 1080,
  "height": 2400,
  "densityDpi": 420,
  "locale": "en-US",
  "colorMode": "light",
  "fontScale": 1.0,
  "refreshRate": 60,
  "model": "hapsim Phone",
  "systemBars": false,
  "sensors": {"accelerometer": [0, 9.80665, 0], "gyroscope": [0, 0, 0], "light": 300},
  "location": {"enabled": true, "latitude": 37.422, "longitude": -122.0841, "altitude": 10, "accuracy": 5},
  "camera": "none"
}"#;

fn trim_num(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn req_str(root: &Json, field: &str, ctx: &impl Fn(&str, &str) -> Error) -> Result<String> {
    match root.get(field).and_then(Json::as_str) {
        Some(v) if !v.is_empty() => Ok(v.to_string()),
        Some(_) => Err(ctx(field, "must not be empty")),
        None => Err(ctx(field, "required string is missing")),
    }
}

fn opt_str(root: &Json, field: &str) -> Option<String> {
    root.get(field).and_then(Json::as_str).map(str::to_string)
}

fn req_u32(root: &Json, field: &str, ctx: &impl Fn(&str, &str) -> Error) -> Result<u32> {
    match root.get(field).and_then(Json::as_f64) {
        Some(v) if v >= 0.0 && v.fract() == 0.0 && v <= u32::MAX as f64 => Ok(v as u32),
        Some(_) => Err(ctx(field, "must be a non-negative integer")),
        None => Err(ctx(field, "required integer is missing")),
    }
}

fn opt_u32(root: &Json, field: &str) -> Option<u32> {
    root.get(field)
        .and_then(Json::as_f64)
        .filter(|v| *v >= 0.0 && v.fract() == 0.0 && *v <= u32::MAX as f64)
        .map(|v| v as u32)
}

/// Validate every packaged profile; used by tests and `profiles --check`
/// style smoke coverage in the integration test.
pub fn load_all() -> Result<Vec<Profile>> {
    let mut out = Vec::new();
    for listed in list_names_report()?.profiles {
        out.push(load_path(&listed.path)?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT_TMP: AtomicU32 = AtomicU32::new(0);

    /// Self-cleaning fixture directory: removes itself on drop, including
    /// when an assertion panics, so test and mutation runs leave no
    /// `hapsim-profile-*` residue in `/tmp`.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> TempDir {
            let dir = std::env::temp_dir().join(format!(
                "hapsim-profile-{tag}-{}-{}",
                std::process::id(),
                NEXT_TMP.fetch_add(1, Ordering::SeqCst)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }
    }

    impl std::ops::Deref for TempDir {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl AsRef<Path> for TempDir {
        fn as_ref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_dir(tag: &str) -> TempDir {
        TempDir::new(tag)
    }

    const VALID: &str = r#"{"name":"x","deviceType":"phone","width":100,"height":100,"densityDpi":420}"#;

    fn collect_names(dirs: &[PathBuf]) -> Result<Vec<String>> {
        Ok(collect_names_report(dirs)?.names)
    }

    #[test]
    fn loads_packaged_profiles() {
        let profiles = load_all().expect("packaged profiles parse");
        assert!(profiles.len() >= 8, "expected the 8 shipped profiles");
        for p in &profiles {
            assert!(!p.name.is_empty());
            assert!(DEVICE_TYPES.contains(&p.device_type.as_str()));
            assert!(p.width > 0 && p.height > 0);
        }
        let phone = Profile::load("phone").unwrap();
        assert_eq!(phone.device_type, "phone");
        assert!(phone.dp_size().0 > 0);
    }

    #[test]
    fn missing_directories_are_profiles_missing_not_empty() {
        let dir = temp_dir("missing");
        let absent = dir.join("nope");
        let err = collect_names(&[absent]).expect_err("missing data must not list as empty");
        assert_eq!(err.code(), "profiles-missing", "{err}");
        assert!(matches!(err, Error::ProfilesMissing(_)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_directory_is_profiles_missing_not_empty() {
        let dir = temp_dir("empty");
        let err = collect_names(&[dir.to_path_buf()]).expect_err("empty data must not list as empty");
        assert_eq!(err.code(), "profiles-missing", "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_profile_is_unreadable_not_skipped() {
        let dir = temp_dir("invalid");
        std::fs::write(dir.join("broken.json"), "{").unwrap();
        // Nothing healthy anywhere: still an error, never a green empty list.
        let err = collect_names(&[dir.to_path_buf()]).expect_err("invalid profile must not be skipped");
        assert_eq!(err.code(), "profiles-unreadable", "{err}");
        assert!(err.to_string().contains("broken.json"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unreadable_file_degrades_to_a_warning() {
        let healthy = temp_dir("degrade-healthy");
        let broken = temp_dir("degrade-broken");
        std::fs::write(healthy.join("x.json"), VALID).unwrap();
        std::fs::write(broken.join("broken.json"), "{").unwrap();
        let report = collect_names_report(&[healthy.to_path_buf(), broken.to_path_buf()])
            .expect("a bad lower-priority source must not fail the listing");
        assert_eq!(report.names, vec!["x".to_string()]);
        assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
        assert_eq!(report.warnings[0].dir, broken.display().to_string());
        assert_eq!(report.warnings[0].file.as_deref(), Some("broken.json"));
        let _ = std::fs::remove_dir_all(&healthy);
        let _ = std::fs::remove_dir_all(&broken);
    }

    fn chmod_dir(dir: &std::path::Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    /// S2-R: a directory-level error (unreadable source) degrades to one
    /// warning with `file = None`; healthy sources still list.
    #[test]
    fn unreadable_directory_degrades_to_a_warning() {
        let healthy = temp_dir("dir-degrade-healthy");
        std::fs::write(healthy.join("x.json"), VALID).unwrap();
        let bad = temp_dir("dir-degrade-bad");
        std::fs::write(bad.join("y.json"), VALID).unwrap();
        chmod_dir(&bad, 0o000);
        if std::fs::read_dir(&bad).is_ok() {
            // Running as root: mode 000 does not deny access, so this test
            // cannot exercise the branch here.  The integration test under an
            // unprivileged uid covers it.
            chmod_dir(&bad, 0o755);
            let _ = std::fs::remove_dir_all(&healthy);
            let _ = std::fs::remove_dir_all(&bad);
            return;
        }
        let report = collect_names_report(&[healthy.to_path_buf(), bad.to_path_buf()])
            .expect("an unreadable directory must not fail the whole listing");
        assert_eq!(report.names, vec!["x".to_string()]);
        assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
        assert_eq!(report.warnings[0].dir, bad.display().to_string());
        assert_eq!(report.warnings[0].file, None);
        assert!(!report.warnings[0].reason.is_empty());
        chmod_dir(&bad, 0o755);
        let _ = std::fs::remove_dir_all(&healthy);
        let _ = std::fs::remove_dir_all(&bad);
    }

    /// S2-R: when no source yields a readable profile, directory-level
    /// warnings still become a hard `profiles-unreadable` naming the first
    /// bad source (never an empty rc=0 list).
    #[test]
    fn all_unreadable_directories_are_profiles_unreadable() {
        let bad = temp_dir("dir-all-bad");
        std::fs::write(bad.join("y.json"), VALID).unwrap();
        chmod_dir(&bad, 0o000);
        if std::fs::read_dir(&bad).is_ok() {
            chmod_dir(&bad, 0o755);
            let _ = std::fs::remove_dir_all(&bad);
            return;
        }
        let err = collect_names(&[bad.to_path_buf()]).expect_err("no readable source must fail");
        assert_eq!(err.code(), "profiles-unreadable", "{err}");
        assert!(err.to_string().contains(&bad.display().to_string()), "{err}");
        chmod_dir(&bad, 0o755);
        let _ = std::fs::remove_dir_all(&bad);
    }

    #[test]
    fn non_directory_source_degrades_to_a_warning() {
        let healthy = temp_dir("nondir-healthy");
        std::fs::write(healthy.join("x.json"), VALID).unwrap();
        let bogus_parent = temp_dir("nondir-bogus");
        let bogus = bogus_parent.join("not-a-dir.json");
        std::fs::write(&bogus, VALID).unwrap();
        let report = collect_names_report(&[healthy.to_path_buf(), bogus.clone()])
            .expect("a non-directory source must not fail the listing");
        assert_eq!(report.names, vec!["x".to_string()]);
        assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
        assert_eq!(report.warnings[0].file, None);
        assert!(report.warnings[0].reason.contains("not a directory"));
        if let Some(parent) = bogus.parent() {
            let _ = std::fs::remove_dir_all(parent);
        }
        let _ = std::fs::remove_dir_all(&healthy);
    }

    /// S2-R: a non-UTF-8 file name is a directory-level problem, not a hard
    /// failure: report it with `file = None` and keep the healthy profiles.
    #[test]
    fn non_utf8_file_name_degrades_to_a_warning() {
        use std::os::unix::ffi::OsStrExt;
        let dir = temp_dir("nonutf8");
        std::fs::write(dir.join("x.json"), VALID).unwrap();
        let name = std::ffi::OsStr::from_bytes(b"bad-\xff.json");
        std::fs::write(dir.join(name), VALID).unwrap();
        let report = collect_names_report(&[dir.to_path_buf()])
            .expect("a non-UTF-8 file name must not fail the listing");
        assert_eq!(report.names, vec!["x".to_string()]);
        assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
        assert_eq!(report.warnings[0].file, None);
        assert!(
            report.warnings[0].reason.contains("not valid UTF-8"),
            "{}",
            report.warnings[0].reason
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unmarked_ancestors_are_skipped_not_searched() {
        let root = temp_dir("ancestor");
        // Planted `config/profiles` without the checkout or pack markers is
        // exactly the hijack shape: it must be refused and reported.
        let unmarked = root.join("unmarked");
        std::fs::create_dir_all(unmarked.join("config/profiles")).unwrap();
        let (dirs, skipped) = ancestor_profile_dirs(&[unmarked.clone()]);
        assert!(dirs.is_empty(), "{dirs:?}");
        assert_eq!(
            skipped,
            vec![SkippedSource {
                dir: unmarked.join("config/profiles"),
                reason: "unmarked",
            }]
        );

        // A development checkout is accepted.
        let dev = root.join("dev");
        std::fs::create_dir_all(dev.join("config/profiles")).unwrap();
        std::fs::write(dev.join("Cargo.toml"), "[workspace]").unwrap();
        let (dirs, skipped) = ancestor_profile_dirs(&[dev.clone()]);
        assert_eq!(
            dirs,
            vec![
                dev.join("config/profiles"),
                dev.join("lib/hapsim/config/profiles")
            ]
        );
        assert!(skipped.is_empty(), "{skipped:?}");

        // An installed pack is accepted when both pack markers exist.
        let pack = root.join("pack");
        std::fs::create_dir_all(pack.join("host")).unwrap();
        std::fs::create_dir_all(pack.join("sysroot")).unwrap();
        std::fs::create_dir_all(pack.join("lib/hapsim/config/profiles")).unwrap();
        let (dirs, skipped) = ancestor_profile_dirs(&[pack.clone()]);
        assert!(
            dirs.contains(&pack.join("lib/hapsim/config/profiles")),
            "{dirs:?}"
        );
        assert!(skipped.is_empty(), "{skipped:?}");

        // One marker is not enough (host/ without sysroot/).
        let half = root.join("half");
        std::fs::create_dir_all(half.join("host")).unwrap();
        std::fs::create_dir_all(half.join("config/profiles")).unwrap();
        let (dirs, skipped) = ancestor_profile_dirs(&[half.clone()]);
        assert!(dirs.is_empty(), "{dirs:?}");
        assert_eq!(
            skipped,
            vec![SkippedSource {
                dir: half.join("config/profiles"),
                reason: "unmarked",
            }]
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    /// A marked ancestor does not vouch for the candidate directory itself:
    /// a 0777 `<ancestor>/config/profiles` is refused even when the ancestor
    /// is 0755 and marked.
    #[test]
    fn world_writable_candidate_under_a_marked_ancestor_is_refused() {
        let root = temp_dir("ww-candidate");
        let dev = root.join("dev");
        std::fs::create_dir_all(dev.join("config/profiles")).unwrap();
        std::fs::write(dev.join("Cargo.toml"), "[workspace]").unwrap();
        chmod_dir(&dev.join("config/profiles"), 0o777);
        let (dirs, skipped) = ancestor_profile_dirs(&[dev.clone()]);
        let candidate = dev.join("config/profiles");
        assert!(!dirs.contains(&candidate), "{dirs:?}");
        assert!(
            skipped
                .iter()
                .any(|s| s.dir == candidate && s.reason == "world-writable"),
            "{skipped:?}"
        );
    }

    /// V4: the implicit `HAPSIM_HOME` sources are checked for world-writable
    /// directories; the explicit `HAPSIM_PROFILES` path is not routed through
    /// this helper at all, so it stays trusted.
    #[test]
    fn world_writable_home_sources_are_refused() {
        let root = temp_dir("home-ww");

        // 0755 pack: accepted.
        let home = root.join("home-ok");
        let pack = home.join("packs/0.1.0/hapsim");
        let source = pack.join("lib/hapsim/config/profiles");
        std::fs::create_dir_all(&source).unwrap();
        let (dirs, skipped, _) = home_profile_dirs(&home);
        assert!(dirs.contains(&source), "{dirs:?}");
        assert!(skipped.is_empty(), "{skipped:?}");

        // World-writable glob entry (`packs/*`): its sources are refused.
        let entry = home.join("packs/0.1.0");
        chmod_dir(&entry, 0o777);
        let (dirs, skipped, _) = home_profile_dirs(&home);
        assert!(!dirs.contains(&source), "{dirs:?}");
        assert!(
            skipped
                .iter()
                .any(|s| s.dir == source && s.reason == "world-writable"),
            "{skipped:?}"
        );

        // World-writable `<home>/profiles`: refused, reported.
        let home2 = root.join("home-ww-profiles");
        let profiles = home2.join("profiles");
        std::fs::create_dir_all(&profiles).unwrap();
        chmod_dir(&profiles, 0o777);
        let (dirs, skipped, _) = home_profile_dirs(&home2);
        assert!(dirs.is_empty(), "{dirs:?}");
        assert_eq!(
            skipped,
            vec![SkippedSource {
                dir: profiles,
                reason: "world-writable",
            }]
        );

        chmod_dir(&entry, 0o755);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn install_version(home: &Path, version: &str) -> PathBuf {
        let source = home
            .join("packs")
            .join(version)
            .join("hapsim/lib/hapsim/config/profiles");
        std::fs::create_dir_all(&source).unwrap();
        source
    }

    /// O1: the highest parsable version wins; `0.10.0` beats `0.9.0`; a
    /// non-version name sorts after every version and ties are stable.
    #[test]
    fn pack_versions_sort_highest_first() {
        let root = temp_dir("version-order");
        install_version(&root, "0.1.0");
        install_version(&root, "0.2.0");
        let (dirs, _, _) = home_profile_dirs(&root);
        assert!(
            dirs[0].starts_with(root.join("packs/0.2.0")),
            "0.2.0 must win over 0.1.0: {dirs:?}"
        );

        let root = temp_dir("version-numeric");
        install_version(&root, "0.9.0");
        install_version(&root, "0.10.0");
        let (dirs, _, _) = home_profile_dirs(&root);
        assert!(
            dirs[0].starts_with(root.join("packs/0.10.0")),
            "0.10.0 must win over 0.9.0 (numeric, not lexical): {dirs:?}"
        );

        let root = temp_dir("version-latest");
        install_version(&root, "latest");
        install_version(&root, "0.1.0");
        let (dirs, _, _) = home_profile_dirs(&root);
        assert!(
            dirs[0].starts_with(root.join("packs/0.1.0")),
            "a parsable version must beat 'latest': {dirs:?}"
        );

        // Equal numeric versions: the smaller name comes first, stably.
        let root = temp_dir("version-tie");
        install_version(&root, "0.1.0");
        install_version(&root, "0.1.0-rc1");
        let (first, _, _) = home_profile_dirs(&root);
        let (second, _, _) = home_profile_dirs(&root);
        assert!(first[0].starts_with(root.join("packs/0.1.0/")), "{first:?}");
        assert_eq!(first, second, "version ordering must be stable");
    }

    /// W-C: both the resolved pack directory (`<packs>/<ver>/hapsim`) and
    /// the candidate profile directory itself are checked independently of
    /// the glob entry.  This pins mutations that drop either check.
    #[test]
    fn world_writable_installed_pack_dir_and_candidate_are_refused() {
        let home = temp_dir("ww-packdir");
        let source = install_version(&home, "0.1.0");
        let pack = home.join("packs/0.1.0/hapsim");
        // Glob entry `packs/0.1.0` stays 0755; only the pack dir is 0777.
        chmod_dir(&pack, 0o777);
        let (dirs, skipped, _) = home_profile_dirs(&home);
        assert!(!dirs.contains(&source), "{dirs:?}");
        assert!(
            skipped
                .iter()
                .any(|s| s.dir == source && s.reason == "world-writable"),
            "the pack directory itself must be checked: {skipped:?}"
        );

        chmod_dir(&pack, 0o755);
        // Candidate profile directory itself 0777, every ancestor 0755.
        chmod_dir(&source, 0o777);
        let (dirs, skipped, _) = home_profile_dirs(&home);
        assert!(!dirs.contains(&source), "{dirs:?}");
        assert!(
            skipped
                .iter()
                .any(|s| s.dir == source && s.reason == "world-writable"),
            "the candidate directory itself must be checked: {skipped:?}"
        );
        chmod_dir(&source, 0o755);
    }

    /// Y1: the walk from a candidate reaches the filesystem root even through
    /// the pack's own interior.  A 0777 non-sticky `lib/` (nested layout) or
    /// `config/` (flat layout) between the pack root and the profiles
    /// directory refuses the source as `world-writable-ancestor`; restoring
    /// 0755 makes the same layout usable again.
    #[test]
    fn world_writable_pack_intermediate_dirs_refuse_the_source() {
        // Nested DESIGN §6.2 layout: only `<pack>/lib` is world-writable.
        let home = temp_dir("ww-pack-lib");
        let nested = install_version(&home, "0.1.0");
        let nested_pack = home.join("packs/0.1.0/hapsim");
        chmod_dir(&nested_pack.join("lib"), 0o777);
        let (dirs, skipped, _) = home_profile_dirs(&home);
        assert!(!dirs.contains(&nested), "{dirs:?}");
        assert!(
            skipped
                .iter()
                .any(|s| s.dir == nested && s.reason == "world-writable-ancestor"),
            "the intermediate <pack>/lib was not walked: {skipped:?}"
        );
        chmod_dir(&nested_pack.join("lib"), 0o755);
        let (dirs, skipped, _) = home_profile_dirs(&home);
        assert!(dirs.contains(&nested), "{dirs:?}");
        assert!(skipped.is_empty(), "{skipped:?}");

        // Flat layout: only `<pack>/config` is world-writable.
        let home = temp_dir("ww-pack-config");
        let flat = home.join("packs/0.1.0/hapsim/config/profiles");
        std::fs::create_dir_all(&flat).unwrap();
        let flat_pack = home.join("packs/0.1.0/hapsim");
        chmod_dir(&flat_pack.join("config"), 0o777);
        let (dirs, skipped, _) = home_profile_dirs(&home);
        assert!(!dirs.contains(&flat), "{dirs:?}");
        assert!(
            skipped
                .iter()
                .any(|s| s.dir == flat && s.reason == "world-writable-ancestor"),
            "the intermediate <pack>/config was not walked: {skipped:?}"
        );
        chmod_dir(&flat_pack.join("config"), 0o755);
        let (dirs, skipped, _) = home_profile_dirs(&home);
        assert!(dirs.contains(&flat), "{dirs:?}");
        assert!(skipped.is_empty(), "{skipped:?}");
    }

    /// W-B/W-D: `<home>/packs` and `<home>` are ancestors of the implicit
    /// sources, so a plain 0777 one refuses the source; sticky is exempt (see
    /// the dscore unit test).
    #[test]
    fn world_writable_home_ancestors_refuse_implicit_sources() {
        let root = temp_dir("home-ancestors");
        let home = root.join("home");
        let source = install_version(&home, "0.1.0");
        chmod_dir(&home.join("packs"), 0o777);
        let (dirs, skipped, _) = home_profile_dirs(&home);
        assert!(!dirs.contains(&source), "{dirs:?}");
        assert!(
            skipped
                .iter()
                .any(|s| s.dir == source && s.reason == "world-writable-ancestor"),
            "{skipped:?}"
        );

        chmod_dir(&home.join("packs"), 0o755);
        let profiles = home.join("profiles");
        std::fs::create_dir_all(&profiles).unwrap();
        chmod_dir(&home, 0o777);
        let (dirs, skipped, _) = home_profile_dirs(&home);
        assert!(!dirs.contains(&profiles), "{dirs:?}");
        assert!(
            skipped
                .iter()
                .any(|s| s.dir == profiles && s.reason == "world-writable-ancestor"),
            "{skipped:?}"
        );
        chmod_dir(&home, 0o755);
    }

    /// Sticky 1777 containers only prevent replacing entries, not adding
    /// them.  A source enumerated from such a container is still adopted
    /// (exit code unchanged) but reported as `sticky-listing-source`:
    /// `<home>/packs` for a `<home>/packs/<version>` entry and `<home>` for
    /// `<home>/profiles`.  Members below the entry are not covered.
    #[test]
    fn sticky_world_writable_containers_report_but_keep_sources() {
        let root = temp_dir("sticky-listing");
        let home = root.join("home");
        let source = install_version(&home, "0.1.0");
        let entry = home.join("packs/0.1.0");
        let packs = home.join("packs");
        chmod_dir(&packs, 0o1777);

        let (dirs, skipped, sticky) = home_profile_dirs(&home);
        assert!(skipped.is_empty(), "{skipped:?}");
        assert!(
            dirs.contains(&source),
            "a sticky container must not refuse the source: {dirs:?}"
        );
        assert_eq!(
            sticky,
            vec![StickySource {
                dir: entry.clone(),
                parent: packs.clone(),
            }],
            "a 1777 <home>/packs must warn once per enumerated entry"
        );

        // A non-sticky 0777 container is refused by the ancestor rule, so
        // there is no adopted source to warn about.
        chmod_dir(&packs, 0o777);
        let (dirs, skipped, sticky) = home_profile_dirs(&home);
        assert!(!dirs.contains(&source), "{dirs:?}");
        assert!(sticky.is_empty(), "{sticky:?}");
        assert!(
            skipped
                .iter()
                .any(|s| s.dir == source && s.reason == "world-writable-ancestor"),
            "{skipped:?}"
        );

        // `<home>/profiles` is enumerated from `<home>` itself.
        chmod_dir(&packs, 0o755);
        let profiles = home.join("profiles");
        std::fs::create_dir_all(&profiles).unwrap();
        chmod_dir(&home, 0o1777);
        let (dirs, skipped, sticky) = home_profile_dirs(&home);
        assert!(skipped.is_empty(), "{skipped:?}");
        assert!(dirs.contains(&profiles), "{dirs:?}");
        assert_eq!(
            sticky,
            vec![StickySource {
                dir: profiles.clone(),
                parent: home.clone(),
            }],
            "a 1777 <home> must warn for the enumerated profiles directory"
        );
        chmod_dir(&home, 0o755);
    }

    #[test]
    fn directory_path_that_is_a_file_is_unreadable() {
        let dir = temp_dir("file");
        let file = dir.join("profiles");
        std::fs::write(&file, VALID).unwrap();
        let err = collect_names(&[file]).expect_err("a file is not a profile directory");
        assert_eq!(err.code(), "profiles-unreadable", "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lists_and_deduplicates_valid_profiles() {
        let dir = temp_dir("valid");
        std::fs::write(dir.join("x.json"), VALID).unwrap();
        std::fs::write(dir.join("notes.txt"), "ignored").unwrap();
        let names = collect_names(&[dir.to_path_buf()]).expect("valid profile lists");
        assert_eq!(names, vec!["x".to_string()]);
        let n = collect_names(&[dir.to_path_buf(), dir.to_path_buf()]).expect("duplicate dirs still list");
        assert_eq!(n, vec!["x".to_string()], "duplicate directories must not duplicate names");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_bad_values() {
        let base = r#"{"name":"x","deviceType":"phone","width":0,"height":100,"densityDpi":420}"#;
        assert!(Profile::parse(base, "test").is_err());
        let unknown =
            r#"{"name":"x","deviceType":"toaster","width":100,"height":100,"densityDpi":420}"#;
        assert!(Profile::parse(unknown, "test").is_err());
        let ok = r#"{"name":"x","deviceType":"phone","width":100,"height":100,"densityDpi":420}"#;
        assert!(Profile::parse(ok, "test").is_ok());
    }

    #[test]
    fn serializes_back_to_json() {
        let phone = Profile::load("phone").unwrap();
        let text = json::to_string(&phone.to_json());
        let again = Profile::parse(&text, "roundtrip").unwrap();
        assert_eq!(phone, again);
    }

    #[test]
    fn derives_params() {
        let p = Profile::load("phone").unwrap();
        assert_eq!(
            p.enabled_sensors(),
            vec!["accelerometer", "gyroscope", "light"]
        );
        assert!(p.location_fix().unwrap().starts_with("37.4220,-122.0841"));
        let desktop = Profile::load("2in1").unwrap();
        assert!(!desktop
            .enabled_sensors()
            .contains(&"accelerometer".to_string()));
    }
}
