//! Host-only, deterministic replay of an O5 recording (DESIGN §P7-A §2/§5).
//!
//! Replay is a pure data materialization: no hdc, emulator, uitest, engine,
//! sysroot or image is touched.  Validation is fail-closed and ordered:
//! manifest -> `--bundle` -> `SHA256SUMS` -> frames -> UITree/canonical ->
//! order -> inputs -> final state -> extra files.  Output is all-or-nothing:
//! everything is written into a temporary directory and renamed into place
//! only after the last check passes.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use hapsim_install::sha256::{sha256_hex, Sha256};
use hapsim_plan::FrameFormat;
use hapsim_profile::json::{self, Json};

use crate::canon::canonical_capped;
use crate::manifest::{
    to_bytes, InputEvents, Manifest, ASSET_MAX_BYTES, LOG_MAX_BYTES, MAX_DECODED_BYTES,
    MANIFEST_MAX_BYTES, SHA256SUMS_MAX_BYTES, SHA256SUMS_MAX_LINES, SHA256SUMS_MAX_TOTAL_BYTES,
    TREE_MAX_BYTES,
};
use crate::png::{
    decode_d1_png, encode_d1_png, encode_pam_file, encode_rgba_file, FRAME_MAX_PNG_BYTES,
};
use crate::{
    sanitize_event_value, O5Error, ASSET_EXTRA, ASSET_MISSING, ASSET_SHA_MISMATCH,
    ASSET_TOO_LARGE, ASSET_UNSAFE_PATH, BUNDLE_MISMATCH, CANON_MISMATCH, FINAL_STATE_MISMATCH,
    FRAME_DECODE_FAILED, FRAME_ORDER, FRAME_SHA_MISMATCH, FRAME_SIZE_INVALID, INPUT_INVALID,
    LOG_INVALID, MANIFEST_INVALID, MANIFEST_MISSING, OUT_EXISTS, SHA256SUMS_INVALID,
    SHA256SUMS_TOO_LARGE, UITREE_INVALID, UITREE_SHA_MISMATCH, WRITE_FAILED,
};

const O_NOFOLLOW: i32 = 0o400000;
const EXIT_MISMATCH: u8 = 1;
#[cfg(test)]
const EXIT_INVALID: u8 = 2;

#[derive(Debug, Clone)]
pub struct ReplayRequest {
    pub bundle: String,
    pub manifest: PathBuf,
    pub out: Option<PathBuf>,
    pub frame_format: FrameFormat,
    pub force: bool,
}

#[derive(Debug, Clone)]
pub struct ReplayResult {
    pub document: Json,
    pub exit: u8,
}

struct Context {
    base: PathBuf,
    referenced: std::collections::BTreeSet<String>,
    budget: usize,
}

/// Run a replay and return the one stdout document plus the process exit code.
pub fn replay(request: &ReplayRequest) -> ReplayResult {
    match replay_inner(request) {
        Ok(document) => ReplayResult { document, exit: 0 },
        Err(error) => {
            eprintln!(
                "HAPSIM-REPLAY-FAIL reason={} detail={}",
                error.reason,
                sanitize_event_value(&error.detail)
            );
            let mut root = BTreeMap::new();
            root.insert("schemaVersion".to_string(), Json::Num(1.0));
            root.insert(
                "kind".to_string(),
                Json::Str("hapsim-o5-replay".to_string()),
            );
            root.insert("bundle".to_string(), Json::Str(request.bundle.clone()));
            root.insert(
                "manifest".to_string(),
                Json::Str(request.manifest.display().to_string()),
            );
            root.insert("exitCode".to_string(), Json::Num(error.exit as f64));
            root.insert(
                "failureReason".to_string(),
                Json::Str(error.reason.to_string()),
            );
            root.insert(
                "failureDetail".to_string(),
                Json::Str(error.detail.clone()),
            );
            ReplayResult {
                document: Json::Obj(root),
                exit: error.exit,
            }
        }
    }
}

fn invalid(reason: &'static str, detail: impl Into<String>) -> O5Error {
    O5Error::invalid(reason, detail)
}

fn mismatch(reason: &'static str, detail: impl Into<String>) -> O5Error {
    O5Error::new(reason, detail, EXIT_MISMATCH)
}

fn replay_inner(request: &ReplayRequest) -> Result<Json, O5Error> {
    // 1. manifest.json itself.
    let manifest_bytes = read_manifest(&request.manifest)?;
    let manifest_sha = sha256_hex(&manifest_bytes);
    let manifest = Manifest::parse(&manifest_bytes)?;
    let base = canonical_base(&request.manifest)?;
    eprintln!(
        "HAPSIM-REPLAY-START bundle={} manifest={} manifest_sha256={}",
        sanitize_event_value(&request.bundle),
        sanitize_event_value(&request.manifest.display().to_string()),
        manifest_sha
    );

    // 2. bundle binding, then SHA256SUMS if present (it must then cover
    //    manifest.json itself, or a deleted line would unhook the manifest).
    if request.bundle != manifest.bundle {
        return Err(invalid(
            BUNDLE_MISMATCH,
            format!(
                "--bundle '{}' does not match manifest bundle '{}'",
                request.bundle, manifest.bundle
            ),
        ));
    }
    let mut ctx = Context {
        base: base.clone(),
        referenced: std::collections::BTreeSet::new(),
        budget: MAX_DECODED_BYTES,
    };
    verify_sha256sums(&ctx.base, &manifest)?;

    // Output existence is a usage/input refusal; checking it before parsing
    // frames keeps a doomed run from doing any decode work.
    let out = match &request.out {
        Some(path) => path.clone(),
        None => canonical_base(&request.manifest)?.join("replay"),
    };
    prepare_out(&out, request.force)?;
    let temp = create_temp_dir(&out)?;
    let result = materialize(request, &manifest, &manifest_sha, &mut ctx, &out, &temp);
    match result {
        Ok(steps_doc) => {
            // Publish atomically: the temp tree becomes <out>.
            if out.exists() {
                fs::remove_dir_all(&out).map_err(|err| {
                    invalid(WRITE_FAILED, format!("cannot replace {}: {err}", out.display()))
                })?;
            }
            fs::rename(&temp, &out).map_err(|err| {
                let _ = fs::remove_dir_all(&temp);
                invalid(WRITE_FAILED, format!("cannot publish {}: {err}", out.display()))
            })?;
            let replay_sha = steps_doc.0;
            let document = steps_doc.1;
            eprintln!(
                "HAPSIM-REPLAY-DONE steps={} frames={} out={} report_sha256={}",
                manifest.steps.len(),
                manifest.steps.len(),
                sanitize_event_value(&out.display().to_string()),
                replay_sha
            );
            Ok(document)
        }
        Err(error) => {
            let _ = fs::remove_dir_all(&temp);
            Err(error)
        }
    }
}

