#!/usr/bin/env python3
"""Run the P6-K differential: hapsim preflight vs. emulator ``hdc install``.

Evidence tooling only -- not called by any gate, and it needs a running
emulator instance (phone7), the SDK signing material and Java.  It never
installs on a physical device: it refuses a non-loopback target unless
``--allow-remote`` is explicit, and it only ever uninstalls bundles it just
installed.

For every corpus sample (``corpus/manifest.tsv``):

1. run the real ``hapsim <hap> --json`` and record exit + reason, keeping
   stdout and stderr apart;
2. read the sample's ``app.bundleName`` (unreadable -> device side is n/a);
3. for a combination sample (manifest ``companion``), install the companion
   HSP first and record its own before/after state;
4. refuse to install if the bundle already exists (record and stop that
   sample), install a debug-signed copy, record hdc's message text and error
   code (rc is always 0), then uninstall every bundle this sample installed
   and re-check that it is gone.

Unattended behaviour (P6-K):

* per-invocation timeouts (``--sample-timeout``, default 120 s);
* one retry when an attempt ends with no attributable device verdict
  (timeout/crash/unknown hdc text), recorded as ``attempts``;
* a health check before every sample: if hdc no longer reports exactly one
  target (emulator crash) the runner restarts it (``--no-restart`` disables)
  and records the restart; if the restart fails the remaining samples are
  marked untestable instead of aborting silently;
* a hard wall-clock cap (``--total-timeout``, default 1800 s); samples not
  reached are marked ``skipped-time-cap``;
* every path -- including a fatal exception -- still writes ``samples.tsv``,
  ``report.csv``, ``report.md``, the per-sample evidence directories and
  ``SHA256SUMS``, so a single bad sample cannot lose the run.

Outputs under ``--out`` (default ``evidence/p6k``):

* ``samples.tsv`` -- the comparison table (TSV, same fields as report.csv);
* ``report.csv``, ``report.md`` -- machine and human reports;
* ``hapsim.log``, ``device.log``, ``device-versions.txt``;
* ``hapsim-stdout/<id>.json`` / ``hapsim-stderr/<id>.stderr`` (aggregate);
* ``samples/<id>/{hapsim.stdout,hapsim.stderr,device.log,state.json}`` --
  per-sample evidence including before/after device state and signed sha;
* ``SHA256SUMS`` -- relative paths; ``sha256sum -c SHA256SUMS`` in the
  evidence directory.

Usage: python3 -I tools/apps/differential/run_diff.py [--cli PATH] [--out DIR]
"""

import argparse
import csv
import datetime
import hashlib
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import zipfile
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
CORPUS = os.path.join(HERE, "corpus")
DEFAULT_HDC = "/opt/command-line-tools/sdk/default/openharmony/toolchains/hdc"
DEFAULT_LIB = "/opt/command-line-tools/sdk/default/openharmony/toolchains/lib"
KEYSTORE_PASS = "123456"
APP_KEY_ALIAS = "openharmony application release"
PROFILE_KEY_ALIAS = "openharmony application profile debug"
PROFILE_TEMPLATE = "UnsgnedDebugProfileTemplate.json"
PROFILE_CHAIN = "OpenHarmonyProfileDebug.pem"
CERT_FIELD = "development-certificate"
INSTALL_OK = "install bundle successfully"
ERROR_RE = re.compile(r"code:(\d+)\s+error:\s*([^\n]*)")
CLASSIFICATIONS = [
    "consistent-accept",
    "consistent-reject",
    "consistent-reject-masked",
    "over-strict",
    "leak",
    "untestable",
    "unattributable",
    "skipped-time-cap",
]


def now():
    return datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def run_split(cmd, timeout=180):
    """Return (rc, stdout, stderr); rc is None on timeout."""
    try:
        proc = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                              text=True, timeout=timeout)
    except subprocess.TimeoutExpired as err:
        out = err.stdout or ""
        errout = err.stderr or ""
        if isinstance(out, bytes):
            out = out.decode("utf-8", "replace")
        if isinstance(errout, bytes):
            errout = errout.decode("utf-8", "replace")
        return None, out, errout + "\n[runner] timeout after %ss" % timeout
    return proc.returncode, proc.stdout, proc.stderr


def run(cmd, timeout=180):
    """Merged form for hdc/signing, whose tools do not split meaningfully."""
    rc, out, err = run_split(cmd, timeout)
    return rc, out + err


