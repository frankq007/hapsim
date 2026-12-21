//! Device profiles (DESIGN §9.1).
//!
//! A profile is the only source of device facts for the launcher: display
//! size/density, locale, colour mode, input devices, sensors, location and
//! camera.  `hapsim run --config-only` renders it into `launcher.conf`
//! `param =` lines.
//!
//! Profiles are looked up by name in `config/profiles` (development) or
//! `$HAPSIM_HOME/profiles`; `--profile` also accepts a path to a JSON file.

pub mod json;

use std::collections::BTreeMap;
use std::env;
use std::path::PathBuf;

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
        let path = locate(spec)?;
        let text = hapsim_dscore::read_to_string(&path)?;
        Profile::parse(&text, &path.display().to_string())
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

/// Directories searched for `--profile NAME`, in order.
pub fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(list) = env::var_os("HAPSIM_PROFILES") {
        for part in env::split_paths(&list) {
            if !part.as_os_str().is_empty() {
                dirs.push(part);
            }
        }
    }
    if let Some(root) = hapsim_dscore::dev_repo_root() {
        dirs.push(root.join("config/profiles"));
    }
    if let Ok(root) = hapsim_dscore::data_root() {
        dirs.push(root.join("profiles"));
    }
    dirs
}

/// Resolve a profile name or path.
pub fn locate(spec: &str) -> Result<PathBuf> {
    if spec.is_empty() {
        return Err(Error::usage("--profile needs a name or a JSON path"));
    }
    let looks_like_path = spec.contains('/') || spec.ends_with(".json");
    let candidates: Vec<PathBuf> = if looks_like_path {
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

/// Profile names available on disk, sorted and de-duplicated.
pub fn list_names() -> Vec<String> {
    let mut names = Vec::new();
    for dir in search_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                if !names.iter().any(|n| n == stem) {
                    names.push(stem.to_string());
                }
            }
        }
    }
    names.sort();
    names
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
    for name in list_names() {
        out.push(Profile::load(&name)?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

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