fn read_manifest(path: &Path) -> Result<Vec<u8>, O5Error> {
    let meta = fs::symlink_metadata(path).map_err(|err| {
        invalid(
            MANIFEST_MISSING,
            format!("cannot stat {}: {err}", path.display()),
        )
    })?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(invalid(
            MANIFEST_MISSING,
            format!("{} is not a regular file", path.display()),
        ));
    }
    if meta.len() > MANIFEST_MAX_BYTES as u64 {
        return Err(invalid(
            MANIFEST_INVALID,
            format!(
                "manifest is {} bytes (limit {MANIFEST_MAX_BYTES})",
                meta.len()
            ),
        ));
    }
    fs::read(path).map_err(|err| invalid(MANIFEST_MISSING, format!("cannot read: {err}")))
}

fn canonical_base(manifest: &Path) -> Result<PathBuf, O5Error> {
    let parent = manifest.parent().unwrap_or_else(|| Path::new("."));
    let base = fs::canonicalize(if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    })
    .map_err(|err| invalid(MANIFEST_MISSING, format!("fixture dir: {err}")))?;
    let meta = fs::metadata(&base)
        .map_err(|err| invalid(MANIFEST_MISSING, format!("fixture dir: {err}")))?;
    if !meta.is_dir() {
        return Err(invalid(MANIFEST_MISSING, "manifest parent is not a directory"));
    }
    Ok(base)
}

/// String-level safety check for a manifest-relative asset path.  This runs
/// before the `<seq4>-<id>` naming check, so a hostile path is always reported
/// as `asset-unsafe-path` rather than a mere naming/order problem.
fn validate_rel(rel: &str) -> Result<(), O5Error> {
    let unsafe_path = |detail: String| invalid(ASSET_UNSAFE_PATH, detail);
    if rel.is_empty() || rel.len() > 4096 {
        return Err(unsafe_path(format!("path '{rel}' has an invalid length")));
    }
    if rel.starts_with('/') {
        return Err(unsafe_path(format!("path '{rel}' is absolute")));
    }
    if rel.as_bytes().get(1) == Some(&b':') {
        return Err(unsafe_path(format!("path '{rel}' has a drive prefix")));
    }
    if rel.contains('\\') {
        return Err(unsafe_path(format!("path '{rel}' contains a backslash")));
    }
    if rel.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(unsafe_path("path contains a control byte".to_string()));
    }
    for component in rel.split('/') {
        if component.is_empty() || component == "." || component == ".." {
            return Err(unsafe_path(format!(
                "path '{rel}' has a non-normal component"
            )));
        }
    }
    Ok(())
}

/// Resolve a manifest-relative asset path.  Rejects everything
/// [`validate_rel`] rejects, plus symlinked components and any real path that
/// escapes the fixture directory.
fn resolve_asset(base: &Path, rel: &str) -> Result<PathBuf, O5Error> {
    validate_rel(rel)?;
    let mut path = base.to_path_buf();
    for component in rel.split('/') {
        path.push(component);
        match fs::symlink_metadata(&path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(invalid(
                        ASSET_UNSAFE_PATH,
                        format!("path '{}' contains a symlink", path.display()),
                    ));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(invalid(
                    ASSET_MISSING,
                    format!("{rel}: no such asset ({err})"),
                ))
            }
            Err(err) => {
                return Err(invalid(
                    ASSET_MISSING,
                    format!("{rel}: cannot stat ({err})"),
                ))
            }
        }
    }
    let meta = fs::symlink_metadata(&path)
        .map_err(|err| invalid(ASSET_MISSING, format!("{rel}: {err}")))?;
    if !meta.is_file() {
        return Err(invalid(ASSET_MISSING, format!("{rel} is not a regular file")));
    }
    let real = fs::canonicalize(&path)
        .map_err(|err| invalid(ASSET_MISSING, format!("{rel}: {err}")))?;
    if !real.starts_with(base) {
        return Err(invalid(
            ASSET_UNSAFE_PATH,
            format!("path '{rel}' escapes the fixture directory"),
        ));
    }
    Ok(path)
}

fn read_capped(path: &Path, rel: &str, cap: usize, reason: &'static str) -> Result<Vec<u8>, O5Error> {
    let meta = fs::symlink_metadata(path)
        .map_err(|err| invalid(ASSET_MISSING, format!("{rel}: {err}")))?;
    if meta.len() > cap as u64 {
        return Err(invalid(
            reason,
            format!("{rel} is {} bytes (limit {cap})", meta.len()),
        ));
    }
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW)
        .open(path)
        .map_err(|err| invalid(ASSET_MISSING, format!("{rel}: {err}")))?;
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(cap as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| invalid(ASSET_MISSING, format!("{rel}: {err}")))?;
    if bytes.len() > cap {
        return Err(invalid(
            reason,
            format!("{rel} grew past {cap} bytes while reading"),
        ));
    }
    Ok(bytes)
}

