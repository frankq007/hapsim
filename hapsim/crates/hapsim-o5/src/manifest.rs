//! O5 recording manifest: typed, deterministic, and fail-closed.
//!
//! `manifest.json` is the byte-stable identity of a recording (DESIGN §P7-A
//! §1.5/§3.2).  The writer serializes sorted keys through
//! [`hapsim_profile::json::Json`] (a `BTreeMap`), so two runs in the same
//! environment produce identical bytes.  The reader validates every field
//! against the limits in the approved design and never derives a path from an
//! unchecked string.

use std::collections::BTreeMap;

use hapsim_profile::json::{self, Json};

use crate::{O5Error, FRAME_ORDER, INPUT_INVALID, MANIFEST_INVALID};

/// One step's normalized frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameRef {
    pub path: String,
    pub sha256: String,
    pub width: u32,
    pub height: u32,
    pub crop: [i64; 4],
    pub mask_rects: Vec<[i64; 4]>,
}

/// One step's UITree pair.  `raw_sha256` is optional: a real recording leaves
/// it out because the raw dump carries a volatile window id (and therefore a
/// different `hashcode`/`hierarchy`), while `manifest.json` must be
/// byte-identical across two runs.  The canonical sha is always present.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRef {
    pub raw: String,
    pub raw_sha256: Option<String>,
    pub canon: String,
    pub canon_sha256: String,
}

/// One step's log slice (optional in a slim committed fixture).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogRef {
    pub path: String,
    pub sha256: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub seq: u32,
    pub id: String,
    pub frame: FrameRef,
    pub uitree: TreeRef,
    pub log: Option<LogRef>,
    /// `seq` values in `input/events.json` applied after this step.
    pub inputs: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub seq: u32,
    /// `click`, `swipe` or `key`.
    pub kind: String,
    pub id: Option<String>,
    pub x: i64,
    pub y: i64,
    /// Swipe end point (P7-B).  Absent for click/key events.
    pub x2: Option<i64>,
    pub y2: Option<i64>,
    pub duration_ms: u64,
    /// Swipe velocity (`uitest uiInput swipe`'s 5th argument, 200..=40000).
    /// Absent for click/key events.
    pub velocity: Option<u64>,
    /// The step whose stable tree this input acted on.
    pub step_id: String,
    /// Canonical sha of that step's tree (binds "where" to "what was shown").
    pub canon_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputEvents {
    pub events: Vec<Event>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageRef {
    pub api_version: String,
    pub abi: String,
    pub version: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Environment {
    pub emulator: String,
    pub hdc: String,
    pub uitest: String,
    pub sign_tool: String,
    pub system_image: ImageRef,
    pub profile_path: String,
    pub profile_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub bundle: String,
    pub module: String,
    pub ability: String,
    pub hap_sha256: String,
    pub hap_size: u64,
    pub environment: Environment,
    pub record_script_path: String,
    pub record_script_sha256: String,
    pub device_size: [i64; 2],
    pub mask_rects: Vec<[i64; 4]>,
    pub steps: Vec<Step>,
    pub inputs_path: String,
    pub inputs_sha256: String,
    pub final_canon_sha256: String,
    pub final_frame_sha256: String,
}

pub const MANIFEST_MAX_BYTES: usize = 1024 * 1024;
pub const MAX_STEPS: usize = 4096;
pub const MAX_EVENTS: usize = 4096;
pub const LOG_MAX_BYTES: usize = 4 * 1024 * 1024;
pub const LOG_MAX_LINES: usize = 20_000;
pub const MAX_DECODED_BYTES: usize = 256 * 1024 * 1024;
pub const TREE_MAX_BYTES: usize = 1024 * 1024;
/// `SHA256SUMS` itself: 1 MiB and 4096 lines, refused before it is parsed.
pub const SHA256SUMS_MAX_BYTES: usize = 1024 * 1024;
pub const SHA256SUMS_MAX_LINES: usize = 4096;
/// A listed path the manifest does not declare is bounded generically; the
/// whole list is also bounded in aggregate, both judged before any read.
pub const ASSET_MAX_BYTES: usize = 16 * 1024 * 1024;
pub const SHA256SUMS_MAX_TOTAL_BYTES: usize = 64 * 1024 * 1024;

const MANIFEST_KIND: &str = "hapsim-o5-recording";
const INPUT_KIND: &str = "hapsim-o5-input";

fn invalid(detail: impl Into<String>) -> O5Error {
    O5Error::invalid(MANIFEST_INVALID, detail)
}

fn req_obj<'a>(obj: &'a BTreeMap<String, Json>, key: &str) -> Result<&'a BTreeMap<String, Json>, O5Error> {
    obj.get(key)
        .and_then(Json::as_obj)
        .ok_or_else(|| invalid(format!("missing object '{key}'")))
}