def hapsim_outcome(crc, stdout, stderr):
    """Derive (verdict, token) from the split streams.

    The token is ``error.code`` from the single JSON document; when stdout is
    not JSON (e.g. an argv-level usage error) fall back to ``reason=`` on
    stderr, then to ``ok``/``exit-N`` so every row has one attributable value.
    """
    try:
        doc = json.loads(stdout)
    except ValueError:
        doc = {}
    error = doc.get("error") if isinstance(doc, dict) else None
    code = error.get("code") if isinstance(error, dict) else ""
    reason = error.get("reason") if isinstance(error, dict) else ""
    token = code or reason
    if not token:
        match = re.search(r"reason=([A-Za-z0-9._-]+)", stderr)
        if match:
            token = match.group(1)
    if not token:
        token = "ok" if crc == 0 else ("timeout" if crc is None else "exit-%d" % crc)
    verdict = "ok" if crc == 0 else ("timeout" if crc is None else "exit-%d" % crc)
    return verdict, token


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def read_manifest():
    rows = []
    with open(os.path.join(CORPUS, "manifest.tsv"), encoding="utf-8") as handle:
        header = handle.readline().rstrip("\n").split("\t")
        for line in handle:
            line = line.rstrip("\n")
            if not line:
                continue
            values = line.split("\t")
            if len(values) != len(header):
                raise SystemExit("bad manifest row: %r" % (line,))
            rows.append(dict(zip(header, values)))
    return rows


def _raw_module_json(path):
    """Read module.json without the zip crate's CRC/size checks.

    A size-lie sample cannot satisfy ``zipfile``'s CRC check, but its payload
    is still a valid JSON document; the device side needs the bundle name, so
    walk the central directory and read ``csize`` bytes directly.
    """
    with open(path, "rb") as handle:
        data = handle.read()
    eocd = data.rfind(b"PK\x05\x06")
    if eocd < 0:
        raise ValueError("no EOCD")
    pos = struct.unpack_from("<I", data, eocd + 16)[0]
    while pos + 46 <= len(data) and data[pos:pos + 4] == b"PK\x01\x02":
        method = struct.unpack_from("<H", data, pos + 10)[0]
        csize = struct.unpack_from("<I", data, pos + 20)[0]
        name_len, extra_len, comment_len = struct.unpack_from("<HHH", data, pos + 28)
        local_off = struct.unpack_from("<I", data, pos + 42)[0]
        name = data[pos + 46:pos + 46 + name_len]
        if name == b"module.json":
            l_name, l_extra = struct.unpack_from("<HH", data, local_off + 26)
            start = local_off + 30 + l_name + l_extra
            payload = data[start:start + csize]
            if method == 8:
                payload = zlib.decompress(payload, -15)
            return payload
        pos += 46 + name_len + extra_len + comment_len
    raise ValueError("module.json not found")


def sample_bundle(path):
    try:
        with zipfile.ZipFile(path) as archive:
            module = json.loads(archive.read("module.json"))
        return module["app"]["bundleName"], ""
    except Exception as err:  # noqa: BLE001 - anything unreadable is n/a
        try:
            module = json.loads(_raw_module_json(path))
            return module["app"]["bundleName"], "raw reader (zipfile: %s)" % err
        except Exception as raw_err:  # noqa: BLE001
            return "", "%s: %s" % (type(raw_err).__name__, raw_err)


def hdc_targets(hdc):
    rc, out = run([hdc, "list targets"], timeout=30)
    if rc != 0:
        return None, out
    targets = []
    for line in out.splitlines():
        line = line.strip()
        if not line or line.startswith("[Empty]") or line.startswith("["):
            continue
        targets.append(line)
    return targets, out


def is_loopback(target):
    host = target.rsplit(":", 1)[0]
    return host in ("127.0.0.1", "localhost", "::1")