fn verify_sha256sums(base: &Path, manifest: &Manifest) -> Result<(), O5Error> {
    let path = base.join("SHA256SUMS");
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(invalid(ASSET_MISSING, format!("SHA256SUMS: {err}"))),
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(invalid(
            ASSET_UNSAFE_PATH,
            "SHA256SUMS is not a regular file",
        ));
    }
    // The list itself is bounded before it is read; a huge list is refused
    // rather than parsed and then acted on.
    if meta.len() > SHA256SUMS_MAX_BYTES as u64 {
        return Err(invalid(
            SHA256SUMS_TOO_LARGE,
            format!(
                "SHA256SUMS is {} bytes (limit {SHA256SUMS_MAX_BYTES}), rejected before reading",
                meta.len()
            ),
        ));
    }
    let bytes = read_capped(
        &path,
        "SHA256SUMS",
        SHA256SUMS_MAX_BYTES,
        SHA256SUMS_TOO_LARGE,
    )?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| invalid(SHA256SUMS_INVALID, "SHA256SUMS is not UTF-8"))?;
    if text.lines().count() > SHA256SUMS_MAX_LINES {
        return Err(invalid(
            SHA256SUMS_TOO_LARGE,
            format!(
                "SHA256SUMS has {} lines (limit {SHA256SUMS_MAX_LINES})",
                text.lines().count()
            ),
        ));
    }
    // Pass 1: resolve and stat every listed path, judging both the per-asset
    // cap and the aggregate before any asset is read.
    let mut checked: Vec<(String, String, PathBuf, usize, &'static str)> = Vec::new();
    let mut total: usize = bytes.len();
    for (number, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let (hex, rel) = line
            .split_once("  ")
            .or_else(|| line.split_once(' '))
            .ok_or_else(|| {
                invalid(
                    SHA256SUMS_INVALID,
                    format!("SHA256SUMS line {} is malformed", number + 1),
                )
            })?;
        let hex = hex.trim();
        let rel = rel.trim();
        if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
            return Err(invalid(
                SHA256SUMS_INVALID,
                format!("SHA256SUMS line {} has a bad digest", number + 1),
            ));
        }
        let (cap, reason) = declared_cap(manifest, rel);
        let asset = resolve_asset(base, rel)?;
        let size = match fs::symlink_metadata(&asset) {
            Ok(meta) if meta.is_file() => meta.len(),
            Ok(_) => {
                return Err(invalid(
                    ASSET_MISSING,
                    format!("{rel} is not a regular file"),
                ))
            }
            Err(err) => return Err(invalid(ASSET_MISSING, format!("{rel}: {err}"))),
        };
        if size > cap as u64 {
            return Err(invalid(
                reason,
                format!(
                    "{rel} is {size} bytes (limit {cap}), rejected before reading"
                ),
            ));
        }
        total = total.saturating_add(size as usize);
        if total > SHA256SUMS_MAX_TOTAL_BYTES {
            return Err(invalid(
                SHA256SUMS_TOO_LARGE,
                format!(
                    "SHA256SUMS lists more than {SHA256SUMS_MAX_TOTAL_BYTES} bytes of assets"
                ),
            ));
        }
        checked.push((hex.to_string(), rel.to_string(), asset, cap, reason));
    }
    // A list that exists must anchor the manifest itself.  Without this rule
    // deleting the one `manifest.json` line would leave every non-consumed
    // manifest field (module, ability, environment, recordScript) unanchored
    // while the replay still exits 0.  A missing list stays optional, but then
    // replay only proves the fixture is self-consistent.
    if !checked.iter().any(|(_, rel, _, _, _)| rel == "manifest.json") {
        return Err(invalid(
            SHA256SUMS_INVALID,
            "SHA256SUMS exists but does not list manifest.json",
        ));
    }
    // Pass 2: stream each digest now that every size is bounded.
    for (hex, rel, asset, cap, reason) in checked {
        let actual = sha256_of(&asset, &rel, cap, reason)?;
        if actual != hex {
            return Err(mismatch(
                ASSET_SHA_MISMATCH,
                format!("{rel}: SHA256SUMS {hex}, actual {actual}"),
            ));
        }
    }
    Ok(())
}

/// The cap and refusal reason for a path named in `SHA256SUMS`.  Paths the
/// manifest declares use the cap of their asset kind; anything else is
/// recording evidence (logs are exempt from the manifest, `emulator/` is
/// provenance) and is still bounded by the generic asset cap.
fn declared_cap(manifest: &Manifest, rel: &str) -> (usize, &'static str) {
    if rel == "manifest.json" {
        return (MANIFEST_MAX_BYTES, MANIFEST_INVALID);
    }
    for step in &manifest.steps {
        if rel == step.frame.path {
            return (FRAME_MAX_PNG_BYTES, FRAME_SIZE_INVALID);
        }
        if rel == step.uitree.raw {
            return (TREE_MAX_BYTES, UITREE_INVALID);
        }
        if rel == step.uitree.canon {
            return (TREE_MAX_BYTES, CANON_MISMATCH);
        }
        if step.log.as_ref().is_some_and(|log| rel == log.path) {
            return (LOG_MAX_BYTES, LOG_INVALID);
        }
    }
    if rel == manifest.inputs_path {
        return (MANIFEST_MAX_BYTES, INPUT_INVALID);
    }
    (ASSET_MAX_BYTES, ASSET_TOO_LARGE)
}

/// Stream a file's SHA-256 in fixed-size chunks.  `cap` is the cap already
/// judged from the file's metadata; the read count guards against growth.
fn sha256_of(
    path: &Path,
    rel: &str,
    cap: usize,
    reason: &'static str,
) -> Result<String, O5Error> {
    let mut file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW)
        .open(path)
        .map_err(|err| invalid(ASSET_MISSING, format!("{rel}: {err}")))?;
    let mut hasher = Sha256::new();
    let mut chunk = [0u8; 64 * 1024];
    let mut read = 0usize;
    loop {
        let n = file
            .read(&mut chunk)
            .map_err(|err| invalid(ASSET_MISSING, format!("{rel}: {err}")))?;
        if n == 0 {
            break;
        }
        read += n;
        if read > cap {
            return Err(invalid(
                reason,
                format!("{rel} grew past {cap} bytes while reading"),
            ));
        }
        hasher.update(&chunk[..n]);
    }
    Ok(hasher.finish_hex())
}

