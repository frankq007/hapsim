#!/usr/bin/env bash
# Build and sign the P6 components validation HAP (the second multi-step O5
# recording target, tools/apps/components).
#
# Copied from tools/apps/complex/build.sh (itself derived from
# tools/emulator/app/build.sh, the O4 demo) and parameterised for the
# components app's bundle directory. It is never called by any
# gate: run it by hand, from any directory. The O4_* environment prefix is
# kept so the two scripts read the same; only O4_BUNDLE_NAME's default differs.
#
# Default signing material is the OpenHarmony debug/release material shipped
# with the command-line-tools SDK (toolchains/lib/OpenHarmony.p12 and
# OpenHarmonyProfileRelease.pem, keystore password 123456). That key is public
# SDK material, not a project secret.
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: build.sh [options]

Build the ForEach reorder observation HAP with hvigor and sign it with the
SDK's default OpenHarmony release material.

Options:
  --profile-type <debug|release> profile/signing type (default: debug)
  --device-id <udid>             guest UDID for a debug profile (required for
                                 debug; get it with: hdc shell bm get -u)
  --build-mode <debug|release>   hvigor buildMode (default: same as profile)
  --out <dir>                    output directory (default: <app>/dist)
  --unsigned                     stop after hvigor, do not sign
  --no-build                     reuse the existing unsigned HAP
  -h, --help                     show this help

Environment overrides:
  O4_CLT_ROOT      command-line-tools root      (default /opt/command-line-tools)
  O4_SDK_HOME      SDK root                     (default $O4_CLT_ROOT/sdk)
  O4_NODE_HOME     bundled node                 (default $O4_CLT_ROOT/tool/node)
  O4_SIGN_LIB      toolchains/lib with keys     (default $O4_SDK_HOME/default/openharmony/toolchains/lib)
  O4_KEYSTORE_PASS keystore/key password        (default 123456)
  O4_BUNDLE_NAME   bundle name written to the profile
  O4_DEVICE_ID     same as --device-id
  O4_JAVA          java binary                  (default java)

The emulator image refuses release-type bundles ("Release bundle cannot be
installed"), so the validated path is a debug build + debug profile whose
device-ids list contains the guest UDID.

Outputs: <out>/entry-default-signed.hap plus its .sha256, and the signed
profile p7b. Exit codes: 0 ok, 2 usage, 3 build failed, 4 signing failed.
EOF
}

APP_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROFILE_TYPE="debug"
BUILD_MODE=""
OUT_DIR="$APP_DIR/dist"
DO_SIGN=1
DO_BUILD=1
DEVICE_ID="${O4_DEVICE_ID:-}"

while [ $# -gt 0 ]; do
  case "$1" in
    --profile-type) PROFILE_TYPE="${2:?--profile-type needs a value}"; shift 2 ;;
    --device-id) DEVICE_ID="${2:?--device-id needs a value}"; shift 2 ;;
    --build-mode) BUILD_MODE="${2:?--build-mode needs a value}"; shift 2 ;;
    --out) OUT_DIR="${2:?--out needs a value}"; shift 2 ;;
    --unsigned) DO_SIGN=0; shift ;;
    --no-build) DO_BUILD=0; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
done

case "$PROFILE_TYPE" in debug|release) ;; *) echo "invalid --profile-type: $PROFILE_TYPE" >&2; exit 2 ;; esac
[ -n "$BUILD_MODE" ] || BUILD_MODE="$PROFILE_TYPE"
case "$BUILD_MODE" in debug|release) ;; *) echo "invalid --build-mode: $BUILD_MODE" >&2; exit 2 ;; esac
if [ "$DO_SIGN" -eq 1 ] && [ "$PROFILE_TYPE" = "debug" ] && [ -z "$DEVICE_ID" ]; then
  echo "a debug profile needs --device-id/O4_DEVICE_ID (hdc shell bm get -u)" >&2
  exit 2
fi