class Device:
    def __init__(self, hdc, target, work, lib, udid):
        self.hdc = hdc
        self.target = target
        self.work = work
        self.lib = lib
        self.udid = udid
        self.profile_cache = {}
        self.keytool = os.path.join(
            os.path.dirname(shutil.which("java") or "/usr/bin/java"), "keytool")
        self.ca = self._export("openharmony application ca", "app-ca.pem")
        self.root = self._export("openharmony application root ca", "app-root.pem")

    def _export(self, alias, name):
        path = os.path.join(self.work, name)
        rc, out = run([self.keytool or "keytool", "-exportcert", "-alias", alias,
                       "-keystore", os.path.join(self.lib, "OpenHarmony.p12"),
                       "-storetype", "PKCS12", "-storepass", KEYSTORE_PASS,
                       "-rfc", "-file", path], timeout=60)
        if rc != 0:
            raise RuntimeError("keytool export failed for %s: %s" % (alias, out))
        return path

    def _profile(self, bundle):
        if bundle in self.profile_cache:
            return self.profile_cache[bundle]
        safe = hashlib.sha256(bundle.encode()).hexdigest()[:16]
        directory = os.path.join(self.work, "profiles", safe)
        os.makedirs(directory, exist_ok=True)
        profile_json = os.path.join(directory, "profile.json")
        leaf = os.path.join(directory, "leaf.pem")
        with open(os.path.join(self.lib, PROFILE_TEMPLATE), encoding="utf-8") as handle:
            profile = json.load(handle)
        profile["validity"] = {"not-before": 1600000000, "not-after": 2200000000}
        profile["bundle-info"]["bundle-name"] = bundle
        profile["uuid"] = "1a2b3c4d-5e6f-4a7b-8c9d-0e1f2a3b4c5d"
        profile["debug-info"]["device-ids"] = [self.udid]
        profile["debug-info"]["device-id-type"] = "udid"
        with open(profile_json, "w", encoding="utf-8") as handle:
            json.dump(profile, handle, indent=4)
            handle.write("\n")
        with open(leaf, "w", encoding="utf-8") as handle:
            handle.write(profile["bundle-info"][CERT_FIELD])
        chain = os.path.join(directory, "chain.pem")
        with open(chain, "w", encoding="utf-8") as handle:
            for path in (leaf, self.ca, self.root):
                with open(path, encoding="utf-8") as part:
                    handle.write(part.read())
        p7b = os.path.join(directory, "profile.p7b")
        rc, out = run([self._java(), "-jar", os.path.join(self.lib, "hap-sign-tool.jar"),
                       "sign-profile", "-mode", "localSign", "-keyAlias", PROFILE_KEY_ALIAS,
                       "-keyPwd", KEYSTORE_PASS, "-profileCertFile",
                       os.path.join(self.lib, PROFILE_CHAIN), "-inFile", profile_json,
                       "-signAlg", "SHA256withECDSA", "-keystoreFile",
                       os.path.join(self.lib, "OpenHarmony.p12"), "-keystorePwd",
                       KEYSTORE_PASS, "-outFile", p7b], timeout=120)
        if rc != 0:
            raise RuntimeError("sign-profile failed: " + out[-500:])
        self.profile_cache[bundle] = (p7b, chain)
        return p7b, chain

    def _java(self):
        return "java"

    def sign(self, hap, bundle, out):
        p7b, chain = self._profile(bundle)
        rc, output = run([self._java(), "-jar",
                          os.path.join(self.lib, "hap-sign-tool.jar"), "sign-app",
                          "-mode", "localSign", "-keyAlias", APP_KEY_ALIAS,
                          "-keyPwd", KEYSTORE_PASS, "-appCertFile", chain,
                          "-profileFile", p7b, "-inFile", hap, "-signAlg",
                          "SHA256withECDSA", "-keystoreFile",
                          os.path.join(self.lib, "OpenHarmony.p12"),
                          "-keystorePwd", KEYSTORE_PASS, "-outFile", out,
                          "-compatibleVersion", "26", "-signCode", "1"], timeout=180)
        if rc != 0 or not os.path.exists(out):
            return False, output[-500:]
        return True, ""

    def dump(self, bundle):
        rc, out = run([self.hdc, "-t", self.target, "shell", "bm", "dump", "-n", bundle],
                      timeout=60)
        present = "error: failed to get information" not in out and rc == 0
        first = out.splitlines()[0] if out.splitlines() else ""
        return present, first.strip()

    def install(self, path, timeout):
        rc, out = run([self.hdc, "-t", self.target, "install", path], timeout=timeout)
        if rc is None:
            return rc, out + "\n[runner] install timed out"
        return rc, out

    def uninstall(self, bundle):
        rc, out = run([self.hdc, "-t", self.target, "uninstall", bundle], timeout=120)
        return rc, out


def one_line(text):
    return " ".join(text.split())


def classify_device(message):
    if INSTALL_OK in message:
        return "install-ok", "", ""
    match = ERROR_RE.search(message)
    if match:
        return "install-error", match.group(1), match.group(2)
    if "bundle manager service is died" in message:
        return "install-error", "", "bundle manager service is died"
    return "install-unknown", "", message.strip().splitlines()[-1] if message.strip() else ""


NO_PROFILE_RE = re.compile(r"no profile", re.IGNORECASE)
MISSING_PROP_RE = re.compile(r"missing prop", re.IGNORECASE)


def classify(hapsim_verdict, device_verdict, device_code, device_detail, attempt_failed):
    """Map one row onto the published classification vocabulary.

    ``9568340 install parse no profile`` is the same signature/profile-pipeline
    refusal the P6-G evidence already recorded for ``p6d-usize-over``; it does
    not attest that the device recognised the injected defect, so it is
    ``unattributable`` rather than a consistent refusal.  ``9568259 missing
    prop`` is an install-manifest refusal: the device did refuse, but for a
    reason outside what the defect probes.
    """
    if attempt_failed or hapsim_verdict == "timeout":
        return "untestable"
    detail = device_detail or ""
    if "service is died" in detail:
        return "unattributable"
    if device_verdict == "install-ok":
        return "consistent-accept" if hapsim_verdict == "ok" else "over-strict"
    if device_verdict == "install-error":
        if device_code == "9568340" or NO_PROFILE_RE.search(detail):
            return "unattributable"
        if hapsim_verdict == "ok":
            return "leak"
        if MISSING_PROP_RE.search(detail):
            return "consistent-reject-masked"
        return "consistent-reject"
    return "untestable"