/// Validate the output location before any materialization.
fn prepare_out(out: &Path, force: bool) -> Result<(), O5Error> {
    match fs::symlink_metadata(out) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(invalid(OUT_EXISTS, format!("{} exists", out.display())));
            }
            if !force {
                return Err(invalid(
                    OUT_EXISTS,
                    format!("{} already exists (use --force)", out.display()),
                ));
            }
            // --force never turns into "delete an arbitrary directory": only
            // an empty directory or a previous replay output is replaced.
            let mut empty = true;
            let mut replay = false;
            for entry in fs::read_dir(out)
                .map_err(|err| invalid(OUT_EXISTS, format!("{}: {err}", out.display())))?
            {
                let entry = entry
                    .map_err(|err| invalid(OUT_EXISTS, format!("{}: {err}", out.display())))?;
                empty = false;
                if entry.file_name() == "replay.json" {
                    replay = true;
                }
            }
            if !empty && !replay {
                return Err(invalid(
                    OUT_EXISTS,
                    format!(
                        "{} is neither empty nor a previous replay output; refusing --force",
                        out.display()
                    ),
                ));
            }
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(invalid(OUT_EXISTS, format!("{}: {err}", out.display()))),
    }
}

fn create_temp_dir(out: &Path) -> Result<PathBuf, O5Error> {
    let parent = out.parent().unwrap_or_else(|| Path::new("."));
    let name = out
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("replay");
    for attempt in 0..1024 {
        let candidate = parent.join(format!(".{name}.hapsim-replay-tmp-{}-{attempt}", std::process::id()));
        match fs::DirBuilder::new().mode(0o700).create(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(invalid(
                    WRITE_FAILED,
                    format!("cannot create {}: {err}", candidate.display()),
                ))
            }
        }
    }
    Err(invalid(WRITE_FAILED, "cannot allocate a temporary output directory"))
}