O4_CLT_ROOT="${O4_CLT_ROOT:-/opt/command-line-tools}"
O4_SDK_HOME="${O4_SDK_HOME:-$O4_CLT_ROOT/sdk}"
O4_NODE_HOME="${O4_NODE_HOME:-$O4_CLT_ROOT/tool/node}"
O4_SIGN_LIB="${O4_SIGN_LIB:-$O4_SDK_HOME/default/openharmony/toolchains/lib}"
O4_KEYSTORE_PASS="${O4_KEYSTORE_PASS:-123456}"
O4_BUNDLE_NAME="${O4_BUNDLE_NAME:-com.hapsim.foreachreorder}"
O4_JAVA="${O4_JAVA:-java}"

HVIGORW="$O4_CLT_ROOT/bin/hvigorw"
for p in "$HVIGORW" "$O4_SDK_HOME" "$O4_NODE_HOME" "$O4_SIGN_LIB/OpenHarmony.p12" "$O4_SIGN_LIB/hap-sign-tool.jar"; do
  if [ ! -e "$p" ]; then
    echo "missing required path: $p" >&2
    exit 3
  fi
done

mkdir -p "$OUT_DIR"
OUT_DIR="$(cd "$OUT_DIR" && pwd)"
LOG="$OUT_DIR/build.log"

if [ "$DO_BUILD" -eq 1 ]; then
  echo "== hvigor assembleHap (mode=$BUILD_MODE)"
  (
    export DEVECO_SDK_HOME="$O4_SDK_HOME"
    export DEVECO_NODE_HOME="$O4_NODE_HOME"
    cd "$APP_DIR"
    "$HVIGORW" assembleHap --mode module -p product=default \
      -p "buildMode=$BUILD_MODE" --no-daemon
  ) 2>&1 | tee "$LOG"
  rc=${PIPESTATUS[0]}
  if [ "$rc" -ne 0 ]; then
    echo "hvigor failed rc=$rc (log: $LOG)" >&2
    exit 3
  fi
fi

UNSIGNED="$APP_DIR/entry/build/default/outputs/default/entry-default-unsigned.hap"
if [ ! -f "$UNSIGNED" ]; then
  echo "unsigned HAP not found: $UNSIGNED" >&2
  exit 3
fi

UNSIGNED_SHA="$(sha256sum "$UNSIGNED" | awk '{print $1}')"
UNSIGNED_SIZE="$(stat -c %s "$UNSIGNED")"
echo "unsigned HAP: $UNSIGNED ($UNSIGNED_SIZE bytes, sha256 $UNSIGNED_SHA)"

cp "$UNSIGNED" "$OUT_DIR/entry-default-unsigned.hap"

if [ "$DO_SIGN" -eq 0 ]; then
  echo "signing skipped (--unsigned)"
  exit 0
fi

SIGN_WORK="$OUT_DIR/sign"
rm -rf "$SIGN_WORK"
mkdir -p "$SIGN_WORK"

if [ "$PROFILE_TYPE" = "debug" ]; then
  PROFILE_TEMPLATE="$O4_SIGN_LIB/UnsgnedDebugProfileTemplate.json"
  PROFILE_CHAIN="$O4_SIGN_LIB/OpenHarmonyProfileDebug.pem"
  PROFILE_KEY_ALIAS="openharmony application profile debug"
  CERT_FIELD="development-certificate"
else
  PROFILE_TEMPLATE="$O4_SIGN_LIB/UnsgnedReleasedProfileTemplate.json"
  PROFILE_CHAIN="$O4_SIGN_LIB/OpenHarmonyProfileRelease.pem"
  PROFILE_KEY_ALIAS="openharmony application profile release"
  CERT_FIELD="distribution-certificate"
fi

# 1. Profile: retarget the SDK template at our bundle, widen the validity
#    window, and (for debug) pin the guest UDID. The certificate embedded in
#    the profile is the one whose private key we sign with.
python3 -I - "$PROFILE_TEMPLATE" "$SIGN_WORK/profile.json" \
  "$O4_BUNDLE_NAME" "$SIGN_WORK/profile-leaf.pem" "$CERT_FIELD" \
  "$PROFILE_TYPE" "$DEVICE_ID" <<'PY'
import json
import sys

template, out_json, bundle, out_cert, cert_field, ptype, device_id = sys.argv[1:8]
with open(template, encoding="utf-8") as fh:
    profile = json.load(fh)