DISPOSITIONS = {
    "consistent-accept": "no action (both accept)",
    "consistent-reject": "no action (both refuse)",
    "consistent-reject-masked": "no action; device refusal is the install manifest, not the injected defect",
    "over-strict": "retain (defensive/scope: see docs/P6-DIFFERENTIAL.md)",
    "leak": "review: preflight accepted, device refused",
    "untestable": "record limit",
    "unattributable": "record limit",
    "skipped-time-cap": "not reached: total time cap",
}


def disposition_for(row):
    base = DISPOSITIONS.get(row["classification"], "review")
    category = row["category"]
    if row["classification"] == "over-strict":
        if category in ("symlink", "path-traversal", "name-invalid"):
            return "retain: safety-oriented refusal of path escape"
        if category in ("hsp-standalone", "multi-module-dependency-combo"):
            return "retain: single-HAP entry; the multi-HAP path takes the HSP list"
        if category in ("ability-name-invalid", "json-duplicate-key",
                        "metadata-version-code-invalid"):
            return ("retain: defensive (line-oriented conf / ambiguous parse); "
                    "device is measurably more lenient")
    if row["classification"] == "leak":
        if MISSING_PROP_RE.search(row.get("device_detail", "")):
            return "device install-manifest requirement, outside the bare-preflight input contract"
        if category == "zip-eocd-comment":
            return ("device-aligned: owner ruled 2026-12-24 that preflight refuses any "
                    "non-empty EOCD comment as hap-zip-comment (see P7 ruling commit); "
                    "this evidence row was collected before that change")
        if category in (
                "metadata-version-unverified", "api-version-newer", "api-version-mismatch",
                "permission-undeclared", "resource-empty", "resource-missing"):
            return "device install-manifest/API requirement, outside the bare-preflight input contract"
    if row["classification"] == "unattributable":
        return "record limit: profile/signature-pipeline refusal, not evidence about the defect"
    return base


def write_json(path, payload):
    tmp = path + ".tmp"
    with open(tmp, "w", encoding="utf-8") as handle:
        json.dump(payload, handle, indent=2, sort_keys=True)
        handle.write("\n")
    os.replace(tmp, path)


def write_reports(out, rows, args, started, device_versions, restarts, fatal):
    columns = ["id", "sha256", "file", "source", "category", "expect", "notes",
               "companion", "hapsim_exit", "hapsim_token", "device_class",
               "device_detail", "classification", "disposition", "attempts",
               "elapsed_s", "before", "after", "companion_before",
               "companion_after"]
    tsv = os.path.join(out, "samples.tsv")
    with open(tsv, "w", encoding="utf-8") as handle:
        handle.write("\t".join(columns) + "\n")
        for row in rows:
            handle.write("\t".join(one_line(str(row.get(c, ""))) for c in columns) + "\n")
    csv_path = os.path.join(out, "report.csv")
    with open(csv_path, "w", encoding="utf-8", newline="") as handle:
        writer = csv.DictWriter(handle, fieldnames=columns, extrasaction="ignore")
        writer.writeheader()
        for row in rows:
            writer.writerow({c: row.get(c, "") for c in columns})

    counts = {name: 0 for name in CLASSIFICATIONS}
    for row in rows:
        counts[row["classification"]] = counts.get(row["classification"], 0) + 1
    elapsed = time.time() - started
    head = "unknown"
    rc, out_head = run(["git", "-C", ROOT, "rev-parse", "--short", "HEAD"], timeout=10)
    if rc == 0:
        head = out_head.strip()
    lines = [
        "# P6-K differential report (auto-generated)",
        "",
        "Generated: %s  ·  HEAD: `%s`  ·  samples: %d  ·  wall time: %.1fs  ·  "
        "restarts: %d" % (now(), head, len(rows), elapsed, restarts),
        "",
        "Command: `python3 -I tools/apps/differential/run_diff.py %s`"
        % " ".join(sys.argv[1:]),
        "",
    ]
    if fatal:
        lines += ["**Fatal interruption:** %s" % fatal, ""]
    lines += [
        "## Summary",
        "",
        "| classification | count |",
        "|---|---|",
    ]
    for name in CLASSIFICATIONS:
        lines.append("| %s | %d |" % (name, counts.get(name, 0)))
    lines += ["", "## Device", "", "```"] + device_versions + ["```", "",
              "## Rows", "",
              "| id | category | expect | hapsim | device | classification | disposition |",
              "|---|---|---|---|---|---|---|"]
    for row in rows:
        hapsim = row["hapsim_exit"] + ("/" + row["hapsim_token"] if row["hapsim_token"] else "")
        device = row["device_class"]
        if row["device_detail"]:
            device += " `" + str(row["device_detail"])[:80] + "`"
        lines.append("| %s | %s | %s | %s | %s | %s | %s |" % (
            row["id"], row["category"], row["expect"], hapsim, device,
            row["classification"], row["disposition"]))
    with open(os.path.join(out, "report.md"), "w", encoding="utf-8") as handle:
        handle.write("\n".join(lines) + "\n")
    return counts