fn materialize(
    request: &ReplayRequest,
    manifest: &Manifest,
    manifest_sha: &str,
    ctx: &mut Context,
    out: &Path,
    temp: &Path,
) -> Result<(String, Json), O5Error> {
    let frames_dir = temp.join("frames");
    let uitree_dir = temp.join("uitree");
    for dir in [&frames_dir, &uitree_dir] {
        fs::DirBuilder::new()
            .mode(0o700)
            .create(dir)
            .map_err(|err| invalid(WRITE_FAILED, format!("{}: {err}", dir.display())))?;
    }

    let mut written: Vec<(String, String)> = Vec::new();
    let mut steps_json = Vec::with_capacity(manifest.steps.len());
    let mut last_canon = String::new();
    let mut last_frame = String::new();
    let mut event_refs = std::collections::BTreeSet::new();

    for step in &manifest.steps {
        let seq = step.seq;
        validate_rel(&step.frame.path)?;
        validate_rel(&step.uitree.raw)?;
        validate_rel(&step.uitree.canon)?;
        if let Some(log) = &step.log {
            validate_rel(&log.path)?;
        }
        let expected_frame = format!("frames/{seq:04}-{}.png", step.id);
        let expected_raw = format!("uitree/{seq:04}-{}.json", step.id);
        let expected_canon = format!("uitree/{seq:04}-{}.canon.txt", step.id);
        if step.frame.path != expected_frame
            || step.uitree.raw != expected_raw
            || step.uitree.canon != expected_canon
        {
            return Err(invalid(
                FRAME_ORDER,
                format!("step {seq} asset names do not match the <seq4>-<id> convention"),
            ));
        }
        if let Some(log) = &step.log {
            let expected = format!("logs/{seq:04}-{}.hilog.txt", step.id);
            if log.path != expected {
                return Err(invalid(
                    FRAME_ORDER,
                    format!("step {seq} log name does not match the convention"),
                ));
            }
        }

        // --- frame -----------------------------------------------------
        let frame_path = resolve_asset(&ctx.base, &step.frame.path)?;
        ctx.referenced.insert(step.frame.path.clone());
        let frame_meta = fs::metadata(&frame_path)
            .map_err(|err| invalid(ASSET_MISSING, format!("{}: {err}", step.frame.path)))?;
        if frame_meta.len() > FRAME_MAX_PNG_BYTES as u64 {
            return Err(invalid(
                FRAME_SIZE_INVALID,
                format!(
                    "{} is {} bytes (limit {FRAME_MAX_PNG_BYTES})",
                    step.frame.path,
                    frame_meta.len()
                ),
            ));
        }
        let frame_bytes = read_capped(
            &frame_path,
            &step.frame.path,
            FRAME_MAX_PNG_BYTES,
            FRAME_SIZE_INVALID,
        )?;
        let actual_frame_sha = sha256_hex(&frame_bytes);
        if actual_frame_sha != step.frame.sha256 {
            return Err(mismatch(
                FRAME_SHA_MISMATCH,
                format!(
                    "step {seq}: manifest {}, actual {actual_frame_sha}",
                    step.frame.sha256
                ),
            ));
        }
        let decoded = decode_d1_png(&frame_bytes, &mut ctx.budget)?;
        if decoded.width != step.frame.width || decoded.height != step.frame.height {
            return Err(invalid(
                FRAME_SIZE_INVALID,
                format!(
                    "step {seq}: PNG is {}x{}, manifest says {}x{}",
                    decoded.width, decoded.height, step.frame.width, step.frame.height
                ),
            ));
        }
        let reencoded = encode_d1_png(decoded.width, decoded.height, &decoded.rgba)?;
        if sha256_hex(&reencoded) != step.frame.sha256 {
            return Err(invalid(
                FRAME_DECODE_FAILED,
                format!("step {seq}: re-encoded frame differs from the recording"),
            ));
        }
        let (frame_name, frame_out) = match request.frame_format {
            FrameFormat::Png => (format!("{seq:04}-{}.png", step.id), reencoded),
            FrameFormat::Rgba => (
                format!("{seq:04}-{}.rgba", step.id),
                encode_rgba_file(decoded.width, decoded.height, seq, &decoded.rgba),
            ),
            FrameFormat::Pam => (
                format!("{seq:04}-{}.pam", step.id),
                encode_pam_file(decoded.width, decoded.height, &decoded.rgba),
            ),
        };
        write_0600(&frames_dir.join(&frame_name), &frame_out)?;
        written.push((format!("frames/{frame_name}"), sha256_hex(&frame_out)));
        last_frame = step.frame.sha256.clone();
        eprintln!(
            "HAPSIM-REPLAY-FRAME seq={seq} sha256={} ok",
            step.frame.sha256
        );

        // --- UITree raw + canonical ------------------------------------
        let raw_path = resolve_asset(&ctx.base, &step.uitree.raw)?;
        ctx.referenced.insert(step.uitree.raw.clone());
        let raw_bytes = read_capped(&raw_path, &step.uitree.raw, TREE_MAX_BYTES, UITREE_INVALID)?;
        let actual_raw_sha = sha256_hex(&raw_bytes);
        if let Some(want) = &step.uitree.raw_sha256 {
            if actual_raw_sha != *want {
                return Err(mismatch(
                    UITREE_SHA_MISMATCH,
                    format!("step {seq}: manifest {want}, actual {actual_raw_sha}"),
                ));
            }
        }
        let raw_text = std::str::from_utf8(&raw_bytes)
            .map_err(|_| invalid(UITREE_INVALID, format!("step {seq} raw tree is not UTF-8")))?;
        let tree = json::parse(raw_text)
            .map_err(|err| invalid(UITREE_INVALID, format!("step {seq} raw tree JSON: {err}")))?;
        let computed = canonical_capped(&tree)
            .map_err(|detail| invalid(UITREE_INVALID, format!("step {seq}: {detail}")))?;

        let canon_path = resolve_asset(&ctx.base, &step.uitree.canon)?;
        ctx.referenced.insert(step.uitree.canon.clone());
        let canon_bytes = read_capped(
            &canon_path,
            &step.uitree.canon,
            TREE_MAX_BYTES,
            CANON_MISMATCH,
        )?;
        let actual_canon_sha = sha256_hex(&canon_bytes);
        if actual_canon_sha != step.uitree.canon_sha256 {
            return Err(mismatch(
                CANON_MISMATCH,
                format!(
                    "step {seq}: manifest {}, actual {actual_canon_sha}",
                    step.uitree.canon_sha256
                ),
            ));
        }
        if canon_bytes != computed.as_bytes() {
            return Err(mismatch(
                CANON_MISMATCH,
                format!("step {seq}: canonical file does not match the raw tree"),
            ));
        }
        let canon_name = format!("{seq:04}-{}.canon.txt", step.id);
        write_0600(&uitree_dir.join(&canon_name), &canon_bytes)?;
        written.push((format!("uitree/{canon_name}"), actual_canon_sha.clone()));
        last_canon = actual_canon_sha.clone();
        eprintln!(
            "HAPSIM-REPLAY-UITREE seq={seq} canon_sha256={} ok",
            actual_canon_sha
        );

        // --- optional log ----------------------------------------------
        if let Some(log) = &step.log {
            let log_path = resolve_asset(&ctx.base, &log.path)?;
            ctx.referenced.insert(log.path.clone());
            let log_meta = fs::metadata(&log_path)
                .map_err(|err| invalid(ASSET_MISSING, format!("{}: {err}", log.path)))?;
            if log_meta.len() > LOG_MAX_BYTES as u64 {
                return Err(invalid(
                    LOG_INVALID,
                    format!(
                        "{} is {} bytes (limit {})",
                        log.path,
                        log_meta.len(),
                        LOG_MAX_BYTES
                    ),
                ));
            }
            let log_bytes = read_capped(
                &log_path,
                &log.path,
                LOG_MAX_BYTES,
                LOG_INVALID,
            )?;
            if sha256_hex(&log_bytes) != log.sha256 {
                return Err(mismatch(
                    ASSET_SHA_MISMATCH,
                    format!("step {seq}: log sha mismatch"),
                ));
            }
            if String::from_utf8_lossy(&log_bytes).lines().count()
                > crate::manifest::LOG_MAX_LINES
            {
                return Err(invalid(
                    LOG_INVALID,
                    format!("{} has too many lines", log.path),
                ));
            }
        }

        for reference in &step.inputs {
            if !event_refs.insert(*reference) {
                return Err(invalid(
                    FRAME_ORDER,
                    format!("step {seq}: input {reference} is referenced twice"),
                ));
            }
        }

        let mut step_json = BTreeMap::new();
        step_json.insert("seq".to_string(), Json::Num(seq as f64));
        step_json.insert("id".to_string(), Json::Str(step.id.clone()));
        step_json.insert(
            "frame".to_string(),
            Json::Str(format!("frames/{frame_name}")),
        );
        step_json.insert(
            "frameSha256".to_string(),
            Json::Str(step.frame.sha256.clone()),
        );
        step_json.insert(
            "canon".to_string(),
            Json::Str(format!("uitree/{canon_name}")),
        );
        step_json.insert(
            "canonSha256".to_string(),
            Json::Str(actual_canon_sha),
        );
        steps_json.push(Json::Obj(step_json));
    }

    // --- inputs ---------------------------------------------------------
    validate_rel(&manifest.inputs_path)?;
    let inputs_path = resolve_asset(&ctx.base, &manifest.inputs_path)?;
    ctx.referenced.insert(manifest.inputs_path.clone());
    let inputs_bytes = read_capped(
        &inputs_path,
        &manifest.inputs_path,
        MANIFEST_MAX_BYTES,
        INPUT_INVALID,
    )?;
    let actual_inputs_sha = sha256_hex(&inputs_bytes);
    if actual_inputs_sha != manifest.inputs_sha256 {
        return Err(mismatch(
            ASSET_SHA_MISMATCH,
            format!(
                "{}: manifest {}, actual {actual_inputs_sha}",
                manifest.inputs_path, manifest.inputs_sha256
            ),
        ));
    }
    let inputs = InputEvents::parse(&inputs_bytes)
        .map_err(|err| invalid(INPUT_INVALID, err.detail))?;
    let (width, height) = (manifest.device_size[0], manifest.device_size[1]);
    // References are one-to-one with events: every event is referenced by a
    // step, and every `steps[].inputs` entry resolves to an existing event.
    let event_seqs: std::collections::BTreeSet<u32> =
        inputs.events.iter().map(|event| event.seq).collect();
    for step in &manifest.steps {
        for reference in &step.inputs {
            if !event_seqs.contains(reference) {
                return Err(invalid(
                    INPUT_INVALID,
                    format!(
                        "step {} references input event {reference}, which does not exist",
                        step.seq
                    ),
                ));
            }
        }
    }
    for event in &inputs.events {
        if !event_refs.contains(&event.seq) {
            return Err(invalid(
                INPUT_INVALID,
                format!("event {} is not referenced by any step", event.seq),
            ));
        }
        if event.x < 0 || event.y < 0 || event.x >= width || event.y >= height {
            return Err(invalid(
                INPUT_INVALID,
                format!("event {} coordinate is outside the device", event.seq),
            ));
        }
        let step = manifest
            .steps
            .iter()
            .find(|step| step.id == event.step_id)
            .ok_or_else(|| {
                invalid(
                    INPUT_INVALID,
                    format!("event {} names unknown step '{}'", event.seq, event.step_id),
                )
            })?;
        if event.canon_sha256 != step.uitree.canon_sha256 {
            return Err(mismatch(
                CANON_MISMATCH,
                format!(
                    "event {} canonical sha does not match step '{}'",
                    event.seq, event.step_id
                ),
            ));
        }
    }

    // --- final state ----------------------------------------------------
    if last_canon != manifest.final_canon_sha256 || last_frame != manifest.final_frame_sha256 {
        return Err(mismatch(
            FINAL_STATE_MISMATCH,
            format!(
                "final canon {last_canon}/{}, frame {last_frame}/{}",
                manifest.final_canon_sha256, manifest.final_frame_sha256
            ),
        ));
    }

    // --- extra files ----------------------------------------------------
    scan_extras(ctx)?;

    // --- replay.json ----------------------------------------------------
    let mut root = BTreeMap::new();
    root.insert("schemaVersion".to_string(), Json::Num(1.0));
    root.insert(
        "kind".to_string(),
        Json::Str("hapsim-o5-replay".to_string()),
    );
    root.insert("bundle".to_string(), Json::Str(manifest.bundle.clone()));
    root.insert("module".to_string(), Json::Str(manifest.module.clone()));
    root.insert("ability".to_string(), Json::Str(manifest.ability.clone()));
    root.insert("manifestSha256".to_string(), Json::Str(manifest_sha.to_string()));
    root.insert(
        "frameFormat".to_string(),
        Json::Str(request.frame_format.as_str().to_string()),
    );
    root.insert("steps".to_string(), Json::Arr(steps_json.clone()));
    root.insert(
        "inputsSha256".to_string(),
        Json::Str(actual_inputs_sha),
    );
    root.insert("finalCanonSha256".to_string(), Json::Str(last_canon));
    root.insert("finalFrameSha256".to_string(), Json::Str(last_frame));
    root.insert("exitCode".to_string(), Json::Num(0.0));
    let replay_doc = Json::Obj(root);
    let replay_bytes = to_bytes(&replay_doc);
    write_0600(&temp.join("replay.json"), &replay_bytes)?;
    written.push(("replay.json".to_string(), sha256_hex(&replay_bytes)));

    // --- output SHA256SUMS ---------------------------------------------
    written.sort();
    let mut sums = String::new();
    for (name, sha) in &written {
        sums.push_str(sha);
        sums.push_str("  ");
        sums.push_str(name);
        sums.push('\n');
    }
    write_0600(&temp.join("SHA256SUMS"), sums.as_bytes())?;

    // The stdout document mirrors replay.json plus the output location.
    let mut doc = match replay_doc {
        Json::Obj(map) => map,
        _ => unreachable!(),
    };
    doc.insert(
        "out".to_string(),
        Json::Str(out.display().to_string()),
    );
    doc.insert(
        "manifest".to_string(),
        Json::Str(request.manifest.display().to_string()),
    );
    Ok((sha256_hex(&replay_bytes), Json::Obj(doc)))
}