fn req_arr<'a>(obj: &'a BTreeMap<String, Json>, key: &str) -> Result<&'a [Json], O5Error> {
    obj.get(key)
        .and_then(Json::as_arr)
        .ok_or_else(|| invalid(format!("missing array '{key}'")))
}

fn req_str<'a>(obj: &'a BTreeMap<String, Json>, key: &str) -> Result<&'a str, O5Error> {
    obj.get(key)
        .and_then(Json::as_str)
        .ok_or_else(|| invalid(format!("missing string '{key}'")))
}

fn req_u64(obj: &BTreeMap<String, Json>, key: &str) -> Result<u64, O5Error> {
    let n = obj
        .get(key)
        .and_then(Json::as_f64)
        .ok_or_else(|| invalid(format!("missing number '{key}'")))?;
    if !n.is_finite() || n < 0.0 || n.fract() != 0.0 || n > u64::MAX as f64 {
        return Err(invalid(format!("'{key}' is not a non-negative integer")));
    }
    Ok(n as u64)
}

fn req_u32(obj: &BTreeMap<String, Json>, key: &str) -> Result<u32, O5Error> {
    let n = req_u64(obj, key)?;
    u32::try_from(n).map_err(|_| invalid(format!("'{key}' is out of range")))
}

fn req_i64(obj: &BTreeMap<String, Json>, key: &str) -> Result<i64, O5Error> {
    let n = obj
        .get(key)
        .and_then(Json::as_f64)
        .ok_or_else(|| invalid(format!("missing number '{key}'")))?;
    if !n.is_finite() || n.fract() != 0.0 || n < i64::MIN as f64 || n > i64::MAX as f64 {
        return Err(invalid(format!("'{key}' is not an integer")));
    }
    Ok(n as i64)
}