def hash_evidence(out, rows):
    names = ["samples.tsv", "report.csv", "report.md", "hapsim.log", "device.log",
             "device-versions.txt"]
    names += ["hapsim-stdout/" + row["id"] + ".json" for row in rows]
    names += ["hapsim-stderr/" + row["id"] + ".stderr" for row in rows]
    for row in rows:
        for leaf in ("hapsim.stdout", "hapsim.stderr", "device.log", "state.json"):
            names.append("samples/%s/%s" % (row["id"], leaf))
    with open(os.path.join(out, "SHA256SUMS"), "w", encoding="utf-8") as handle:
        for name in sorted(names):
            path = os.path.join(out, name)
            if os.path.exists(path):
                handle.write("%s  %s\n" % (sha256_file(path), name))


def restart_emulator(emulator_dir, hdc, log):
    """Stop and start the phone7 emulator; return the new single target."""
    stop = os.path.join(emulator_dir, "stop.sh")
    start = os.path.join(emulator_dir, "start.sh")
    if os.path.exists(stop):
        run([stop], timeout=120)
        log.append("%s restart: stop.sh" % now())
    if not os.path.exists(start):
        log.append("%s restart: start.sh missing" % now())
        return None
    rc, out = run([start, "--boot-timeout", "420"], timeout=600)
    log.append("%s restart: start.sh rc=%s %s" % (now(), rc, one_line(out)[-200:]))
    targets, _raw = hdc_targets(hdc)
    if targets is None or len(targets) != 1:
        return None
    return targets[0]


def pick_target(hdc, device_id, allow_remote):
    targets, raw = hdc_targets(hdc)
    if targets is None:
        raise SystemExit("hdc list targets failed: " + raw)
    if device_id:
        if device_id not in targets:
            raise SystemExit("requested --device-id %r is not connected (targets: %r)"
                             % (device_id, targets))
        targets = [device_id]
    if len(targets) != 1:
        raise SystemExit("expected exactly one hdc target, got %r "
                         "(use --device-id to choose)" % (targets,))
    target = targets[0]
    if not allow_remote and not is_loopback(target):
        raise SystemExit("refusing non-loopback target %r; pass --allow-remote to "
                         "override (this runner is for the emulator)" % (target,))
    return target


