//! Launch plan: everything the engine needs, resolved before any I/O.
//!
//! The CLI turns flags into [`Options`], [`Options::plan`] validates them
//! against the profile and the instance directory layout, and the launcher
//! turns the resulting [`Plan`] into `launcher.conf` plus engine argv.

use std::fmt;
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};

use hapsim_dscore::{Error, Result};
use hapsim_profile::Profile;

pub mod hap_meta;

extern "C" {
    fn flock(fd: i32, operation: i32) -> i32;
}

const LOCK_EX: i32 = 2;
const LOCK_NB: i32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Renderer {
    Auto,
    Gpu,
    Software,
}

impl Renderer {
    pub fn parse(value: &str) -> Result<Renderer> {
        match value {
            "auto" => Ok(Renderer::Auto),
            "gpu" => Ok(Renderer::Gpu),
            "software" => Ok(Renderer::Software),
            other => Err(Error::usage(format!(
                "--renderer: expected auto|gpu|software, got '{other}'"
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Renderer::Auto => "auto",
            Renderer::Gpu => "gpu",
            Renderer::Software => "software",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioBackend {
    Auto,
    Host,
    Null,
}

impl AudioBackend {
    pub fn parse(value: &str) -> Result<AudioBackend> {
        match value {
            "auto" => Ok(AudioBackend::Auto),
            "host" => Ok(AudioBackend::Host),
            "null" => Ok(AudioBackend::Null),
            other => Err(Error::usage(format!(
                "--audio: expected auto|host|null, got '{other}'"
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            AudioBackend::Auto => "auto",
            AudioBackend::Host => "host",
            AudioBackend::Null => "null",
        }
    }
}

/// P5-D1 frame file format.  `rgba` is RGBA8 with a plaintext header, `pam`
/// is a standard PAM, `png` is an engine-side stored-deflate PNG.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameFormat {
    Rgba,
    Pam,
    Png,
}

impl FrameFormat {
    pub fn parse(value: &str) -> Result<FrameFormat> {
        match value {
            "rgba" | "rgba8" => Ok(FrameFormat::Rgba),
            "pam" => Ok(FrameFormat::Pam),
            "png" => Ok(FrameFormat::Png),
            other => Err(Error::usage(format!(
                "--frame-format: expected rgba|pam|png, got '{other}'"
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            FrameFormat::Rgba => "rgba",
            FrameFormat::Pam => "pam",
            FrameFormat::Png => "png",
        }
    }
}

/// Frame-size limits shared with the engine (native/framesink/framesink.h).
/// Each dimension is at most 4096 and W*H at most 2,097,152 pixels, so the
/// single RGBA8 allocation is bounded at 8 MiB and the multiply cannot
/// overflow.  A PNG (stored deflate) is additionally capped engine-side.
pub const FRAME_MAX_DIM: u32 = 4096;
pub const FRAME_MAX_PIXELS: u32 = 2_097_152;
pub const FRAME_DEFAULT_W: u32 = 320;
pub const FRAME_DEFAULT_H: u32 = 240;

/// Parse `WxH` and enforce the shared limits.
pub fn parse_frame_size(text: &str) -> Result<(u32, u32)> {
    let (w, h) = text
        .split_once('x')
        .ok_or_else(|| Error::usage(format!("--frame-size: expected WxH, got '{text}'")))?;
    let w: u32 = w
        .parse()
        .map_err(|_| Error::usage(format!("--frame-size: '{w}' is not a number")))?;
    let h: u32 = h
        .parse()
        .map_err(|_| Error::usage(format!("--frame-size: '{h}' is not a number")))?;
    if w < 1 || h < 1 || w > FRAME_MAX_DIM || h > FRAME_MAX_DIM {
        return Err(Error::usage(format!(
            "frame-size-invalid: {w}x{h} (each dimension must be 1..={FRAME_MAX_DIM})"
        )));
    }
    if w as u64 * h as u64 > FRAME_MAX_PIXELS as u64 {
        return Err(Error::usage(format!(
            "frame-size-invalid: {w}x{h} (at most {FRAME_MAX_PIXELS} pixels)"
        )));
    }
    Ok((w, h))
}

/// One `--ps/--pi/--pb/--psn/--pp` want parameter (DESIGN §8).
#[derive(Debug, Clone, PartialEq)]
pub enum WantValue {
    Str(String),
    Int(i64),
    Bool(bool),
    StrArray(Vec<String>),
    Parcelable(String),
}

impl WantValue {
    pub fn type_tag(&self) -> &'static str {
        match self {
            WantValue::Str(_) => "ps",
            WantValue::Int(_) => "pi",
            WantValue::Bool(_) => "pb",
            WantValue::StrArray(_) => "psn",
            WantValue::Parcelable(_) => "pp",
        }
    }

    pub fn render(&self) -> String {
        match self {
            WantValue::Str(v) | WantValue::Parcelable(v) => v.clone(),
            WantValue::Int(v) => v.to_string(),
            WantValue::Bool(v) => v.to_string(),
            WantValue::StrArray(v) => v.join(","),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WantParam {
    pub key: String,
    pub value: WantValue,
}

/// Parse the tokens after `--`.
pub fn parse_want(tokens: &[String]) -> Result<Vec<WantParam>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let flag = tokens[i].as_str();
        let kind = match flag {
            "--ps" => "ps",
            "--pi" => "pi",
            "--pb" => "pb",
            "--psn" => "psn",
            "--pp" => "pp",
            other => {
                return Err(Error::usage(format!(
                    "unknown want parameter '{other}' (expected --ps, --pi, --pb, --psn, --pp)"
                )))
            }
        };
        let key = tokens
            .get(i + 1)
            .cloned()
            .ok_or_else(|| Error::usage(format!("{flag} needs KEY VALUE")))?;
        let raw = tokens
            .get(i + 2)
            .cloned()
            .ok_or_else(|| Error::usage(format!("{flag} {key} needs a value")))?;
        i += 3;
        let value = match kind {
            "ps" => WantValue::Str(raw),
            "pi" => WantValue::Int(
                raw.parse::<i64>()
                    .map_err(|_| Error::usage(format!("--pi {key}: '{raw}' is not an integer")))?,
            ),
            "pb" => match raw.as_str() {
                "true" => WantValue::Bool(true),
                "false" => WantValue::Bool(false),
                _ => {
                    return Err(Error::usage(format!(
                        "--pb {key}: expected true|false, got '{raw}'"
                    )))
                }
            },
            "psn" => WantValue::StrArray(raw.split(',').map(str::to_string).collect()),
            _ => WantValue::Parcelable(raw),
        };
        out.push(WantParam { key, value });
    }
    Ok(out)
}

/// What a real `run --hap` installs before launching (P4-B).  Built by the
/// CLI from the preflighted HAP; `version_name` stays optional so a missing
/// version is rejected by the installer (`install-version-missing`), not by
/// preflight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallRequest {
    pub hap: PathBuf,
    pub bundle: String,
    pub version_name: Option<String>,
    pub version_code: Option<u64>,
    pub module: String,
    pub module_type: String,
    pub abilities: Vec<String>,
    pub main_ability: Option<String>,
}

/// `--entry-ohm` request: run the committed HAP's own module record directly
/// (the product form of the P8-B entry spike).  Off by default: `None` leaves
/// launcher.conf byte-identical.
#[derive(Debug, Clone)]
pub struct EntryInput {
    /// Exact ohm URL of the record to execute, verbatim (e.g.
    /// `@bundle:&entry/src/main/ets/pages/Index&`).  Never dot-slashed here:
    /// the committed modules.abc keys the record with the ampersands.
    pub ohm: String,
    /// Facade script abc executed with JSNApi::Execute before the record.
    pub preload_abc: PathBuf,
    /// P8-E kit mocks abc.  `Some` writes `entry_mocks_abc` plus
    /// `entry_bundle`/`entry_module`; the engine registers the runtime's own
    /// SetBundleName + SetMockModuleList and pre-executes the mock records.
    /// `None` keeps the P8-C conf byte-identical.
    pub mocks_abc: Option<PathBuf>,
    /// P8-E interaction chain.  `true` writes `entry_chain=1`; the engine
    /// calls the preload's __hapsimP8Step until done.  Requires mocks_abc.
    pub chain: bool,
}

/// Resolved entry request.  `abc` is where `hapsim-run` extracts the HAP's
/// `ets/modules.abc` under the instance directory (the engine's classpath).
#[derive(Debug, Clone)]
pub struct EntryRequest {
    pub ohm: String,
    pub preload_abc: PathBuf,
    pub abc: PathBuf,
    pub mocks_abc: Option<PathBuf>,
    pub chain: bool,
}

/// Raw, validated-by-`plan` run options.
#[derive(Debug, Clone)]
pub struct Options {
    pub bundle: String,
    pub module: String,
    pub ability: Option<String>,
    pub profile: Profile,
    pub instance: Option<String>,
    pub hap: Option<PathBuf>,
    pub headless: bool,
    pub fresh: bool,
    pub system_bars: bool,
    pub renderer: Renderer,
    pub audio: AudioBackend,
    pub timeout_ms: Option<u64>,
    pub data_root: PathBuf,
    pub want: Vec<WantParam>,
    /// Present for a real `run --hap`; the installer runs under the instance
    /// lock before launcher.conf is written.
    pub install: Option<InstallRequest>,
    /// P5-B SA trace spec: `off` (default), `all`, or `saId=N`.  Only the
    /// shim layer can observe requests today (DESIGN §7.5.3).
    pub trace_sa: Option<String>,
    /// Optional TSV destination for the SA trace.
    pub trace_sa_file: Option<PathBuf>,
    /// Experimental P5-D spike switch.  When true, launcher.conf gets an
    /// `etsstdlib_abc` key and the engine hands the image stdlib to JSNApi
    /// before the bootstrap.  Off by default; the image file is ArkTS static
    /// 1.2 and the 1.1 runtime rejects it (see DESIGN §18.1 P5-D notes).
    pub with_etsstdlib: bool,
    /// Experimental P5-D0 switch.  When true, launcher.conf gets
    /// `arkui_page_abc`/`arkui_page_module`/`arkui_page_entry` and the engine
    /// executes the minimal page abc after the bootstrap on the same 1.1
    /// runtime.  Off by default; the default conf is byte-identical.
    pub with_arkui: bool,
    /// P5-D1 software frame sink.  `Some` only with `--frame-out` (which
    /// requires `with_arkui`); the engine rasterizes the page draw list and
    /// writes this file.  Default `None` keeps the conf byte-identical.
    pub frame_out: Option<PathBuf>,
    /// Requested `--frame-size WxH`; `None` means the 320x240 default.
    pub frame_size: Option<(u32, u32)>,
    /// Requested `--frame-format`; `None` keeps the default `rgba`.
    pub frame_format: Option<FrameFormat>,
    /// `--frame-force`: overwrite an existing output file.
    pub frame_force: bool,
    /// P5-D2 window-facade switch.  Requires `frame_out` (the local libwm
    /// Window::Show is what drives the D1 sink); off by default and omitted
    /// from launcher.conf unless set.
    pub with_wm: bool,
    /// P8-C entry-productization request.  `Some` writes `entry_ohm` and
    /// `entry_preload_abc`, makes the extracted HAP abc the classpath, and the
    /// engine skips the bootstrap module/export entirely.
    pub entry: Option<EntryInput>,
}

impl Options {
    pub fn plan(&self) -> Result<Plan> {
        if self.bundle.trim().is_empty() {
            return Err(Error::usage("bundle name must not be empty"));
        }
        if self.renderer == Renderer::Gpu {
            return Err(Error::unsupported(
                "HAPSIM-UNIMPL renderer-gpu (P1-P3 uses the CPU Skia presenter; use --renderer software|auto)",
            ));
        }
        if self.audio == AudioBackend::Host {
            return Err(Error::unsupported(
                "HAPSIM-UNIMPL audio-host (no host audio backend in P1-P3; use --audio auto|null)",
            ));
        }
        // P5-D1 frame sink.  The sink draws the page's draw list, so it only
        // exists with --with-arkui; and --frame-size/--frame-format/--frame-force
        // only make sense with --frame-out.  Reject every combination instead
        // of silently ignoring a flag.
        if self.frame_out.is_some() && !self.with_arkui {
            return Err(Error::usage(
                "--frame-out requires --with-arkui (the frame sink renders the page draw list)",
            ));
        }
        if self.frame_out.is_none() {
            if self.frame_size.is_some() {
                return Err(Error::usage("--frame-size requires --frame-out"));
            }
            if self.frame_format.is_some() {
                return Err(Error::usage("--frame-format requires --frame-out"));
            }
            if self.frame_force {
                return Err(Error::usage("--frame-force requires --frame-out"));
            }
        }
        let frame_size = self.frame_size.unwrap_or((FRAME_DEFAULT_W, FRAME_DEFAULT_H));
        // P5-D2: the window facade exists to drive the D1 sink through a local
        // Window::Show, so it cannot be turned on without a frame sink.
        if self.with_wm && self.frame_out.is_none() {
            return Err(Error::usage(
                "--with-wm requires --frame-out (the local Window::Show is what drives the frame sink)",
            ));
        }
        if self.frame_out.is_some() {
            let (w, h) = frame_size;
            if w < 1 || h < 1 || w > FRAME_MAX_DIM || h > FRAME_MAX_DIM {
                return Err(Error::usage(format!(
                    "frame-size-invalid: {w}x{h} (each dimension must be 1..={FRAME_MAX_DIM})"
                )));
            }
            if w as u64 * h as u64 > FRAME_MAX_PIXELS as u64 {
                return Err(Error::usage(format!(
                    "frame-size-invalid: {w}x{h} (at most {FRAME_MAX_PIXELS} pixels)"
                )));
            }
        }
        let frame_format = self.frame_format.unwrap_or(FrameFormat::Rgba);
        // `auto` resolves to the only presenter that exists; make that
        // visible in the plan instead of silently rewriting the conf.
        let renderer = match self.renderer {
            Renderer::Auto | Renderer::Gpu => Renderer::Software,
            Renderer::Software => Renderer::Software,
        };
        let data_root = absolutize(self.data_root.clone());
        let instance_root = data_root.join("run");
        let instance = match &self.instance {
            Some(name) => {
                validate_instance_name(name)?;
                name.clone()
            }
            None => pick_instance(&instance_root, &self.bundle)?,
        };
        validate_instance_name(&instance)?;
        let instance_dir = instance_root.join(&instance);
        // Resolve --frame-out to an absolute path.  A relative path is taken
        // relative to the instance directory (the containment root the engine
        // enforces with realpath).  Reject the two sequences that would break
        // the conf grammar or variable expansion; the engine's realpath check
        // remains the authority on containment.
        let frame_out = match &self.frame_out {
            Some(path) => {
                let abs = if path.is_absolute() {
                    path.clone()
                } else {
                    instance_dir.join(path)
                };
                let text = abs.to_string_lossy();
                if text.contains("${")
                    || text.contains('\n')
                    || text.contains('\r')
                    || text.trim() != text.as_ref()
                {
                    return Err(Error::usage(
                        "--frame-out: path contains a reserved sequence or surrounding whitespace",
                    ));
                }
                Some(abs)
            }
            None => None,
        };
        // P8-C: the entry path executes the HAP's own record instead of
        // bootstrap.js.  It is a distinct execution shape, so every switch
        // that belongs to the bootstrap/page path is rejected rather than
        // silently ignored.  The ohm URL is copied verbatim: dot-to-slash
        // guessing is exactly what P8-B proved wrong for this archive.
        let entry = match &self.entry {
            Some(input) => {
                if self.with_arkui {
                    return Err(Error::usage(
                        "--entry-ohm cannot be combined with --with-arkui (entry mode runs the HAP record, not bootstrap.js)",
                    ));
                }
                if self.with_etsstdlib {
                    return Err(Error::usage(
                        "--entry-ohm cannot be combined with --with-etsstdlib",
                    ));
                }
                if self.frame_out.is_some() || self.with_wm {
                    return Err(Error::usage(
                        "--entry-ohm cannot be combined with the frame/window sink",
                    ));
                }
                if self.hap.is_none() {
                    return Err(Error::usage(
                        "--entry-ohm requires --hap (the record comes from the archive's ets/modules.abc)",
                    ));
                }
                if input.ohm.trim().is_empty() {
                    return Err(Error::usage("--entry-ohm: the ohm URL must not be empty"));
                }
                if input.ohm.trim() != input.ohm {
                    return Err(Error::usage(
                        "--entry-ohm: the ohm URL must not have surrounding whitespace",
                    ));
                }
                if !input.ohm.starts_with("@bundle:") {
                    return Err(Error::usage(
                        "--entry-ohm: expected an @bundle: ohm URL (no dot-to-slash rewriting)",
                    ));
                }
                if input.ohm.contains("${")
                    || input.ohm.contains('\n')
                    || input.ohm.contains('\r')
                    || input.ohm.chars().any(char::is_whitespace)
                {
                    return Err(Error::usage(
                        "--entry-ohm: the ohm URL contains a reserved sequence or whitespace",
                    ));
                }
                let preload_abc = absolutize(input.preload_abc.clone());
                let text = preload_abc.to_string_lossy();
                if text.contains("${")
                    || text.contains('\n')
                    || text.contains('\r')
                    || text.trim() != text.as_ref()
                {
                    return Err(Error::usage(
                        "--entry-preload-abc: path contains a reserved sequence or surrounding whitespace",
                    ));
                }
                if input.chain && input.mocks_abc.is_none() {
                    return Err(Error::usage(
                        "--entry-chain requires --entry-mocks-abc (the taps run real handlers whose @ohos:hilog/router imports must resolve)",
                    ));
                }
                let mocks_abc = match &input.mocks_abc {
                    Some(path) => {
                        let abs = absolutize(path.clone());
                        let text = abs.to_string_lossy();
                        if text.contains("${")
                            || text.contains('\n')
                            || text.contains('\r')
                            || text.trim() != text.as_ref()
                        {
                            return Err(Error::usage(
                                "--entry-mocks-abc: path contains a reserved sequence or surrounding whitespace",
                            ));
                        }
                        Some(abs)
                    }
                    None => None,
                };
                Some(EntryRequest {
                    ohm: input.ohm.clone(),
                    preload_abc,
                    abc: instance_dir.join("entry").join("modules.abc"),
                    mocks_abc,
                    chain: input.chain,
                })
            }
            None => None,
        };
        Ok(Plan {
            bundle: self.bundle.clone(),
            module: self.module.clone(),
            ability: self.ability.clone(),
            profile: self.profile.clone(),
            instance,
            instance_root,
            launcher_conf: instance_dir.join("launcher.conf"),
            hap: self.hap.clone(),
            headless: self.headless,
            fresh: self.fresh,
            system_bars: self.system_bars || self.profile.system_bars,
            renderer,
            audio: self.audio,
            timeout_ms: self.timeout_ms,
            data_root,
            want: self.want.clone(),
            install: self.install.clone(),
            trace_sa: match self.trace_sa.as_deref() {
                None | Some("") | Some("off") => "off".to_string(),
                Some(value) => value.to_string(),
            },
            trace_sa_file: self.trace_sa_file.clone(),
            with_etsstdlib: self.with_etsstdlib,
            with_arkui: self.with_arkui,
            frame_out,
            frame_size,
            frame_format,
            frame_force: self.frame_force,
            with_wm: self.with_wm,
            entry,
        })
    }
}

/// Resolved launch plan.
#[derive(Debug, Clone)]
pub struct Plan {
    pub bundle: String,
    pub module: String,
    pub ability: Option<String>,
    pub profile: Profile,
    pub instance: String,
    pub instance_root: PathBuf,
    pub launcher_conf: PathBuf,
    pub hap: Option<PathBuf>,
    pub headless: bool,
    pub fresh: bool,
    pub system_bars: bool,
    pub renderer: Renderer,
    pub audio: AudioBackend,
    pub timeout_ms: Option<u64>,
    pub data_root: PathBuf,
    pub want: Vec<WantParam>,
    /// P4-B install step, executed by `hapsim-run` under the instance lock.
    pub install: Option<InstallRequest>,
    /// `off` (default), `all`, or `saId=N`; the shim emits HAPSIM-SA-TRACE.
    pub trace_sa: String,
    /// Optional TSV file for the SA trace.
    pub trace_sa_file: Option<PathBuf>,
    /// Experimental P5-D switch: emit `etsstdlib_abc` in launcher.conf.
    pub with_etsstdlib: bool,
    /// Experimental P5-D0 switch: emit the `arkui_page_*` keys so the engine
    /// executes the minimal page abc after the bootstrap.
    pub with_arkui: bool,
    /// P5-D1: absolute frame output path, or `None` (frame sink off).
    pub frame_out: Option<PathBuf>,
    /// Requested frame size (default 320x240 when the sink is on).
    pub frame_size: (u32, u32),
    /// Frame file format.
    pub frame_format: FrameFormat,
    /// Overwrite an existing output file.
    pub frame_force: bool,
    /// P5-D2: route the frame write through the local libwm facade
    /// (`wm_on = 1` in launcher.conf).
    pub with_wm: bool,
    /// P8-C: execute the HAP's own module record after a script preload.
    pub entry: Option<EntryRequest>,
}

impl Plan {
    pub fn instance_dir(&self) -> PathBuf {
        self.instance_root.join(&self.instance)
    }

    pub fn control_sock(&self) -> PathBuf {
        self.instance_dir().join("control.sock")
    }

    /// Engine argv after the conf path; mirrors DESIGN Step 6.
    pub fn engine_args(&self) -> Vec<String> {
        let mut args = vec![
            "--instance".into(),
            self.instance.clone(),
            "--bundle".into(),
            self.bundle.clone(),
            "--module".into(),
            self.module.clone(),
        ];
        if let Some(ability) = &self.ability {
            args.push("--ability".into());
            args.push(ability.clone());
        }
        if self.headless {
            args.push("--headless".into());
        }
        // The engine owns --fresh: it resets app data only after taking the
        // instance flock, so a concurrent live instance can never lose data.
        if self.fresh {
            args.push("--fresh".into());
        }
        if let Some(hap) = &self.hap {
            args.push("--hap".into());
            args.push(hap.display().to_string());
        }
        for want in &self.want {
            args.push(format!("--{}", want.value.type_tag()));
            args.push(want.key.clone());
            args.push(want.value.render());
        }
        args
    }

    /// Human-readable summary for `--dry-run`.
    pub fn render_text(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("bundle        {}\n", self.bundle));
        out.push_str(&format!("module        {}\n", self.module));
        out.push_str(&format!(
            "ability       {}\n",
            self.ability.as_deref().unwrap_or("<mainElement>")
        ));
        out.push_str(&format!(
            "profile       {} ({}x{} px @ {} dpi, {} dp)\n",
            self.profile.name,
            self.profile.width,
            self.profile.height,
            self.profile.density_dpi,
            {
                let (w, h) = self.profile.dp_size();
                format!("{w}x{h}")
            }
        ));
        out.push_str(&format!("instance      {}\n", self.instance));
        out.push_str(&format!("data root     {}\n", self.data_root.display()));
        out.push_str(&format!(
            "instance dir  {}\n",
            self.instance_dir().display()
        ));
        out.push_str(&format!("launcher.conf {}\n", self.launcher_conf.display()));
        out.push_str(&format!(
            "hap           {}\n",
            self.hap
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "<none: runs the installed bundle>".into())
        ));
        out.push_str(&format!(
            "display       headless={} fresh={} systemBars={} renderer={} audio={}\n",
            self.headless,
            self.fresh,
            self.system_bars,
            self.renderer.as_str(),
            self.audio.as_str()
        ));
        if let Some(timeout) = self.timeout_ms {
            out.push_str(&format!("timeout       {timeout} ms\n"));
        }
        if !self.want.is_empty() {
            out.push_str("want params\n");
            for want in &self.want {
                out.push_str(&format!(
                    "  --{} {} {}\n",
                    want.value.type_tag(),
                    want.key,
                    want.value.render()
                ));
            }
        }
        out
    }

    pub fn to_json(&self) -> hapsim_profile::json::Json {
        use hapsim_profile::json::Json;
        let mut root = std::collections::BTreeMap::new();
        root.insert("schemaVersion".into(), Json::Num(1.0));
        let s = |v: &str| Json::Str(v.to_string());
        root.insert("bundle".into(), s(&self.bundle));
        root.insert("module".into(), s(&self.module));
        if let Some(ability) = &self.ability {
            root.insert("ability".into(), s(ability));
        }
        root.insert("profile".into(), s(&self.profile.name));
        root.insert("instance".into(), s(&self.instance));
        root.insert(
            "instanceRoot".into(),
            s(&self.instance_root.display().to_string()),
        );
        root.insert(
            "instanceDir".into(),
            s(&self.instance_dir().display().to_string()),
        );
        root.insert(
            "launcherConf".into(),
            s(&self.launcher_conf.display().to_string()),
        );
        root.insert("headless".into(), Json::Bool(self.headless));
        root.insert("fresh".into(), Json::Bool(self.fresh));
        root.insert("systemBars".into(), Json::Bool(self.system_bars));
        root.insert("renderer".into(), s(self.renderer.as_str()));
        root.insert("audio".into(), s(self.audio.as_str()));
        if let Some(timeout) = self.timeout_ms {
            root.insert("timeoutMs".into(), Json::Num(timeout as f64));
        }
        if !self.want.is_empty() {
            let mut want = std::collections::BTreeMap::new();
            for p in &self.want {
                want.insert(p.key.clone(), s(&p.value.render()));
            }
            root.insert("want".into(), Json::Obj(want));
        }
        Json::Obj(root)
    }
}

/// Reject names that could escape `~/.hapsim/run`.
pub fn validate_instance_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if ok {
        Ok(())
    } else {
        Err(Error::usage(format!(
            "invalid instance name '{name}' (use letters, digits, '.', '_' or '-')"
        )))
    }
}

/// True when another engine holds this instance's `.lock` flock.
///
/// Liveness is the lock alone: `control.sock` is reserved for P7's control
/// loop and is never probed.  The probe opens with `O_RDWR|O_CREAT|O_CLOEXEC`
/// (std opens close-on-exec by default), tries `flock(LOCK_EX|LOCK_NB)`, and
/// always closes the fd: closing releases the lock when the probe held it.
///
/// A missing file or directory reads as "not live"; any other unexpected
/// errno is an error, never "not live" (treating an unknown failure as dead
/// would let two engines start).
pub fn instance_alive(dir: &Path) -> Result<bool> {
    let path = dir.join(".lock");
    let file = match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .mode(0o600)
        .open(&path)
    {
        Ok(file) => file,
        // No directory or no file: nobody can be holding it.
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(Error::io(&path, err)),
    };
    let held = unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) } == 0;
    if held {
        drop(file); // closing releases the probe's lock
        return Ok(false);
    }
    let err = io::Error::last_os_error();
    drop(file);
    if err.kind() == io::ErrorKind::WouldBlock {
        // EWOULDBLOCK/EAGAIN: another open file description holds the lock.
        Ok(true)
    } else {
        Err(Error::io(&path, err))
    }
}

fn absolutize(path: PathBuf) -> PathBuf {
    if path.is_absolute() {
        path
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(&path))
            .unwrap_or(path)
    }
}

/// Default instance name: bundleName, then `<bundleName>-2`, `-3`…
/// The derived name must pass [`validate_instance_name`] like any explicit
/// one, so a bundle named `.`/`..` cannot escape `instance_root`.
pub fn pick_instance(instance_root: &Path, bundle: &str) -> Result<String> {
    let mut base: String = bundle
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    // Leave room for the "-1001" suffix so every candidate stays <= 64.
    if base.len() > 59 {
        base.truncate(59);
    }
    let base = if base.is_empty() {
        "instance".to_string()
    } else {
        base
    };
    validate_instance_name(&base)?;
    for n in 1..=1000 {
        let candidate = if n == 1 {
            base.clone()
        } else {
            format!("{base}-{n}")
        };
        validate_instance_name(&candidate)?;
        let dir = instance_root.join(&candidate);
        if !dir.exists() || !instance_alive(&dir)? {
            return Ok(candidate);
        }
    }
    let candidate = format!("{base}-1001");
    validate_instance_name(&candidate)?;
    Ok(candidate)
}

impl fmt::Display for Plan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render_text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(root: &Path) -> Options {
        Options {
            bundle: "com.example.app".into(),
            module: "entry".into(),
            ability: None,
            profile: Profile::default(),
            instance: None,
            hap: None,
            headless: true,
            fresh: false,
            system_bars: false,
            renderer: Renderer::Auto,
            audio: AudioBackend::Null,
            timeout_ms: None,
            data_root: root.to_path_buf(),
            want: Vec::new(),
            install: None,
            trace_sa: None,
            trace_sa_file: None,
            with_etsstdlib: false,
            with_arkui: false,
            frame_out: None,
            frame_size: None,
            frame_format: None,
            frame_force: false,
            with_wm: false,
            entry: None,
        }
    }

    /// P8-C: the entry switch is off by default and adds no plan field.
    #[test]
    fn entry_is_off_by_default() {
        let root = std::env::temp_dir().join(format!("hapsim-plan-entry-off-{}", std::process::id()));
        assert!(opts(&root).plan().unwrap().entry.is_none());
    }

    /// P8-C: entry mode needs the HAP (the record's archive) and keeps the
    /// ohm URL verbatim; the abc is extracted under the instance.
    #[test]
    fn entry_requires_hap_and_keeps_the_ohm_verbatim() {
        let root = std::env::temp_dir().join(format!("hapsim-plan-entry-on-{}", std::process::id()));
        let ohm = "@bundle:&entry/src/main/ets/pages/Index&";
        let mut o = opts(&root);
        o.entry = Some(EntryInput {
            ohm: ohm.into(),
            preload_abc: root.join("preload.abc"),
            mocks_abc: None,
            chain: false,
        });
        let err = o.plan().expect_err("entry without --hap must be rejected");
        assert_eq!(err.code(), "usage", "{err}");
        o.hap = Some(root.join("entry.hap"));
        let plan = o.plan().unwrap();
        let entry = plan.entry.expect("entry request is resolved");
        assert_eq!(entry.ohm, ohm, "the ohm URL is never dot-slash rewritten");
        assert!(entry.abc.ends_with("entry/modules.abc"));
    }

    /// P8-C: entry mode is a distinct execution shape, so the bootstrap/page
    /// switches are rejected instead of silently ignored; an ohm URL without
    /// the @bundle: prefix is refused (no dot-to-slash guessing).
    #[test]
    fn entry_rejects_bootstrap_switches_and_bare_module_names() {
        let root = std::env::temp_dir().join(format!("hapsim-plan-entry-mix-{}", std::process::id()));
        let mut o = opts(&root);
        o.hap = Some(root.join("entry.hap"));
        o.entry = Some(EntryInput {
            ohm: "@bundle:&entry/src/main/ets/pages/Index&".into(),
            preload_abc: root.join("preload.abc"),
            mocks_abc: None,
            chain: false,
        });
        o.with_arkui = true;
        assert_eq!(o.plan().expect_err("arkui mix").code(), "usage");
        o.with_arkui = false;
        o.with_etsstdlib = true;
        assert_eq!(o.plan().expect_err("etsstdlib mix").code(), "usage");
        o.with_etsstdlib = false;
        o.entry = Some(EntryInput {
            ohm: "entry.src.main.ets.pages.Index".into(),
            preload_abc: root.join("preload.abc"),
            mocks_abc: None,
            chain: false,
        });
        assert_eq!(o.plan().expect_err("bare module name").code(), "usage");
    }

    /// P8 mainline L-1: the plan layer itself refuses `chain = true` without
    /// `mocks_abc` (the same refusal the CLI guard makes), and the request it
    /// resolves keeps `chain = true` with mocks present.  Deleting the
    /// plan-side check reds this test instead of leaving the workspace green.
    /// The *rendered* conf shape is pinned in hapsim-launch's
    /// `entry_chain_renders_the_engine_conf_keys` (this crate cannot depend on
    /// the launch crate).
    #[test]
    fn entry_chain_requires_mocks_and_writes_the_conf_key() {
        let root = std::env::temp_dir().join(format!(
            "hapsim-plan-entry-chain-{}",
            std::process::id()
        ));
        let mut o = opts(&root);
        o.hap = Some(root.join("entry.hap"));
        o.entry = Some(EntryInput {
            ohm: "@bundle:&entry/src/main/ets/pages/Index&".into(),
            preload_abc: root.join("preload.abc"),
            mocks_abc: None,
            chain: true,
        });
        let err = o
            .plan()
            .expect_err("chain without --entry-mocks-abc must be rejected");
        assert_eq!(err.code(), "usage", "{err}");
        assert!(
            err.to_string()
                .contains("--entry-chain requires --entry-mocks-abc"),
            "{err}"
        );

        // With mocks present the request resolves with chain still set; the
        // rendered `entry_chain` conf line is asserted in hapsim-launch.
        o.entry = Some(EntryInput {
            ohm: "@bundle:&entry/src/main/ets/pages/Index&".into(),
            preload_abc: root.join("preload.abc"),
            mocks_abc: Some(root.join("mocks.abc")),
            chain: true,
        });
        let plan = o.plan().unwrap();
        let entry = plan.entry.expect("entry request is resolved");
        assert!(entry.chain);
        assert!(entry.mocks_abc.is_some());
    }

    /// Hold the instance lock the way an engine does: one fd, LOCK_EX.
    fn hold_lock(dir: &Path) -> std::fs::File {
        std::fs::create_dir_all(dir).unwrap();
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .open(dir.join(".lock"))
            .unwrap();
        assert_eq!(unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) }, 0);
        file
    }

    #[test]
    fn picks_free_instance_names() {
        let dir = std::env::temp_dir().join(format!("hapsim-plan-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let name = pick_instance(&dir, "com.example.app").unwrap();
        assert_eq!(name, "com.example.app");
        // A directory whose lock has no holder is reusable.
        std::fs::create_dir_all(dir.join(&name)).unwrap();
        std::fs::write(dir.join(&name).join(".lock"), "12345\n").unwrap();
        assert_eq!(pick_instance(&dir, "com.example.app").unwrap(), name);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// S4: the plan also rejects `--audio host`, independently of the CLI's
    /// own check.  Removing either guard alone must not open the flag.
    #[test]
    fn rejects_host_audio_at_plan_level() {
        let root = std::env::temp_dir().join(format!("hapsim-plan-audio-{}", std::process::id()));
        let mut o = opts(&root);
        o.audio = AudioBackend::Host;
        let err = o.plan().expect_err("audio=host must be rejected by the plan");
        assert_eq!(err.code(), "unsupported", "{err}");
        assert!(
            err.to_string().contains("HAPSIM-UNIMPL audio-host"),
            "{err}"
        );
        // The other backends still plan.
        for audio in [AudioBackend::Auto, AudioBackend::Null] {
            let mut o = opts(&root);
            o.audio = audio;
            assert!(o.plan().is_ok(), "{audio:?} must be accepted");
        }
    }

    #[test]
    fn derives_a_suffix_when_the_lock_is_held() {
        let dir = std::env::temp_dir().join(format!("hapsim-plan3-{}", std::process::id()));
        let occupied = dir.join("com.example.app");
        let lock = hold_lock(&occupied);
        assert_eq!(
            pick_instance(&dir, "com.example.app").unwrap(),
            "com.example.app-2"
        );
        drop(lock);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn lock_probe_ignores_a_stale_socket_and_a_stale_lock_file() {
        use std::os::unix::net::UnixListener;
        let dir = std::env::temp_dir().join(format!("hapsim-plan5-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A listener on control.sock is not liveness any more.
        let listener = UnixListener::bind(dir.join("control.sock")).unwrap();
        assert!(!instance_alive(&dir).unwrap());
        drop(listener);
        // A lock file with no holder is stale.
        std::fs::write(dir.join(".lock"), "99999\n").unwrap();
        assert!(!instance_alive(&dir).unwrap());
        // A real holder is live.
        let lock = hold_lock(&dir);
        assert!(instance_alive(&dir).unwrap());
        drop(lock);
        assert!(!instance_alive(&dir).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rejects_bad_instance_names() {
        assert!(validate_instance_name("../etc").is_err());
        assert!(validate_instance_name("a/b").is_err());
        assert!(validate_instance_name("").is_err());
        assert!(validate_instance_name("phone_2.test").is_ok());
    }

    #[test]
    fn derived_instance_names_cannot_escape_the_root() {
        let root = std::env::temp_dir().join(format!("hapsim-plan4-{}", std::process::id()));
        for bundle in [".", ".."] {
            let result = pick_instance(&root, bundle);
            assert!(result.is_err(), "bundle {bundle:?} produced {result:?}");
        }
        // Other path-shaped bundles are sanitized into a single component.
        for bundle in ["/", "../../etc"] {
            let name = pick_instance(&root, bundle).unwrap();
            assert!(validate_instance_name(&name).is_ok());
            assert!(!name.contains('/'));
        }
        let name = pick_instance(&root, &"a".repeat(200)).unwrap();
        assert!(validate_instance_name(&name).is_ok());
        assert!(name.len() <= 64);
    }

    #[test]
    fn parses_want_params() {
        let tokens: Vec<String> = ["--ps", "k", "v", "--pi", "n", "3", "--pb", "b", "true"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let want = parse_want(&tokens).unwrap();
        assert_eq!(want.len(), 3);
        assert_eq!(want[1].value, WantValue::Int(3));
        assert!(parse_want(&["--px".to_string(), "a".into(), "b".into()]).is_err());
    }

    #[test]
    fn builds_a_plan() {
        let root = std::env::temp_dir().join(format!("hapsim-plan2-{}", std::process::id()));
        let plan = opts(&root).plan().unwrap();
        assert_eq!(plan.instance, "com.example.app");
        assert_eq!(
            plan.launcher_conf,
            root.join("run/com.example.app/launcher.conf")
        );
        assert!(plan.engine_args().contains(&"--headless".to_string()));
        assert!(plan.render_text().contains("launcher.conf"));
    }

    /// P5-D1: the size limits shared with native/framesink are enforced in the
    /// plan, so a bad --frame-size never reaches the engine.
    #[test]
    fn frame_size_parser_enforces_the_shared_bounds() {
        assert_eq!(parse_frame_size("320x240").unwrap(), (320, 240));
        assert_eq!(parse_frame_size("1x1").unwrap(), (1, 1));
        // Exactly the pixel cap is allowed; one past it is not.
        assert_eq!(parse_frame_size("4096x512").unwrap(), (4096, 512));
        for bad in [
            "", "320", "320x", "x240", "0x10", "320x0", "4097x1", "1x4097",
            "4096x4096", "abcx240", "320X240",
        ] {
            let err = parse_frame_size(bad).unwrap_err();
            assert_eq!(err.exit_code(), 2, "{bad}: {err}");
        }
        assert!(parse_frame_size("4096x4096")
            .unwrap_err()
            .to_string()
            .contains("frame-size-invalid"));
    }

    #[test]
    fn frame_format_accepts_only_the_documented_names() {
        assert_eq!(FrameFormat::parse("rgba").unwrap(), FrameFormat::Rgba);
        assert_eq!(FrameFormat::parse("rgba8").unwrap(), FrameFormat::Rgba);
        assert_eq!(FrameFormat::parse("pam").unwrap(), FrameFormat::Pam);
        assert_eq!(FrameFormat::parse("png").unwrap(), FrameFormat::Png);
        assert_eq!(FrameFormat::Rgba.as_str(), "rgba");
        assert_eq!(FrameFormat::Pam.as_str(), "pam");
        assert_eq!(FrameFormat::Png.as_str(), "png");
        for bad in ["", "PNG", "gif", "rgba16"] {
            let err = FrameFormat::parse(bad).unwrap_err();
            assert_eq!(err.exit_code(), 2, "{bad}: {err}");
        }
    }

    /// The frame sink renders the page draw list, so it only exists together
    /// with --with-arkui, and every frame knob requires --frame-out.  Each
    /// combination is a usage error, never a silently ignored flag.
    #[test]
    fn frame_options_require_arkui_and_frame_out() {
        let root = std::env::temp_dir().join(format!("hapsim-plan-frame-{}", std::process::id()));

        let mut o = opts(&root);
        o.frame_out = Some(PathBuf::from("frame.rgba"));
        let err = o.plan().unwrap_err();
        assert!(err.to_string().contains("--with-arkui"), "{err}");

        for set in [
            |o: &mut Options| o.frame_size = Some((64, 48)),
            |o: &mut Options| o.frame_format = Some(FrameFormat::Png),
            |o: &mut Options| o.frame_force = true,
        ] {
            let mut o = opts(&root);
            o.with_arkui = true;
            set(&mut o);
            let err = o.plan().unwrap_err();
            assert!(err.to_string().contains("--frame-out"), "{err}");
            assert_eq!(err.exit_code(), 2);
        }
    }

    /// A relative --frame-out is resolved under the instance directory (the
    /// containment root the engine enforces with realpath); the conf grammar's
    /// reserved sequences are rejected before the engine sees them.
    #[test]
    fn frame_out_is_resolved_under_the_instance_directory() {
        let root = std::env::temp_dir().join(format!("hapsim-plan-frameout-{}", std::process::id()));
        let mut o = opts(&root);
        o.with_arkui = true;
        o.frame_out = Some(PathBuf::from("shot.rgba"));
        let plan = o.plan().unwrap();
        assert_eq!(
            plan.frame_out.as_deref(),
            Some(root.join("run/com.example.app/shot.rgba").as_path())
        );
        assert_eq!(plan.frame_size, (FRAME_DEFAULT_W, FRAME_DEFAULT_H));
        assert_eq!(plan.frame_format, FrameFormat::Rgba);
        assert!(!plan.frame_force);

        for bad in ["${H}/x.rgba", "a\nb.rgba", "x.rgba "] {
            let mut o = opts(&root);
            o.with_arkui = true;
            o.frame_out = Some(PathBuf::from(bad));
            let err = o.plan().unwrap_err();
            assert_eq!(err.exit_code(), 2, "{bad:?}: {err}");
        }
    }

    /// P5-D2: the window facade drives the D1 sink through Window::Show, so
    /// --with-wm without --frame-out is a usage error, never a silent no-op.
    /// The on state is carried into the plan so the launcher writes wm_on=1.
    #[test]
    fn with_wm_requires_frame_out_and_reaches_the_plan() {
        let root = std::env::temp_dir().join(format!("hapsim-plan-wm-{}", std::process::id()));
        let mut o = opts(&root);
        o.with_wm = true;
        let err = o.plan().unwrap_err();
        assert!(err.to_string().contains("--frame-out"), "{err}");
        assert_eq!(err.exit_code(), 2);

        let mut o = opts(&root);
        o.with_arkui = true;
        o.frame_out = Some(PathBuf::from("frame.rgba"));
        o.with_wm = true;
        let plan = o.plan().unwrap();
        assert!(plan.with_wm);
        assert!(plan.frame_out.is_some());

        // Off stays off: the default plan never sets the switch.
        assert!(!opts(&root).plan().unwrap().with_wm);
    }
}