fn scan_extras(ctx: &Context) -> Result<(), O5Error> {
    // `logs/` is optional evidence: a real recording writes hilog ring slices
    // there and keeps them out of the deterministic manifest (they carry
    // timestamps), so unreferenced log files are not an `asset-extra` error.
    for dir in ["frames", "uitree", "input"] {
        let path = ctx.base.join(dir);
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => return Err(invalid(ASSET_MISSING, format!("{dir}: {err}"))),
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(invalid(
                ASSET_UNSAFE_PATH,
                format!("{dir} is not a real directory"),
            ));
        }
        for entry in
            fs::read_dir(&path).map_err(|err| invalid(ASSET_MISSING, format!("{dir}: {err}")))?
        {
            let entry = entry.map_err(|err| invalid(ASSET_MISSING, format!("{dir}: {err}")))?;
            let kind = entry
                .file_type()
                .map_err(|err| invalid(ASSET_MISSING, format!("{dir}: {err}")))?;
            let name = entry.file_name();
            let name = name.to_str().ok_or_else(|| {
                invalid(ASSET_UNSAFE_PATH, format!("{dir} contains a non-UTF-8 name"))
            })?;
            if kind.is_symlink() {
                return Err(invalid(
                    ASSET_UNSAFE_PATH,
                    format!("{dir}/{name} is a symlink"),
                ));
            }
            if !kind.is_file() {
                return Err(invalid(
                    ASSET_EXTRA,
                    format!("{dir}/{name} is not a regular file"),
                ));
            }
            let rel = format!("{dir}/{name}");
            if !ctx.referenced.contains(&rel) {
                return Err(invalid(
                    ASSET_EXTRA,
                    format!("{rel} is not referenced by the manifest"),
                ));
            }
        }
    }
    Ok(())
}

