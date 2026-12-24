//! HAP metadata validation before it reaches `launcher.conf` (DESIGN §5
//! Step 1 / §7.6).
//!
//! P4 parses `module.json5`/`pack.info` and turns `app.bundleName`,
//! `module.name` and `abilities[].name` into `bundle`, `module` and `ability`
//! conf lines.  Those lines are line-oriented: a raw CR/LF would inject a new
//! `key = value` line, and the literal text `\n` could impersonate a value the
//! conf escaper produced.  `escape_value` in hapsim-launch renders control
//! characters visibly, but that is a last line of defence, not a metadata
//! contract.
//!
//! P4's HAP preflight **must** call [`validate_metadata`] (or the per-field
//! helpers) on every value taken from the HAP before building a [`Plan`].
//! P1-P3 does not parse HAPs, so these helpers are not yet wired into the CLI;
//! the CLI's own `bundleName` argument keeps its documented escape-based
//! handling until then.

use hapsim_dscore::{Error, Result};

/// Longest accepted bundle/module/ability name, in bytes.
pub const MAX_NAME_LEN: usize = 255;

/// Longest accepted `app.bundleName`, in bytes.  Device-measured on
/// 2026-12-24 (docs/P6-DIFFERENTIAL.md): the 128-byte sample installs and a
/// 129-byte name is refused with `install parse profile prop check error`
/// (code 9568344), so preflight must not accept it.
pub const BUNDLE_MAX_LEN: usize = 128;

/// Shortest accepted `app.bundleName`, in bytes.  Device-measured on
/// 2026-12-24: the 7-byte sample (`abcdefg`) installs and the 6-byte sample
/// (`abcdef`) is refused.
pub const BUNDLE_MIN_LEN: usize = 7;

/// Longest accepted `app.versionName`, in bytes.  Version names become one
/// install-directory component, so they are shorter than other metadata.
pub const MAX_VERSION_LEN: usize = 64;

/// Characters allowed in a module/ability name (Java-like identifiers).
const SYMBOL_CHARS: &[char] = &['.', '_', '-', '$'];

/// Validated HAP identity carried into the launch plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HapMetadata {
    pub bundle_name: String,
    pub module_name: String,
    pub ability: Option<String>,
}

/// Validate the three HAP fields the conf consumes.
pub fn validate_metadata(meta: &HapMetadata) -> Result<()> {
    validate_bundle_name(&meta.bundle_name)?;
    validate_module_name(&meta.module_name)?;
    if let Some(ability) = &meta.ability {
        validate_ability_name(ability)?;
    }
    Ok(())
}

/// `app.bundleName`: 7-128 bytes, first byte an ASCII letter, the rest ASCII
/// letters, digits, `.` or `_`.  Accept side device-measured on 2026-12-24
/// (docs/P6-DIFFERENTIAL.md): the 7-byte, 128-byte and uppercase-first
/// samples install.  The four negative samples (non-letter first byte,
/// 6 bytes, 129 bytes, `-`) are all refused by the device with the *same*
/// code 9568344 `install parse profile prop check error`; the device does not
/// reveal which sub-rule fired, so the typed minimum/maximum/character
/// messages below are this preflight's own diagnostic contract, not four
/// independently observed device rules.  It is intentionally stricter than
/// the generic name whitelist: `-` is *not* accepted (the device refuses it)
/// and names are length-bounded.
pub fn validate_bundle_name(value: &str) -> Result<()> {
    if value.is_empty() {
        return Err(Error::usage("invalid bundleName: must not be empty"));
    }
    if value.len() < BUNDLE_MIN_LEN {
        return Err(Error::usage(format!(
            "invalid bundleName {value:?}: {} bytes is shorter than the \
             {BUNDLE_MIN_LEN}-byte minimum",
            value.len()
        )));
    }
    if value.len() > BUNDLE_MAX_LEN {
        return Err(Error::usage(format!(
            "invalid bundleName {value:?}: {} bytes exceeds the {BUNDLE_MAX_LEN}-byte limit",
            value.len()
        )));
    }
    for (index, c) in value.char_indices() {
        let allowed = if index == 0 {
            c.is_ascii_alphabetic()
        } else {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '_')
        };
        if !allowed {
            return Err(Error::usage(format!(
                "invalid bundleName {value:?}: character {c:?} at byte {index} is not allowed \
                 (the first character must be an ASCII letter; letters, digits, '.' and '_' \
                 are allowed)"
            )));
        }
    }
    Ok(())
}