fn hex64(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn safe_component(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn rect(value: &Json) -> Result<[i64; 4], O5Error> {
    let items = value.as_arr().ok_or_else(|| invalid("rectangle is not an array"))?;
    if items.len() != 4 {
        return Err(invalid("rectangle must have four coordinates"));
    }
    let mut out = [0i64; 4];
    for (slot, item) in out.iter_mut().zip(items) {
        let n = item
            .as_f64()
            .ok_or_else(|| invalid("rectangle coordinate is not a number"))?;
        if !n.is_finite() || n.fract() != 0.0 || n < 0.0 || n > i64::MAX as f64 {
            return Err(invalid("rectangle coordinate is not a non-negative integer"));
        }
        *slot = n as i64;
    }
    if out[2] < out[0] || out[3] < out[1] {
        return Err(invalid("rectangle is inverted"));
    }
    Ok(out)
}

fn rects(obj: &BTreeMap<String, Json>, key: &str) -> Result<Vec<[i64; 4]>, O5Error> {
    req_arr(obj, key)?.iter().map(rect).collect()
}

impl Manifest {
    /// Parse and validate `manifest.json`.  `bytes` must already be capped by
    /// the caller at [`MANIFEST_MAX_BYTES`].
    pub fn parse(bytes: &[u8]) -> Result<Manifest, O5Error> {
        if bytes.len() > MANIFEST_MAX_BYTES {
            return Err(invalid(format!(
                "manifest is {} bytes (limit {MANIFEST_MAX_BYTES})",
                bytes.len()
            )));
        }
        let text = std::str::from_utf8(bytes).map_err(|_| invalid("manifest is not UTF-8"))?;
        let parsed = json::parse(text).map_err(|err| invalid(format!("manifest JSON: {err}")))?;
        let obj = parsed
            .as_obj()
            .ok_or_else(|| invalid("manifest is not an object"))?;
        if req_u64(obj, "schemaVersion")? != 1 {
            return Err(invalid("schemaVersion must be 1"));
        }
        if req_str(obj, "kind")? != MANIFEST_KIND {
            return Err(invalid(format!("kind must be {MANIFEST_KIND}")));
        }
        let bundle = req_str(obj, "bundle")?.to_string();
        let module = req_str(obj, "module")?.to_string();
        let ability = req_str(obj, "ability")?.to_string();
        for (name, value) in [("bundle", &bundle), ("module", &module), ("ability", &ability)] {
            if !safe_component(value) {
                return Err(invalid(format!("{name} is not a token")));
            }
        }

        let hap = req_obj(obj, "hap")?;
        let hap_sha256 = req_str(hap, "sha256")?.to_string();
        if !hex64(&hap_sha256) {
            return Err(invalid("hap.sha256 is not a lowercase SHA-256"));
        }
        let hap_size = req_u64(hap, "size")?;

        let env = req_obj(obj, "environment")?;
        let image = req_obj(env, "systemImage")?;
        let environment = Environment {
            emulator: req_str(env, "emulator")?.to_string(),
            hdc: req_str(env, "hdc")?.to_string(),
            uitest: req_str(env, "uitest")?.to_string(),
            sign_tool: req_str(env, "signTool")?.to_string(),
            system_image: ImageRef {
                api_version: req_str(image, "apiVersion")?.to_string(),
                abi: req_str(image, "abi")?.to_string(),
                version: req_str(image, "version")?.to_string(),
                sha256: req_str(image, "sha256")?.to_string(),
            },
            profile_path: req_str(env, "profilePath")?.to_string(),
            profile_sha256: req_str(env, "profileSha256")?.to_string(),
        };

        let script = req_obj(obj, "recordScript")?;
        let record_script_path = req_str(script, "path")?.to_string();
        let record_script_sha256 = req_str(script, "sha256")?.to_string();
        if !hex64(&record_script_sha256) {
            return Err(invalid("recordScript.sha256 is not a lowercase SHA-256"));
        }

        let device_size = req_arr(obj, "deviceSize")?;
        if device_size.len() != 2 {
            return Err(invalid("deviceSize must have two entries"));
        }
        let mut size = [0i64; 2];
        for (slot, item) in size.iter_mut().zip(device_size) {
            let n = item
                .as_f64()
                .ok_or_else(|| invalid("deviceSize entry is not a number"))?;
            if !n.is_finite() || n.fract() != 0.0 || n <= 0.0 || n > i64::MAX as f64 {
                return Err(invalid("deviceSize entry is not a positive integer"));
            }
            *slot = n as i64;
        }
        let mask_rects = rects(obj, "maskRects")?;

        let step_items = req_arr(obj, "steps")?;
        if step_items.is_empty() || step_items.len() > MAX_STEPS {
            return Err(invalid(format!(
                "steps must be 1..={MAX_STEPS}, got {}",
                step_items.len()
            )));
        }
        let mut steps = Vec::with_capacity(step_items.len());
        for (index, item) in step_items.iter().enumerate() {
            let want_seq = (index + 1) as u32;
            let step_obj = item
                .as_obj()
                .ok_or_else(|| invalid(format!("step {want_seq} is not an object")))?;
            let seq = req_u32(step_obj, "seq")?;
            if seq != want_seq {
                return Err(O5Error::invalid(
                    FRAME_ORDER,
                    format!("step order: expected seq {want_seq}, got {seq}"),
                ));
            }
            let id = req_str(step_obj, "id")?.to_string();
            if !safe_component(&id) {
                return Err(invalid(format!("step {seq} id is not a safe token")));
            }
            let frame_obj = req_obj(step_obj, "frame")?;
            let frame = FrameRef {
                path: req_str(frame_obj, "path")?.to_string(),
                sha256: req_str(frame_obj, "sha256")?.to_string(),
                width: req_u32(frame_obj, "w")?,
                height: req_u32(frame_obj, "h")?,
                crop: rect(
                    frame_obj
                        .get("crop")
                        .ok_or_else(|| invalid(format!("step {seq} frame.crop missing")))?,
                )?,
                mask_rects: rects(frame_obj, "maskRects")?,
            };
            if !hex64(&frame.sha256) {
                return Err(invalid(format!("step {seq} frame.sha256 is not a SHA-256")));
            }
            let tree_obj = req_obj(step_obj, "uitree")?;
            let raw_sha256 = match tree_obj.get("rawSha256") {
                None | Some(Json::Null) => None,
                Some(_) => Some(req_str(tree_obj, "rawSha256")?.to_string()),
            };
            let uitree = TreeRef {
                raw: req_str(tree_obj, "raw")?.to_string(),
                raw_sha256,
                canon: req_str(tree_obj, "canon")?.to_string(),
                canon_sha256: req_str(tree_obj, "canonSha256")?.to_string(),
            };
            if uitree
                .raw_sha256
                .as_deref()
                .is_some_and(|sha| !hex64(sha))
                || !hex64(&uitree.canon_sha256)
            {
                return Err(invalid(format!("step {seq} uitree sha is not a SHA-256")));
            }
            let log = match step_obj.get("log") {
                None | Some(Json::Null) => None,
                Some(value) => {
                    let obj = value
                        .as_obj()
                        .ok_or_else(|| invalid(format!("step {seq} log is not an object")))?;
                    let log = LogRef {
                        path: req_str(obj, "path")?.to_string(),
                        sha256: req_str(obj, "sha256")?.to_string(),
                        truncated: obj
                            .get("truncated")
                            .and_then(Json::as_bool)
                            .ok_or_else(|| invalid(format!("step {seq} log.truncated missing")))?,
                    };
                    if !hex64(&log.sha256) {
                        return Err(invalid(format!("step {seq} log.sha256 is not a SHA-256")));
                    }
                    Some(log)
                }
            };
            let inputs = match step_obj.get("inputs") {
                None => Vec::new(),
                Some(value) => {
                    let items = value
                        .as_arr()
                        .ok_or_else(|| invalid(format!("step {seq} inputs is not an array")))?;
                    let mut out = Vec::with_capacity(items.len());
                    for item in items {
                        let n = item
                            .as_f64()
                            .ok_or_else(|| invalid("input reference is not a number"))?;
                        if !n.is_finite() || n.fract() != 0.0 || n < 1.0 || n > u32::MAX as f64 {
                            return Err(invalid("input reference is not a positive integer"));
                        }
                        out.push(n as u32);
                    }
                    out
                }
            };
            steps.push(Step {
                seq,
                id,
                frame,
                uitree,
                log,
                inputs,
            });
        }

        let input_obj = req_obj(obj, "inputs")?;
        let inputs_path = req_str(input_obj, "path")?.to_string();
        let inputs_sha256 = req_str(input_obj, "sha256")?.to_string();
        if !hex64(&inputs_sha256) {
            return Err(invalid("inputs.sha256 is not a lowercase SHA-256"));
        }

        let final_obj = req_obj(obj, "finalState")?;
        let final_canon_sha256 = req_str(final_obj, "canonSha256")?.to_string();
        let final_frame_sha256 = req_str(final_obj, "frameSha256")?.to_string();
        if !hex64(&final_canon_sha256) || !hex64(&final_frame_sha256) {
            return Err(invalid("finalState sha is not a lowercase SHA-256"));
        }

        // The manifest may declare limits, but they can only confirm the hard
        // caps; they can never relax them.
        if let Some(limits) = obj.get("limits").and_then(Json::as_obj) {
            for (key, cap) in [
                ("manifestBytes", MANIFEST_MAX_BYTES as u64),
                ("maxSteps", MAX_STEPS as u64),
                ("maxEvents", MAX_EVENTS as u64),
                ("maxDecodedBytes", MAX_DECODED_BYTES as u64),
                ("frameMaxPngBytes", crate::png::FRAME_MAX_PNG_BYTES as u64),
                ("frameMaxPixels", crate::png::FRAME_MAX_PIXELS),
                ("sha256sumsBytes", SHA256SUMS_MAX_BYTES as u64),
                ("sha256sumsLines", SHA256SUMS_MAX_LINES as u64),
                ("assetMaxBytes", ASSET_MAX_BYTES as u64),
                (
                    "sha256sumsAggregateBytes",
                    SHA256SUMS_MAX_TOTAL_BYTES as u64,
                ),
            ] {
                if let Some(value) = limits.get(key) {
                    let n = value
                        .as_f64()
                        .ok_or_else(|| invalid(format!("limits.{key} is not a number")))?;
                    if !n.is_finite() || n < 0.0 || n > cap as f64 {
                        return Err(invalid(format!("limits.{key} exceeds the hard cap")));
                    }
                }
            }
        }

        Ok(Manifest {
            bundle,
            module,
            ability,
            hap_sha256,
            hap_size,
            environment,
            record_script_path,
            record_script_sha256,
            device_size: size,
            mask_rects,
            steps,
            inputs_path,
            inputs_sha256,
            final_canon_sha256,
            final_frame_sha256,
        })
    }

    /// Byte-stable serialization: sorted keys, no timestamps.
    pub fn to_json(&self) -> Json {
        let mut root = BTreeMap::new();
        root.insert("schemaVersion".to_string(), Json::Num(1.0));
        root.insert("kind".to_string(), Json::Str(MANIFEST_KIND.to_string()));
        root.insert("bundle".to_string(), Json::Str(self.bundle.clone()));
        root.insert("module".to_string(), Json::Str(self.module.clone()));
        root.insert("ability".to_string(), Json::Str(self.ability.clone()));

        let mut hap = BTreeMap::new();
        hap.insert("sha256".to_string(), Json::Str(self.hap_sha256.clone()));
        hap.insert("size".to_string(), Json::Num(self.hap_size as f64));
        root.insert("hap".to_string(), Json::Obj(hap));

        let mut env = BTreeMap::new();
        env.insert("emulator".to_string(), Json::Str(self.environment.emulator.clone()));
        env.insert("hdc".to_string(), Json::Str(self.environment.hdc.clone()));
        env.insert("uitest".to_string(), Json::Str(self.environment.uitest.clone()));
        env.insert(
            "signTool".to_string(),
            Json::Str(self.environment.sign_tool.clone()),
        );
        let mut image = BTreeMap::new();
        image.insert(
            "apiVersion".to_string(),
            Json::Str(self.environment.system_image.api_version.clone()),
        );
        image.insert(
            "abi".to_string(),
            Json::Str(self.environment.system_image.abi.clone()),
        );
        image.insert(
            "version".to_string(),
            Json::Str(self.environment.system_image.version.clone()),
        );
        image.insert(
            "sha256".to_string(),
            Json::Str(self.environment.system_image.sha256.clone()),
        );
        env.insert("systemImage".to_string(), Json::Obj(image));
        env.insert(
            "profilePath".to_string(),
            Json::Str(self.environment.profile_path.clone()),
        );
        env.insert(
            "profileSha256".to_string(),
            Json::Str(self.environment.profile_sha256.clone()),
        );
        root.insert("environment".to_string(), Json::Obj(env));

        let mut script = BTreeMap::new();
        script.insert(
            "path".to_string(),
            Json::Str(self.record_script_path.clone()),
        );
        script.insert(
            "sha256".to_string(),
            Json::Str(self.record_script_sha256.clone()),
        );
        root.insert("recordScript".to_string(), Json::Obj(script));

        root.insert(
            "deviceSize".to_string(),
            Json::Arr(vec![
                Json::Num(self.device_size[0] as f64),
                Json::Num(self.device_size[1] as f64),
            ]),
        );
        root.insert(
            "maskRects".to_string(),
            Json::Arr(self.mask_rects.iter().map(rect_json).collect()),
        );

        let steps = self
            .steps
            .iter()
            .map(|step| {
                let mut obj = BTreeMap::new();
                obj.insert("seq".to_string(), Json::Num(step.seq as f64));
                obj.insert("id".to_string(), Json::Str(step.id.clone()));
                let mut frame = BTreeMap::new();
                frame.insert("path".to_string(), Json::Str(step.frame.path.clone()));
                frame.insert("sha256".to_string(), Json::Str(step.frame.sha256.clone()));
                frame.insert("w".to_string(), Json::Num(step.frame.width as f64));
                frame.insert("h".to_string(), Json::Num(step.frame.height as f64));
                frame.insert("crop".to_string(), rect_json(&step.frame.crop));
                frame.insert(
                    "maskRects".to_string(),
                    Json::Arr(step.frame.mask_rects.iter().map(rect_json).collect()),
                );
                obj.insert("frame".to_string(), Json::Obj(frame));
                let mut tree = BTreeMap::new();
                tree.insert("raw".to_string(), Json::Str(step.uitree.raw.clone()));
                if let Some(raw_sha256) = &step.uitree.raw_sha256 {
                    tree.insert(
                        "rawSha256".to_string(),
                        Json::Str(raw_sha256.clone()),
                    );
                }
                tree.insert("canon".to_string(), Json::Str(step.uitree.canon.clone()));
                tree.insert(
                    "canonSha256".to_string(),
                    Json::Str(step.uitree.canon_sha256.clone()),
                );
                obj.insert("uitree".to_string(), Json::Obj(tree));
                match &step.log {
                    Some(log) => {
                        let mut log_obj = BTreeMap::new();
                        log_obj.insert("path".to_string(), Json::Str(log.path.clone()));
                        log_obj.insert("sha256".to_string(), Json::Str(log.sha256.clone()));
                        log_obj.insert("truncated".to_string(), Json::Bool(log.truncated));
                        obj.insert("log".to_string(), Json::Obj(log_obj));
                    }
                    None => {
                        obj.insert("log".to_string(), Json::Null);
                    }
                }
                obj.insert(
                    "inputs".to_string(),
                    Json::Arr(step.inputs.iter().map(|n| Json::Num(*n as f64)).collect()),
                );
                Json::Obj(obj)
            })
            .collect();
        root.insert("steps".to_string(), Json::Arr(steps));

        let mut inputs = BTreeMap::new();
        inputs.insert("path".to_string(), Json::Str(self.inputs_path.clone()));
        inputs.insert("sha256".to_string(), Json::Str(self.inputs_sha256.clone()));
        root.insert("inputs".to_string(), Json::Obj(inputs));

        let mut limits = BTreeMap::new();
        limits.insert("manifestBytes".to_string(), Json::Num(MANIFEST_MAX_BYTES as f64));
        limits.insert("jsonDepth".to_string(), Json::Num(json::MAX_DEPTH as f64));
        limits.insert("jsonValues".to_string(), Json::Num(json::MAX_VALUES as f64));
        limits.insert(
            "jsonStringBytes".to_string(),
            Json::Num(json::MAX_STRING_BYTES as f64),
        );
        limits.insert("maxSteps".to_string(), Json::Num(MAX_STEPS as f64));
        limits.insert("maxEvents".to_string(), Json::Num(MAX_EVENTS as f64));
        limits.insert(
            "frameMaxPngBytes".to_string(),
            Json::Num(crate::png::FRAME_MAX_PNG_BYTES as f64),
        );
        limits.insert(
            "frameMaxDim".to_string(),
            Json::Num(crate::png::FRAME_MAX_DIM as f64),
        );
        limits.insert(
            "frameMaxPixels".to_string(),
            Json::Num(crate::png::FRAME_MAX_PIXELS as f64),
        );
        limits.insert(
            "maxDecodedBytes".to_string(),
            Json::Num(MAX_DECODED_BYTES as f64),
        );
        limits.insert(
            "sha256sumsBytes".to_string(),
            Json::Num(SHA256SUMS_MAX_BYTES as f64),
        );
        limits.insert(
            "sha256sumsLines".to_string(),
            Json::Num(SHA256SUMS_MAX_LINES as f64),
        );
        limits.insert(
            "assetMaxBytes".to_string(),
            Json::Num(ASSET_MAX_BYTES as f64),
        );
        limits.insert(
            "sha256sumsAggregateBytes".to_string(),
            Json::Num(SHA256SUMS_MAX_TOTAL_BYTES as f64),
        );
        root.insert("limits".to_string(), Json::Obj(limits));

        let mut finals = BTreeMap::new();
        finals.insert(
            "canonSha256".to_string(),
            Json::Str(self.final_canon_sha256.clone()),
        );
        finals.insert(
            "frameSha256".to_string(),
            Json::Str(self.final_frame_sha256.clone()),
        );
        root.insert("finalState".to_string(), Json::Obj(finals));
        Json::Obj(root)
    }
}

fn rect_json(rect: &[i64; 4]) -> Json {
    Json::Arr(rect.iter().map(|n| Json::Num(*n as f64)).collect())
}

impl InputEvents {
    pub fn parse(bytes: &[u8]) -> Result<InputEvents, O5Error> {
        if bytes.len() > MANIFEST_MAX_BYTES {
            return Err(invalid(format!(
                "input events are {} bytes (limit {MANIFEST_MAX_BYTES})",
                bytes.len()
            )));
        }
        let text = std::str::from_utf8(bytes).map_err(|_| invalid("input events are not UTF-8"))?;
        let parsed = json::parse(text).map_err(|err| invalid(format!("input JSON: {err}")))?;
        let obj = parsed
            .as_obj()
            .ok_or_else(|| invalid("input events are not an object"))?;
        if req_u64(obj, "schemaVersion")? != 1 {
            return Err(invalid("input schemaVersion must be 1"));
        }
        if req_str(obj, "kind")? != INPUT_KIND {
            return Err(invalid(format!("input kind must be {INPUT_KIND}")));
        }
        let items = req_arr(obj, "events")?;
        if items.len() > MAX_EVENTS {
            return Err(invalid(format!(
                "{} input events exceed {MAX_EVENTS}",
                items.len()
            )));
        }
        let mut events = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            let want_seq = (index + 1) as u32;
            let e = item
                .as_obj()
                .ok_or_else(|| invalid(format!("event {want_seq} is not an object")))?;
            let seq = req_u32(e, "seq")?;
            if seq != want_seq {
                return Err(O5Error::invalid(
                    INPUT_INVALID,
                    format!("event order: expected seq {want_seq}, got {seq}"),
                ));
            }
            let kind = req_str(e, "kind")?.to_string();
            if !matches!(kind.as_str(), "click" | "swipe" | "key") {
                return Err(invalid(format!("event {seq} kind '{kind}' is unknown")));
            }
            let id = match e.get("id") {
                None | Some(Json::Null) => None,
                Some(value) => Some(
                    value
                        .as_str()
                        .ok_or_else(|| invalid(format!("event {seq} id is not a string")))?
                        .to_string(),
                ),
            };
            let canon_sha256 = req_str(e, "canonSha256")?.to_string();
            if !hex64(&canon_sha256) {
                return Err(invalid(format!("event {seq} canonSha256 is not a SHA-256")));
            }
            let opt_i64 = |key: &str| -> Result<Option<i64>, O5Error> {
                match e.get(key) {
                    None | Some(Json::Null) => Ok(None),
                    Some(_) => Ok(Some(req_i64(e, key)?)),
                }
            };
            let x2 = opt_i64("x2")?;
            let y2 = opt_i64("y2")?;
            let velocity = match e.get("velocity") {
                None | Some(Json::Null) => None,
                Some(_) => Some(req_u64(e, "velocity")?),
            };
            // P7-B: a swipe carries its end point and velocity; click/key
            // must not.  The uitest velocity range is 200..=40000.
            match (kind.as_str(), x2, y2, velocity) {
                ("swipe", Some(_), Some(_), Some(v)) if (200..=40_000).contains(&v) => {}
                ("swipe", Some(_), Some(_), Some(v)) => {
                    return Err(invalid(format!(
                        "event {seq} swipe velocity {v} is outside 200..=40000"
                    )));
                }
                ("swipe", _, _, _) => {
                    return Err(invalid(format!(
                        "event {seq} swipe needs x2/y2 and velocity"
                    )));
                }
                (_, None, None, None) => {}
                (_, _, _, _) => {
                    return Err(invalid(format!(
                        "event {seq} kind '{kind}' must not carry x2/y2/velocity"
                    )));
                }
            }
            events.push(Event {
                seq,
                kind,
                id,
                x: req_i64(e, "x")?,
                y: req_i64(e, "y")?,
                x2,
                y2,
                duration_ms: req_u64(e, "durationMs")?,
                velocity,
                step_id: req_str(e, "step")?.to_string(),
                canon_sha256,
            });
        }
        Ok(InputEvents { events })
    }

    pub fn to_json(&self) -> Json {
        let events = self
            .events
            .iter()
            .map(|event| {
                let mut obj = BTreeMap::new();
                obj.insert("seq".to_string(), Json::Num(event.seq as f64));
                obj.insert("kind".to_string(), Json::Str(event.kind.clone()));
                obj.insert(
                    "id".to_string(),
                    match &event.id {
                        Some(id) => Json::Str(id.clone()),
                        None => Json::Null,
                    },
                );
                obj.insert("x".to_string(), Json::Num(event.x as f64));
                obj.insert("y".to_string(), Json::Num(event.y as f64));
                if let (Some(x2), Some(y2)) = (event.x2, event.y2) {
                    obj.insert("x2".to_string(), Json::Num(x2 as f64));
                    obj.insert("y2".to_string(), Json::Num(y2 as f64));
                }
                if let Some(velocity) = event.velocity {
                    obj.insert("velocity".to_string(), Json::Num(velocity as f64));
                }
                obj.insert(
                    "durationMs".to_string(),
                    Json::Num(event.duration_ms as f64),
                );
                obj.insert("step".to_string(), Json::Str(event.step_id.clone()));
                obj.insert(
                    "canonSha256".to_string(),
                    Json::Str(event.canon_sha256.clone()),
                );
                Json::Obj(obj)
            })
            .collect();
        let mut root = BTreeMap::new();
        root.insert("schemaVersion".to_string(), Json::Num(1.0));
        root.insert("kind".to_string(), Json::Str(INPUT_KIND.to_string()));
        root.insert("events".to_string(), Json::Arr(events));
        Json::Obj(root)
    }
}

/// Serialize any manifest/input document to the wire form.
pub fn to_bytes(value: &Json) -> Vec<u8> {
    let mut text = json::to_string(value);
    text.push('\n');
    text.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha(c: char) -> String {
        std::iter::repeat(c).take(64).collect()
    }

    fn manifest() -> Manifest {
        Manifest {
            bundle: "com.hapsim.p6complex".into(),
            module: "entry".into(),
            ability: "EntryAbility".into(),
            hap_sha256: sha('a'),
            hap_size: 98454,
            environment: Environment {
                emulator: "26.0.1.200".into(),
                hdc: "3.2.0f".into(),
                uitest: "unknown".into(),
                sign_tool: "unknown".into(),
                system_image: ImageRef {
                    api_version: "26.0.1".into(),
                    abi: "x86_64".into(),
                    version: "7.0.0.130".into(),
                    sha256: String::new(),
                },
                profile_path: "config/profiles/phone.json".into(),
                profile_sha256: sha('b'),
            },
            record_script_path: "builtin:complex-two-step-v1".into(),
            record_script_sha256: sha('c'),
            device_size: [1256, 2760],
            mask_rects: vec![[0, 0, 1256, 136]],
            steps: vec![Step {
                seq: 1,
                id: "01-home-initial".into(),
                frame: FrameRef {
                    path: "frames/0001-01-home-initial.png".into(),
                    sha256: sha('d'),
                    width: 64,
                    height: 48,
                    crop: [0, 0, 64, 48],
                    mask_rects: vec![],
                },
                uitree: TreeRef {
                    raw: "uitree/0001-01-home-initial.json".into(),
                    raw_sha256: Some(sha('e')),
                    canon: "uitree/0001-01-home-initial.canon.txt".into(),
                    canon_sha256: sha('f'),
                },
                log: None,
                inputs: vec![],
            }],
            inputs_path: "input/events.json".into(),
            inputs_sha256: sha('1'),
            final_canon_sha256: sha('f'),
            final_frame_sha256: sha('d'),
        }
    }

    #[test]
    fn round_trip_and_sorted_bytes() {
        let m = manifest();
        let bytes = to_bytes(&m.to_json());
        let parsed = Manifest::parse(&bytes).unwrap();
        assert_eq!(parsed, m);
        // The writer is deterministic.
        assert_eq!(to_bytes(&m.to_json()), bytes);
        // Keys are sorted: kind precedes schemaVersion in the text.
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.find("\"kind\"").unwrap() < text.find("\"schemaVersion\"").unwrap());
    }

    #[test]
    fn rejects_seq_gaps_and_bad_tokens() {
        let mut m = manifest();
        m.steps.push(m.steps[0].clone());
        m.steps[1].seq = 3;
        let err = Manifest::parse(&to_bytes(&m.to_json())).unwrap_err();
        assert_eq!(err.reason, FRAME_ORDER);
        assert_eq!(err.exit, 2);
        let mut m = manifest();
        m.steps[0].id = "../escape".into();
        assert!(Manifest::parse(&to_bytes(&m.to_json())).is_err());
    }

    #[test]
    fn limits_cannot_be_relaxed() {
        let m = manifest();
        let mut json = m.to_json();
        if let Json::Obj(root) = &mut json {
            if let Some(Json::Obj(limits)) = root.get_mut("limits") {
                limits.insert(
                    "frameMaxPixels".into(),
                    Json::Num(crate::png::FRAME_MAX_PIXELS as f64 + 1.0),
                );
            }
        }
        assert!(Manifest::parse(&to_bytes(&json)).is_err());
    }

    #[test]
    fn input_events_round_trip() {
        let events = InputEvents {
            events: vec![Event {
                seq: 1,
                kind: "click".into(),
                id: Some("p6_home_tap".into()),
                x: 628,
                y: 885,
                x2: None,
                y2: None,
                duration_ms: 0,
                velocity: None,
                step_id: "01-home-initial".into(),
                canon_sha256: sha('f'),
            }],
        };
        let bytes = to_bytes(&events.to_json());
        assert_eq!(InputEvents::parse(&bytes).unwrap(), events);
        let mut bad = events.clone();
        bad.events[0].kind = "tap".into();
        assert!(InputEvents::parse(&to_bytes(&bad.to_json())).is_err());
    }

    #[test]
    fn swipe_events_require_end_point_and_velocity() {
        let swipe = Event {
            seq: 1,
            kind: "swipe".into(),
            id: Some("p6_settings_rows".into()),
            x: 628,
            y: 2328,
            x2: Some(628),
            y2: Some(854),
            duration_ms: 0,
            velocity: Some(20_000),
            step_id: "05-settings-toggle".into(),
            canon_sha256: sha('f'),
        };
        let events = InputEvents {
            events: vec![swipe],
        };
        let bytes = to_bytes(&events.to_json());
        assert_eq!(InputEvents::parse(&bytes).unwrap(), events);

        // P7-B: swipe must carry both end coordinates and a velocity in
        // uitest's 200..=40000 range; click/key must carry none of them.
        let mut missing_velocity = events.clone();
        missing_velocity.events[0].velocity = None;
        assert!(InputEvents::parse(&to_bytes(&missing_velocity.to_json())).is_err());
        let mut missing_end = events.clone();
        missing_end.events[0].y2 = None;
        assert!(InputEvents::parse(&to_bytes(&missing_end.to_json())).is_err());
        let mut out_of_range = events.clone();
        out_of_range.events[0].velocity = Some(40_001);
        assert!(InputEvents::parse(&to_bytes(&out_of_range.to_json())).is_err());
        let mut click_with_end = events.clone();
        click_with_end.events[0].kind = "click".into();
        assert!(InputEvents::parse(&to_bytes(&click_with_end.to_json())).is_err());
    }
}
