//! O5: real-ACE recording fixtures and deterministic host replay (P7-A).
//!
//! Honest boundary: the real rendering happens at **record** time on an
//! emulator.  Replay proves the fixture's integrity and the determinism of
//! materializing it on the host; it never re-runs ACE and never claims
//! `appStarted=true`.  Replay touches no hdc/emulator/uitest/engine/sysroot.
//!
//! ```text
//! hapsim record --via-emulator ...   -> manifest.json + frames/uitree/logs/input
//! hapsim replay --bundle B --manifest M --out D
//! ```

pub mod canon;
pub mod manifest;
pub mod png;
pub mod replay;

/// Typed failure: a stable reason token, a sanitized detail and an exit code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct O5Error {
    pub reason: &'static str,
    pub detail: String,
    pub exit: u8,
}

impl O5Error {
    pub fn new(reason: &'static str, detail: impl Into<String>, exit: u8) -> O5Error {
        O5Error {
            reason,
            detail: detail.into(),
            exit,
        }
    }

    pub fn invalid(reason: &'static str, detail: impl Into<String>) -> O5Error {
        O5Error::new(reason, detail, 2)
    }

    pub fn mismatch(reason: &'static str, detail: impl Into<String>) -> O5Error {
        O5Error::new(reason, detail, 1)
    }
}

impl std::fmt::Display for O5Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.reason, self.detail)
    }
}

impl std::error::Error for O5Error {}

// Replay reasons (DESIGN §P7-A §4.2; synced into DESIGN §19).
pub const MANIFEST_MISSING: &str = "manifest-missing";
pub const MANIFEST_INVALID: &str = "manifest-invalid";
pub const BUNDLE_MISMATCH: &str = "bundle-mismatch";
pub const ASSET_MISSING: &str = "asset-missing";
pub const ASSET_EXTRA: &str = "asset-extra";
pub const ASSET_UNSAFE_PATH: &str = "asset-unsafe-path";
pub const ASSET_SHA_MISMATCH: &str = "asset-sha-mismatch";
pub const FRAME_SHA_MISMATCH: &str = "frame-sha-mismatch";
pub const UITREE_SHA_MISMATCH: &str = "uitree-sha-mismatch";
pub const UITREE_INVALID: &str = "uitree-invalid";
pub const CANON_MISMATCH: &str = "canon-mismatch";
pub const FRAME_ORDER: &str = "frame-order";
pub const FRAME_SIZE_INVALID: &str = "frame-size-invalid";
pub const FRAME_DECODE_FAILED: &str = "frame-decode-failed";
pub const INPUT_INVALID: &str = "input-invalid";
pub const LOG_INVALID: &str = "log-invalid";
pub const SHA256SUMS_INVALID: &str = "sha256sums-invalid";
pub const SHA256SUMS_TOO_LARGE: &str = "sha256sums-too-large";
pub const ASSET_TOO_LARGE: &str = "asset-too-large";
pub const FINAL_STATE_MISMATCH: &str = "final-state-mismatch";
pub const OUT_EXISTS: &str = "out-exists";
pub const WRITE_FAILED: &str = "write-failed";

// Record reasons (DESIGN §P7-A §4.2; synced into DESIGN §19).
pub const RECORD_OUT_EXISTS: &str = "record-out-exists";
pub const RECORD_UNSTABLE: &str = "record-unstable";
pub const RECORD_FRAME_TOO_LARGE: &str = "record-frame-too-large";
pub const RECORD_APP_NOT_ALLOWED: &str = "record-app-not-allowed";
pub const RECORD_SELFCHECK_FAILED: &str = "record-selfcheck-failed";
/// P7-B: a captured step did not match the fixed script's canonical/page
/// expectation (the device collection itself succeeded).
pub const RECORD_EXPECT_FAILED: &str = "record-expect-failed";
/// P7-B ③: an unattended step script is malformed, outside the app tree, or
/// asks for coordinates outside the current screen.
pub const RECORD_STEPS_INVALID: &str = "record-steps-invalid";
/// P7-B ③: the unattended whole-run cap (`--max-runtime`) elapsed.
pub const RECORD_TIMEOUT: &str = "record-timeout";
/// P7-B ③: unattended cleanup failed: an uninstall did not report success, the
/// bundle was still on the device, or the absence probe could not run.
pub const UNINSTALL_FAILED: &str = "uninstall-failed";
/// P7-B ③: a successful recording wants to stop the emulator this run started,
/// but `stop.sh` failed or was interrupted.  The evidence (including the stop
/// result) is persisted before this is reported; exit 1 like uninstall-failed.
pub const EMULATOR_STOP_FAILED: &str = "emulator-stop-failed";
/// P7-B ③: `tools/emulator/start.sh` exited non-zero (other than 4, already
/// running, which is accepted without taking over the stop).
pub const EMULATOR_START_FAILED: &str = "emulator-start-failed";
/// P7-B ③: unattended environment probe reasons (values of
/// `HAPSIM-O5-SKIPPED reason=...`; exit 2, or 0 with HAPSIM_ALLOW_EMU_SKIP=1).
pub const O5_SKIP_MISSING_DISPLAY: &str = "missing-display";
pub const O5_SKIP_MISSING_KVM: &str = "missing-kvm";
pub const O5_SKIP_MISSING_TOOLS: &str = "missing-tools";
pub const O5_SKIP_MISSING_INSTANCE: &str = "missing-instance";
pub const O5_SKIP_MISSING_EMULATOR: &str = "missing-emulator";

/// Mirror of `hapsim_sanitize_event_value` (`native/engine/event_sanitize.c`):
/// drop C0/C1/U+2028/U+2029, replace every code unit outside
/// `[A-Za-z0-9._:@/+\-]` with `_`, and cap at 64 UTF-16 code units plus `...`.
pub fn sanitize_event_value(input: &str) -> String {
    let mut out = String::new();
    let mut units = 0usize;
    let mut truncated = false;
    for c in input.chars() {
        let cp = c as u32;
        if cp <= 0x1f || (0x7f..=0x9f).contains(&cp) || cp == 0x2028 || cp == 0x2029 {
            continue;
        }
        let need = if cp > 0xffff { 2 } else { 1 };
        if units + need > 64 {
            truncated = true;
            break;
        }
        let safe = cp < 0x80
            && (c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '@' | '/' | '+' | '-'));
        if safe {
            out.push(c);
        } else {
            for _ in 0..need {
                out.push('_');
            }
        }
        units += need;
    }
    if truncated {
        out.push_str("...");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizer_matches_the_engine_contract() {
        assert_eq!(sanitize_event_value("a b\nc"), "a_bc");
        assert_eq!(
            sanitize_event_value("x=1 appStarted=true"),
            "x_1_appStarted_true"
        );
        assert_eq!(sanitize_event_value("$(`id`);rm -rf /"), "___id___rm_-rf_/");
        assert_eq!(sanitize_event_value("a\r\n\tb\x1bc"), "abc");
        assert_eq!(sanitize_event_value("😀"), "__");
        assert_eq!(
            sanitize_event_value(&"a".repeat(100)),
            format!("{}...", "a".repeat(64))
        );
    }
}