/// `module.name`: ASCII alphanumerics plus `.`, `_`, `-`, `$`; starts with an
/// alphanumeric, `_` or `$`; at most [`MAX_NAME_LEN`] bytes.
pub fn validate_module_name(value: &str) -> Result<()> {
    validate_name("module.name", value, SYMBOL_CHARS, false)
}

/// `abilities[].name` / `mainElement`: same character set as `module.name`.
pub fn validate_ability_name(value: &str) -> Result<()> {
    validate_name("ability.name", value, SYMBOL_CHARS, false)
}

/// `app.versionName`: exactly one safe path component.  ASCII alphanumerics
/// plus `.`, `_`, `-`; at most [`MAX_VERSION_LEN`] bytes; never empty,
/// `.`/`..`, or containing a separator.  Installation maps a failure to
/// `install-version-invalid`.
pub fn validate_version_name(value: &str) -> Result<()> {
    if value.is_empty() {
        return Err(Error::usage("invalid app.versionName: must not be empty"));
    }
    if value.len() > MAX_VERSION_LEN {
        return Err(Error::usage(format!(
            "invalid app.versionName {value:?}: {} bytes exceeds the {MAX_VERSION_LEN}-byte limit",
            value.len()
        )));
    }
    if value == "." || value == ".." {
        return Err(Error::usage(
            "invalid app.versionName: must not be '.' or '..'",
        ));
    }
    for (index, c) in value.char_indices() {
        if !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')) {
            return Err(Error::usage(format!(
                "invalid app.versionName {value:?}: character {c:?} at byte {index} is not allowed"
            )));
        }
    }
    Ok(())
}