class Runner:
    def __init__(self, args, out, work):
        self.args = args
        self.out = out
        self.work = work
        self.rows = []
        self.hapsim_log = []
        self.device_log = []
        self.restarts = 0
        self.restart_reasons = []
        self.fatal = ""
        self.device_versions = []
        self.dead = False
        self.started = time.time()
        self.target = None
        self.device = None

    def elapsed(self):
        return time.time() - self.started

    def health(self):
        """Return True when exactly one expected target is connected."""
        if self.dead:
            return False
        targets, _raw = hdc_targets(self.args.hdc)
        if targets is None:
            return False
        if self.args.device_id:
            return self.args.device_id in targets
        return len(targets) == 1 and targets[0] == self.target

    def ensure_device(self):
        if self.health():
            return True
        if self.args.no_restart:
            self.dead = True
            self.restart_reasons.append("%s no restart allowed (--no-restart)" % now())
            return False
        self.restarts += 1
        self.restart_reasons.append("%s hdc target lost; restarting emulator" % now())
        print("P6K restart #%d: hdc target lost" % self.restarts)
        target = restart_emulator(self.args.emulator_dir, self.args.hdc, self.restart_reasons)
        if not target:
            self.dead = True
            self.restart_reasons.append("%s restart failed" % now())
            return False
        self.target = target
        self.device = Device(self.args.hdc, target, self.work, self.args.lib, self.udid)
        # The guest UDID is stable across a restart of the same instance, but
        # re-read it in case the instance was reset.
        rc, udid_out = run([self.args.hdc, "-t", target, "shell", "bm", "get", "-u"], timeout=60)
        if rc == 0 and udid_out.strip():
            self.udid = udid_out.strip().splitlines()[-1].strip()
            self.device.udid = self.udid
        return True

    def read_udid(self):
        rc, out = run([self.args.hdc, "-t", self.target, "shell", "bm", "get", "-u"], timeout=60)
        if rc != 0:
            raise SystemExit("could not read guest UDID: " + out)
        udid = out.strip().splitlines()[-1].strip() if out.strip() else ""
        if not udid:
            raise SystemExit("could not read guest UDID: " + out)
        return udid

    def collect_versions(self):
        versions = []
        for cmd in (["param", "get", "const.ohos.apiversion"],
                    ["param", "get", "const.product.software.version"]):
            _rc, cout = run([self.args.hdc, "-t", self.target, "shell"] + cmd, timeout=60)
            versions.append(" ".join(cmd[-1:]) + "=" + cout.strip())
        versions.append("hdc_target=" + self.target)
        versions.append("guest_udid=" + self.udid)
        versions.append("collected_at=" + now())
        self.device_versions = versions
        with open(os.path.join(self.out, "device-versions.txt"), "w",
                  encoding="utf-8") as handle:
            handle.write("\n".join(versions) + "\n")

    def sample_dir(self, sample_id):
        directory = os.path.join(self.out, "samples", sample_id)
        os.makedirs(directory, exist_ok=True)
        return directory

    def run_hapsim(self, sample_id, path, directory):
        crc, hout, herr = run_split([self.args.cli, path, "--json"],
                                    timeout=self.args.hapsim_timeout)
        with open(os.path.join(directory, "hapsim.stdout"), "w", encoding="utf-8") as handle:
            handle.write(hout)
        with open(os.path.join(directory, "hapsim.stderr"), "w", encoding="utf-8") as handle:
            handle.write(herr)
        verdict, token = hapsim_outcome(crc, hout, herr)
        self.hapsim_log.append("%s rc=%s verdict=%s token=%s"
                               % (sample_id, crc, verdict, token))
        return verdict, token

    def sign_and_install(self, sample, directory):
        """Return a dict describing the device side for one sample."""
        result = {"device_class": "n/a", "device_detail": "", "device_code": "",
                  "before": "", "after": "", "companion_before": "",
                  "companion_after": "", "signed_sha256": "", "retryable": False,
                  "companion_class": "", "companion_detail": "", "bundles": [],
                  "companion_bundle": "", "sample_bundle": ""}
        work_items = []
        companion = sample.get("companion", "-")
        if companion and companion != "-":
            companion_row = next((r for r in self.manifest if r["id"] == companion), None)
            if companion_row is None:
                result["device_detail"] = "companion %r missing from manifest" % companion
                return result
            work_items.append(("companion", companion_row))
        work_items.append(("sample", sample))

        for role, item in work_items:
            bundle, bundle_err = sample_bundle(os.path.join(CORPUS, item["file"]))
            if item.get("bundle", "-") not in ("", "-"):
                # Metadata is deliberately unreadable; the builder records the
                # intended bundle so the device side stays testable.
                bundle = item["bundle"]
                bundle_err = "manifest bundle override"
            if not bundle:
                result["device_class"] = "n/a"
                result["device_detail"] = "%s module.json unreadable (%s)" % (role, bundle_err)
                result["retryable"] = False
                self._uninstall_all(result, directory)
                return result
            out_ext = "hsp" if item["file"].endswith(".hsp") else "hap"
            signed = os.path.join(self.work, item["id"] + "-signed." + out_ext)
            ok, serr = self.device.sign(os.path.join(CORPUS, item["file"]), bundle, signed)
            if not ok:
                result["device_class"] = "n/a"
                result["device_detail"] = "%s signer refused: %s" % (role, one_line(serr)[-200:])
                result["retryable"] = False
                self._uninstall_all(result, directory)
                return result
            result["signed_sha256"] = sha256_file(signed)
            if role == "companion":
                result["companion_bundle"] = bundle
            else:
                result["sample_bundle"] = bundle
            # An entry+HSP combination normally shares one bundleName: the HSP
            # installed a moment ago is the same bundle, so it is not a
            # pre-existing install and must not trip the "already present"
            # guard.  The combination's before-state is the state measured
            # before the companion went in (recorded as before on both roles).
            already = any(b == bundle for _role, b in result["bundles"])
            if already:
                present = False
                state = result["companion_before"] or result["before"] or "absent"
            else:
                present, first = self.device.dump(bundle)
                state = ("present:" + first) if present else "absent"
            if role == "companion":
                result["companion_before"] = state
            else:
                result["before"] = state
            if present:
                result["device_class"] = "blocked"
                result["device_detail"] = "%s bundle %s already installed before the test; not touched" % (role, bundle)
                result["retryable"] = False
                self._uninstall_all(result, directory)
                return result
            result["bundles"].append((role, bundle))
            irc, iout = self.device.install(signed, self.args.sample_timeout)
            if irc is None:
                result["device_class"] = "timeout"
                result["device_detail"] = "%s install timed out after %ss" % (role, self.args.sample_timeout)
                result["retryable"] = True
                self.device_log.append("== %s %s install timeout\n%s"
                                       % (sample["id"], role, iout.rstrip()))
                self._uninstall_all(result, directory)
                return result
            verdict, code, text = classify_device(iout)
            self.device_log.append("== %s %s install rc=%s\n%s"
                                   % (sample["id"], role, irc, iout.rstrip()))
            if verdict != "install-ok":
                result["device_class"] = verdict
                result["device_code"] = code
                if role == "companion":
                    result["companion_class"] = verdict
                    result["companion_detail"] = ("code=%s %s" % (code, text)).strip()
                    result["device_detail"] = "companion %s refused: code=%s %s" % (
                        companion, code, text)
                else:
                    result["device_detail"] = ("code=%s %s" % (code, text)).strip()
                result["retryable"] = verdict == "install-unknown"
                self._uninstall_all(result, directory)
                return result
            if role == "companion":
                result["companion_class"] = verdict
                result["companion_detail"] = ("code=%s %s" % (code, text)).strip()

        # Both installs succeeded; uninstall sample then companion.
        result["device_class"] = "install-ok"
        result["device_code"] = code
        result["device_detail"] = ("code=%s %s" % (code, text)).strip()
        self._uninstall_all(result, directory)
        return result

    def _uninstall_all(self, result, directory):
        """Uninstall every distinct bundle this attempt installed, newest first."""
        done = set()
        for role, bundle in reversed(result["bundles"]):
            if bundle in done:
                if role == "companion":
                    result["companion_after"] = result["after"] or "same-bundle: uninstalled with the sample"
                continue
            done.add(bundle)
            urc, uout = self.device.uninstall(bundle)
            self.device_log.append("-- %s uninstall %s rc=%s\n%s"
                                   % (os.path.basename(directory), bundle, urc, uout.rstrip()))
            present, first = self.device.dump(bundle)
            state = ("still-present:" + first) if present else "absent"
            if role == "companion":
                result["companion_after"] = state
            else:
                result["after"] = state

    def attempt_sample(self, sample, directory):
        path = os.path.join(CORPUS, sample["file"])
        actual_sha = sha256_file(path)
        if actual_sha != sample["sha256"]:
            raise SystemExit("sha mismatch for %s: %s != %s"
                             % (sample["id"], actual_sha, sample["sha256"]))
        hapsim_verdict, hapsim_token = self.run_hapsim(sample["id"], path, directory)
        device = self.sign_and_install(sample, directory)
        return hapsim_verdict, hapsim_token, device

    def run_sample(self, sample):
        directory = self.sample_dir(sample["id"])
        started = time.time()
        attempts = 0
        log_start = len(self.device_log)
        hapsim_verdict = hapsim_token = ""
        device = {}
        while attempts < self.args.retries + 1:
            if self.elapsed() > self.args.total_timeout:
                break
            attempts += 1
            if attempts > 1:
                print("P6K retry %s attempt=%d" % (sample["id"], attempts))
            if not self.ensure_device():
                device = {"device_class": "n/a",
                          "device_detail": "no usable hdc target (emulator unavailable)",
                          "before": "", "after": "", "companion_before": "",
                          "companion_after": "", "signed_sha256": "", "retryable": False}
                break
            hapsim_verdict, hapsim_token, device = self.attempt_sample(sample, directory)
            if not device.get("retryable"):
                break
        if self.elapsed() > self.args.total_timeout:
            classification = "skipped-time-cap"
            device = {"device_class": device.get("device_class", "n/a"),
                      "device_detail": "not completed before the %ss total cap"
                                       % self.args.total_timeout,
                      "before": "", "after": "", "companion_before": "",
                      "companion_after": "", "signed_sha256": "", "retryable": False}
            hapsim_verdict = hapsim_verdict or "timeout"
            hapsim_token = hapsim_token or ""
        else:
            failed = device.get("device_class") in (
                "n/a", "blocked", "timeout", "install-unknown")
            classification = classify(hapsim_verdict, device.get("device_class", ""),
                                      device.get("device_code", ""),
                                      device.get("device_detail", ""), failed)
        row = dict(sample)
        row.update({
            "hapsim_exit": hapsim_verdict,
            "hapsim_token": hapsim_token,
            "device_class": device.get("device_class", ""),
            "device_detail": device.get("device_detail", ""),
            "classification": classification,
            "attempts": attempts,
            "elapsed_s": "%.1f" % (time.time() - started),
            "before": device.get("before", ""),
            "after": device.get("after", ""),
            "companion_before": device.get("companion_before", ""),
            "companion_after": device.get("companion_after", ""),
        })
        row["disposition"] = disposition_for(row)
        devfile = os.path.join(directory, "device.log")
        with open(devfile, "w", encoding="utf-8") as handle:
            slice_ = self.device_log[log_start:]
            handle.write("\n".join(slice_) + ("\n" if slice_ else ""))
        write_json(os.path.join(directory, "state.json"), {
            "id": sample["id"],
            "sha256": sample["sha256"],
            "hapsim": {"exit": hapsim_verdict, "token": hapsim_token},
            "device": {k: device.get(k, "") for k in (
                "device_class", "device_detail", "before", "after",
                "companion_before", "companion_after", "signed_sha256")},
            "classification": classification,
            "disposition": row["disposition"],
            "attempts": attempts,
            "elapsed_s": row["elapsed_s"],
            "collected_at": now(),
        })
        self.rows.append(row)
        self.persist()
        print("P6K %s hapsim=%s device=%s class=%s attempts=%d"
              % (sample["id"], hapsim_verdict, device.get("device_class", ""),
                 classification, attempts))

    def persist(self):
        """Write the reports after every sample so a kill cannot lose the run."""
        with open(os.path.join(self.out, "hapsim.log"), "w", encoding="utf-8") as handle:
            handle.write("\n".join(self.hapsim_log) + ("\n" if self.hapsim_log else ""))
        with open(os.path.join(self.out, "device.log"), "w", encoding="utf-8") as handle:
            handle.write("\n".join(self.device_log) + ("\n" if self.device_log else ""))
        write_reports(self.out, self.rows, self.args, self.started,
                      self.device_versions, self.restarts, self.fatal)
        hash_evidence(self.out, self.rows)

    def run(self):
        targets, raw = hdc_targets(self.args.hdc)
        if targets is None:
            raise SystemExit("hdc list targets failed: " + raw)
        self.target = pick_target(self.args.hdc, self.args.device_id, self.args.allow_remote)
        self.udid = self.read_udid()
        self.device = Device(self.args.hdc, self.target, self.work,
                             self.args.lib, self.udid)
        self.collect_versions()
        self.manifest = read_manifest()

        stdout_dir = os.path.join(self.out, "hapsim-stdout")
        stderr_dir = os.path.join(self.out, "hapsim-stderr")
        for directory in (stdout_dir, stderr_dir):
            if os.path.isdir(directory):
                shutil.rmtree(directory)
            os.makedirs(directory)

        done = set()
        if self.args.resume:
            for row in self.rows:
                if row.get("classification") != "skipped-time-cap" and row.get("attempts", "0") != "0":
                    done.add(row["id"])
        only = {part.strip() for part in self.args.only.split(",") if part.strip()}
        for sample in self.manifest:
            if only and sample["id"] not in only:
                continue
            if sample["id"] in done:
                continue
            if self.elapsed() > self.args.total_timeout:
                self.record_skipped(sample)
                continue
            self.run_sample(sample)
            # Aggregate per-sample streams alongside the per-sample dir.
            directory = os.path.join(self.out, "samples", sample["id"])
            for leaf, target in (("hapsim.stdout", os.path.join(stdout_dir, sample["id"] + ".json")),
                                 ("hapsim.stderr", os.path.join(stderr_dir, sample["id"] + ".stderr"))):
                source = os.path.join(directory, leaf)
                if os.path.exists(source):
                    shutil.copyfile(source, target)
        self.persist()
        print("P6K-DONE samples=%d restarts=%d" % (len(self.rows), self.restarts))
        return 0

    def record_skipped(self, sample):
        row = dict(sample)
        row.update({
            "hapsim_exit": "", "hapsim_token": "", "device_class": "skipped",
            "device_detail": "not reached before the %ss total cap" % self.args.total_timeout,
            "classification": "skipped-time-cap", "attempts": "0", "elapsed_s": "0.0",
            "before": "", "after": "", "companion_before": "", "companion_after": "",
        })
        row["disposition"] = disposition_for(row)
        self.rows.append(row)
        self.persist()
        print("P6K %s skipped (time cap)" % sample["id"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", default=os.path.join(ROOT, "target", "debug", "hapsim"))
    parser.add_argument("--hdc", default=DEFAULT_HDC)
    parser.add_argument("--lib", default=DEFAULT_LIB)
    parser.add_argument("--out", default=os.path.join(HERE, "evidence", "p6k"))
    parser.add_argument("--device-id", default="",
                        help="hdc serial to use when more than one target is connected")
    parser.add_argument("--allow-remote", action="store_true",
                        help="allow a non-loopback target (default: refuse)")
    parser.add_argument("--sample-timeout", type=int, default=120)
    parser.add_argument("--hapsim-timeout", type=int, default=60)
    parser.add_argument("--total-timeout", type=int, default=1800)
    parser.add_argument("--retries", type=int, default=1)
    parser.add_argument("--no-restart", action="store_true")
    parser.add_argument("--emulator-dir", default=os.path.join(ROOT, "tools", "emulator"))
    parser.add_argument("--resume", action="store_true",
                        help="reuse rows already present in --out/samples.tsv")
    parser.add_argument("--only", default="", help="comma-separated sample ids")
    args = parser.parse_args()

    args.cli = os.path.abspath(args.cli)
    os.makedirs(args.out, exist_ok=True)

    work = tempfile.mkdtemp(prefix="hapsim-p6k-")
    runner = Runner(args, os.path.abspath(args.out), work)
    if args.resume:
        tsv = os.path.join(args.out, "samples.tsv")
        if os.path.exists(tsv):
            with open(tsv, encoding="utf-8") as handle:
                header = handle.readline().rstrip("\n").split("\t")
                for line in handle:
                    values = line.rstrip("\n").split("\t")
                    if len(values) == len(header):
                        runner.rows.append(dict(zip(header, values)))
    try:
        if not os.access(args.cli, os.X_OK):
            raise SystemExit("hapsim CLI not executable: " + args.cli)
        return runner.run()
    except BaseException as err:  # noqa: BLE001 - the report must survive anything
        runner.fatal = "%s: %s" % (type(err).__name__, err)
        runner.persist()
        print("P6K-FATAL " + runner.fatal, file=sys.stderr)
        return 1
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