fn write_0600(path: &Path, bytes: &[u8]) -> Result<(), O5Error> {
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(O_NOFOLLOW)
        .open(path)
        .map_err(|err| invalid(WRITE_FAILED, format!("{}: {err}", path.display())))?;
    file.write_all(bytes)
        .map_err(|err| invalid(WRITE_FAILED, format!("{}: {err}", path.display())))?;
    let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    Ok(())
}

// Keep the unused-import lint honest for a file that documents its refusal.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{Environment, Event, FrameRef, ImageRef, InputEvents, Step, TreeRef};

    fn sha(data: &[u8]) -> String {
        sha256_hex(data)
    }

    struct Fixture {
        root: tempdir::TempDir,
    }

    /// Tiny local temp-dir helper (no external crate).
    mod tempdir {
        use std::path::{Path, PathBuf};
        pub struct TempDir(PathBuf);
        impl TempDir {
            pub fn new() -> TempDir {
                let path = std::env::temp_dir().join(format!(
                    "hapsim-o5-test-{}-{}",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_nanos()
                ));
                std::fs::create_dir(&path).unwrap();
                TempDir(path)
            }
            pub fn path(&self) -> &Path {
                &self.0
            }
        }
        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    fn build_fixture() -> Fixture {
        let fixture = Fixture {
            root: tempdir::TempDir::new(),
        };
        let base = fixture.root.path();
        fs::create_dir(base.join("frames")).unwrap();
        fs::create_dir(base.join("uitree")).unwrap();
        fs::create_dir(base.join("input")).unwrap();

        let w = 16u32;
        let h = 12u32;
        let mut rgba = Vec::new();
        for y in 0..h {
            for x in 0..w {
                rgba.extend_from_slice(&[(x * 13) as u8, (y * 17) as u8, 128, 255]);
            }
        }
        let frame = encode_d1_png(w, h, &rgba).unwrap();
        let tree = format!(
            r#"{{"attributes":{{"id":"","type":"root","text":"","bounds":"[0,0][{w},{h}]"}},"children":[{{"attributes":{{"id":"t","type":"Text","text":"P6-COUNT: 0","bounds":"[1,1][5,4]"}},"children":[]}}]}}"#
        );
        let canon = crate::canon::canonical(&json::parse(&tree).unwrap());
        let events = InputEvents {
            events: vec![Event {
                seq: 1,
                kind: "click".into(),
                id: Some("t".into()),
                x: 3,
                y: 2,
                x2: None,
                y2: None,
                duration_ms: 0,
                velocity: None,
                step_id: "01-home-initial".into(),
                canon_sha256: sha(canon.as_bytes()),
            }],
        };
        let events_bytes = to_bytes(&events.to_json());
        fs::write(base.join("input/events.json"), &events_bytes).unwrap();
        let frame_path = format!("frames/0001-01-home-initial.png");
        let raw_path = "uitree/0001-01-home-initial.json";
        let canon_path = "uitree/0001-01-home-initial.canon.txt";
        fs::write(base.join(&frame_path), &frame).unwrap();
        fs::write(base.join(raw_path), tree.as_bytes()).unwrap();
        fs::write(base.join(canon_path), canon.as_bytes()).unwrap();

        let manifest = Manifest {
            bundle: "com.example.o5".into(),
            module: "entry".into(),
            ability: "EntryAbility".into(),
            hap_sha256: sha(b"hap"),
            hap_size: 3,
            environment: Environment {
                emulator: "test".into(),
                hdc: "test".into(),
                uitest: "test".into(),
                sign_tool: "test".into(),
                system_image: ImageRef {
                    api_version: "1".into(),
                    abi: "x86_64".into(),
                    version: "1".into(),
                    sha256: String::new(),
                },
                profile_path: String::new(),
                profile_sha256: String::new(),
            },
            record_script_path: "builtin:test".into(),
            record_script_sha256: sha(b"script"),
            device_size: [w as i64, h as i64],
            mask_rects: vec![],
            steps: vec![Step {
                seq: 1,
                id: "01-home-initial".into(),
                frame: FrameRef {
                    path: frame_path.clone(),
                    sha256: sha(&frame),
                    width: w,
                    height: h,
                    crop: [0, 0, w as i64, h as i64],
                    mask_rects: vec![],
                },
                uitree: TreeRef {
                    raw: raw_path.into(),
                    raw_sha256: Some(sha(tree.as_bytes())),
                    canon: canon_path.into(),
                    canon_sha256: sha(canon.as_bytes()),
                },
                log: None,
                inputs: vec![1],
            }],
            inputs_path: "input/events.json".into(),
            inputs_sha256: sha(&events_bytes),
            final_canon_sha256: sha(canon.as_bytes()),
            final_frame_sha256: sha(&frame),
        };
        let manifest_bytes = to_bytes(&manifest.to_json());
        fs::write(base.join("manifest.json"), &manifest_bytes).unwrap();

        let mut sums = String::new();
        for rel in [
            "manifest.json",
            frame_path.as_str(),
            raw_path,
            canon_path,
            "input/events.json",
        ] {
            let data = fs::read(base.join(rel)).unwrap();
            sums.push_str(&format!("{}  {}\n", sha(&data), rel));
        }
        fs::write(base.join("SHA256SUMS"), sums).unwrap();
        // Keep the manifest around for tests that mutate it.
        fs::write(base.join("manifest.orig"), &manifest_bytes).unwrap();
        fixture
    }

    fn request(fixture: &Fixture, out: &str) -> ReplayRequest {
        ReplayRequest {
            bundle: "com.example.o5".into(),
            manifest: fixture.root.path().join("manifest.json"),
            out: Some(fixture.root.path().join(out)),
            frame_format: FrameFormat::Png,
            force: false,
        }
    }

    #[test]
    fn replay_accepts_a_fixture_and_is_byte_stable() {
        let fixture = build_fixture();
        let first = replay(&request(&fixture, "out1"));
        assert_eq!(first.exit, 0, "{:?}", first.document);
        let second = replay(&request(&fixture, "out2"));
        assert_eq!(second.exit, 0);
        let diff = |a: &str, b: &str| {
            let a = fs::read(fixture.root.path().join(a)).unwrap();
            let b = fs::read(fixture.root.path().join(b)).unwrap();
            assert_eq!(a, b);
        };
        diff("out1/frames/0001-01-home-initial.png", "out2/frames/0001-01-home-initial.png");
        diff(
            "out1/frames/0001-01-home-initial.png",
            "frames/0001-01-home-initial.png",
        );
        diff("out1/replay.json", "out2/replay.json");
        diff("out1/SHA256SUMS", "out2/SHA256SUMS");
        // Permissions and no partial temp dirs.
        let mode = fs::metadata(fixture.root.path().join("out1"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700);
    }

    #[test]
    fn replay_rejects_a_tampered_frame_with_exit_one() {
        let fixture = build_fixture();
        fs::write(
            fixture.root.path().join("frames/0001-01-home-initial.png"),
            b"not the frame",
        )
        .unwrap();
        // Remove SHA256SUMS so the per-frame check is the first refusal
        // (design order validates SHA256SUMS before frames).
        fs::remove_file(fixture.root.path().join("SHA256SUMS")).unwrap();
        let result = replay(&request(&fixture, "out"));
        assert_eq!(result.exit, EXIT_MISMATCH);
        assert_eq!(
            result.document.get("failureReason").and_then(Json::as_str),
            Some(FRAME_SHA_MISMATCH)
        );
        assert!(!fixture.root.path().join("out").exists());
    }

    #[test]
    fn replay_rejects_a_missing_frame_with_exit_two() {
        let fixture = build_fixture();
        fs::remove_file(fixture.root.path().join("frames/0001-01-home-initial.png")).unwrap();
        let result = replay(&request(&fixture, "out"));
        assert_eq!(result.exit, EXIT_INVALID);
        assert_eq!(
            result.document.get("failureReason").and_then(Json::as_str),
            Some(ASSET_MISSING)
        );
        assert!(!fixture.root.path().join("out").exists());
    }

    #[test]
    fn replay_refuses_a_sum_list_that_omits_the_manifest() {
        let fixture = build_fixture();
        let sums = fs::read_to_string(fixture.root.path().join("SHA256SUMS")).unwrap();
        assert!(sums.lines().any(|line| line.ends_with("  manifest.json")));
        let without: String = sums
            .lines()
            .filter(|line| !line.ends_with("  manifest.json"))
            .map(|line| format!("{line}\n"))
            .collect();
        fs::write(fixture.root.path().join("SHA256SUMS"), without).unwrap();
        // Editing a manifest field the replay never consumes must not go
        // unnoticed just because its SHA256SUMS line was deleted.
        let manifest_path = fixture.root.path().join("manifest.json");
        let mut value = Manifest::parse(&fs::read(&manifest_path).unwrap()).unwrap();
        value.module = "tampered".into();
        fs::write(&manifest_path, to_bytes(&value.to_json())).unwrap();
        let result = replay(&request(&fixture, "out"));
        assert_eq!(result.exit, EXIT_INVALID);
        assert_eq!(
            result.document.get("failureReason").and_then(Json::as_str),
            Some(SHA256SUMS_INVALID)
        );
        assert!(!fixture.root.path().join("out").exists());
    }

    #[test]
    fn replay_rejects_extra_files() {
        let fixture = build_fixture();
        fs::write(fixture.root.path().join("frames/9999-extra.png"), b"x").unwrap();
        let result = replay(&request(&fixture, "out"));
        assert_eq!(result.exit, EXIT_INVALID);
        assert_eq!(
            result.document.get("failureReason").and_then(Json::as_str),
            Some(ASSET_EXTRA)
        );
    }

    #[test]
    fn replay_rejects_bundle_mismatch_and_existing_out() {
        let fixture = build_fixture();
        let mut req = request(&fixture, "out");
        req.bundle = "com.example.other".into();
        let result = replay(&req);
        assert_eq!(result.exit, EXIT_INVALID);
        assert_eq!(
            result.document.get("failureReason").and_then(Json::as_str),
            Some(BUNDLE_MISMATCH)
        );
        fs::create_dir(fixture.root.path().join("out")).unwrap();
        let result = replay(&request(&fixture, "out"));
        assert_eq!(result.exit, EXIT_INVALID);
        assert_eq!(
            result.document.get("failureReason").and_then(Json::as_str),
            Some(OUT_EXISTS)
        );
    }

    #[test]
    fn replay_rejects_unsafe_paths() {
        let fixture = build_fixture();
        let manifest_path = fixture.root.path().join("manifest.json");
        let mut value = Manifest::parse(&fs::read(&manifest_path).unwrap()).unwrap();
        value.steps[0].frame.path = "../escape.png".into();
        let bytes = to_bytes(&value.to_json());
        // Fix SHA256SUMS so the path check is the first refusal.
        fs::write(&manifest_path, &bytes).unwrap();
        fs::remove_file(fixture.root.path().join("SHA256SUMS")).unwrap();
        let result = replay(&request(&fixture, "out"));
        assert_eq!(result.exit, EXIT_INVALID);
        assert_eq!(
            result.document.get("failureReason").and_then(Json::as_str),
            Some(ASSET_UNSAFE_PATH)
        );
    }

    #[test]
    fn replay_rejects_a_symlinked_asset() {
        let fixture = build_fixture();
        let frame = fixture.root.path().join("frames/0001-01-home-initial.png");
        let target = fixture.root.path().join("copy.png");
        fs::rename(&frame, &target).unwrap();
        std::os::unix::fs::symlink(&target, &frame).unwrap();
        let result = replay(&request(&fixture, "out"));
        assert_eq!(result.exit, EXIT_INVALID);
        assert_eq!(
            result.document.get("failureReason").and_then(Json::as_str),
            Some(ASSET_UNSAFE_PATH)
        );
    }
}