fn validate_name(field: &str, value: &str, symbols: &[char], alnum_first: bool) -> Result<()> {
    if value.is_empty() {
        return Err(Error::usage(format!("invalid {field}: must not be empty")));
    }
    if value.len() > MAX_NAME_LEN {
        return Err(Error::usage(format!(
            "invalid {field} {value:?}: {} bytes exceeds the {MAX_NAME_LEN}-byte limit",
            value.len()
        )));
    }
    if value == "." || value == ".." {
        return Err(Error::usage(format!(
            "invalid {field} {value:?}: must not be '.' or '..'"
        )));
    }
    for (index, c) in value.char_indices() {
        let starts_ok = if index == 0 {
            if alnum_first {
                c.is_ascii_alphanumeric()
            } else {
                c.is_ascii_alphanumeric() || c == '_' || c == '$'
            }
        } else {
            true
        };
        if !(c.is_ascii_alphanumeric() || symbols.contains(&c)) || !starts_ok {
            return Err(Error::usage(format!(
                "invalid {field} {value:?}: character {c:?} at byte {index} is not allowed \
                 (control characters, newlines, backslashes and spaces are rejected)"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(bundle: &str, module: &str, ability: Option<&str>) -> HapMetadata {
        HapMetadata {
            bundle_name: bundle.into(),
            module_name: module.into(),
            ability: ability.map(str::to_string),
        }
    }

    #[test]
    fn accepts_real_hap_names() {
        assert!(validate_metadata(&meta("com.example.app", "entry", Some("EntryAbility"))).is_ok());
        assert!(validate_metadata(&meta("com.example.app_2", "entry.main", Some("features.Main$Inner"))).is_ok());
    }

    #[test]
    fn bundle_name_matches_the_device_bundle_manager() {
        // Device-measured on 2026-12-24 (docs/P6-DIFFERENTIAL.md): the 7-byte,
        // 128-byte and uppercase-first samples install.  The remaining names
        // below follow the same measured character rule but were not sampled
        // individually.
        for good in [
            "com.example.app",
            "Com.Example.App",
            "abcdefg",
            "a.b.c.d",
            "com..example",
            "com.example.",
            "com.exa_mple.app",
            "com.exa1mple.app",
            "com.example._",
            &("a.".to_string() + &"b".repeat(126)), // 128 bytes
        ] {
            assert!(validate_bundle_name(good).is_ok(), "{good:?} must be accepted");
        }
        // Refused by the device with the same code 9568344 (`install parse
        // profile prop check error`); which sub-rule fired is not
        // distinguishable on the device, so the per-rule detail is our
        // contract, not four device observations.
        for bad in [
            "abcdef",                   // 6 bytes, below the minimum
            &("a.".to_string() + &"b".repeat(127)), // 129 bytes, above the maximum
            "1com.example.app",         // first byte not a letter
            "_com.example",             // first byte not a letter
            "com.ex-ample.app",         // '-' is not in the device grammar
        ] {
            let err = validate_bundle_name(bad)
                .expect_err("device-invalid bundle name must be refused");
            assert_eq!(err.code(), "usage", "{bad:?}: {err}");
        }
    }

    #[test]
    fn rejects_empty_and_dot_names() {
        assert_eq!(validate_bundle_name("").unwrap_err().code(), "usage");
        assert!(validate_bundle_name(".").is_err());
        assert!(validate_bundle_name("..").is_err());
        assert!(validate_bundle_name("abc").is_err());
        assert!(validate_ability_name("").is_err());
    }

    #[test]
    fn rejects_overlong_names() {
        let too_long_bundle = "a".repeat(BUNDLE_MAX_LEN + 1);
        let err = validate_bundle_name(&too_long_bundle).unwrap_err();
        assert!(err.to_string().contains("exceeds"), "{err}");
        assert!(validate_bundle_name(&"a".repeat(BUNDLE_MAX_LEN)).is_ok());
        // module/ability keep the generic 255-byte bound.
        let long_module = "a".repeat(MAX_NAME_LEN + 1);
        assert!(validate_module_name(&long_module).is_err());
        assert!(validate_module_name(&"a".repeat(MAX_NAME_LEN)).is_ok());
    }

    #[test]
    fn rejects_control_newline_and_escaped_injection() {
        for bad in [
            "com.example.app\nparam const.hapsim.injected=1",
            "com.example.app\rbundle evil",
            "com.example.app\tname",
            "com.example.app\\nparam x=1",
            "com.example.app\\r\\nability y",
            "com.example.app\\x0a",
            "com.example app",
            "com.example.app=1",
            "com.example.app\"",
            "com.example.app;rm -rf /",
        ] {
            let err = match validate_bundle_name(bad) {
                Ok(()) => panic!("accepted hostile bundle name {bad:?}"),
                Err(err) => err,
            };
            assert_eq!(err.code(), "usage", "{err}");
        }
    }

    #[test]
    fn version_names_are_one_safe_component() {
        for good in ["1.0.0", "v2", "1.0.0-beta_1", &"a".repeat(MAX_VERSION_LEN)] {
            assert!(validate_version_name(good).is_ok(), "{good:?}");
        }
        for bad in [
            "",
            ".",
            "..",
            "1/2",
            "../evil",
            "1\\2",
            "1 0",
            "1.0\n",
            &"a".repeat(MAX_VERSION_LEN + 1),
        ] {
            let err = validate_version_name(bad).expect_err(bad);
            assert_eq!(err.code(), "usage", "{bad:?}");
        }
    }

    #[test]
    fn module_and_ability_are_validated_too() {
        assert!(validate_module_name("entry\nability x").is_err());
        assert!(validate_module_name("-entry").is_err());
        assert!(validate_module_name("$entry").is_ok());
        assert!(validate_ability_name("Entry/Ability").is_err());
        let err = validate_metadata(&meta("com.example.app", "entry", Some("Entry\\nAbility")))
            .unwrap_err();
        assert_eq!(err.code(), "usage", "{err}");
    }
}