profile["validity"] = {"not-before": 1600000000, "not-after": 2200000000}
profile["bundle-info"]["bundle-name"] = bundle
profile["uuid"] = "1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5d"
if ptype == "debug":
    profile["debug-info"]["device-ids"] = [device_id]
    profile["debug-info"]["device-id-type"] = "udid"
else:
    profile["app-distribution-type"] = "app_gallery"
with open(out_json, "w", encoding="utf-8") as fh:
    json.dump(profile, fh, indent=4)
    fh.write("\n")
with open(out_cert, "w", encoding="utf-8") as fh:
    fh.write(profile["bundle-info"][cert_field])
PY

# 2. App signing chain: the profile pins the leaf; its private key lives in
#    the keystore. Concatenate leaf + CA + root.
KEYTOOL="$(dirname "$(command -v "$O4_JAVA")")/keytool"
if [ ! -x "$KEYTOOL" ]; then
  echo "keytool not found next to $O4_JAVA" >&2
  exit 4
fi
"$KEYTOOL" -exportcert -alias "openharmony application ca" \
  -keystore "$O4_SIGN_LIB/OpenHarmony.p12" -storetype PKCS12 \
  -storepass "$O4_KEYSTORE_PASS" -rfc -file "$SIGN_WORK/app-ca.pem" >/dev/null
"$KEYTOOL" -exportcert -alias "openharmony application root ca" \
  -keystore "$O4_SIGN_LIB/OpenHarmony.p12" -storetype PKCS12 \
  -storepass "$O4_KEYSTORE_PASS" -rfc -file "$SIGN_WORK/app-root.pem" >/dev/null
cat "$SIGN_WORK/profile-leaf.pem" "$SIGN_WORK/app-ca.pem" "$SIGN_WORK/app-root.pem" \
  > "$SIGN_WORK/app-chain.pem"

echo "== sign profile (type=$PROFILE_TYPE)"
if ! "$O4_JAVA" -jar "$O4_SIGN_LIB/hap-sign-tool.jar" sign-profile \
    -mode localSign \
    -keyAlias "$PROFILE_KEY_ALIAS" \
    -keyPwd "$O4_KEYSTORE_PASS" \
    -profileCertFile "$PROFILE_CHAIN" \
    -inFile "$SIGN_WORK/profile.json" \
    -signAlg SHA256withECDSA \
    -keystoreFile "$O4_SIGN_LIB/OpenHarmony.p12" \
    -keystorePwd "$O4_KEYSTORE_PASS" \
    -outFile "$SIGN_WORK/profile.p7b"; then
  echo "sign-profile failed" >&2
  exit 4
fi

echo "== sign app"
SIGNED="$OUT_DIR/entry-default-signed.hap"
if ! "$O4_JAVA" -jar "$O4_SIGN_LIB/hap-sign-tool.jar" sign-app \
    -mode localSign \
    -keyAlias "openharmony application release" \
    -keyPwd "$O4_KEYSTORE_PASS" \
    -appCertFile "$SIGN_WORK/app-chain.pem" \
    -profileFile "$SIGN_WORK/profile.p7b" \
    -inFile "$UNSIGNED" \
    -signAlg SHA256withECDSA \
    -keystoreFile "$O4_SIGN_LIB/OpenHarmony.p12" \
    -keystorePwd "$O4_KEYSTORE_PASS" \
    -outFile "$SIGNED" \
    -compatibleVersion 26 \
    -signCode 1; then
  echo "sign-app failed" >&2
  exit 4
fi

SIGNED_SHA="$(sha256sum "$SIGNED" | awk '{print $1}')"
SIGNED_SIZE="$(stat -c %s "$SIGNED")"
printf '%s  %s\n' "$SIGNED_SHA" "$(basename "$SIGNED")" > "$SIGNED.sha256"
echo "signed HAP: $SIGNED ($SIGNED_SIZE bytes)"
echo "sha256: $SIGNED_SHA"
echo "profile type: $PROFILE_TYPE"
echo "profile bundle: $O4_BUNDLE_NAME"
if [ -n "$DEVICE_ID" ]; then echo "profile device-id: $DEVICE_ID"; fi
