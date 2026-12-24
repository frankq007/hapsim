#!/usr/bin/env python3
"""Run the P6-G differential: hapsim preflight vs. emulator ``hdc install``.

Evidence tooling only -- not called by any gate, and it needs a running
emulator instance (phone7), the SDK signing material and Java.  It never
installs on a physical device: it refuses unless hdc reports exactly one
target, and it only ever uninstalls the bundle it just installed.

For every corpus sample (``corpus/manifest.tsv``):

1. run the real ``hapsim <hap> --json`` and record exit + reason;
2. read the sample's ``app.bundleName`` (unreadable -> device side is n/a);
3. sign a copy with a debug profile whose ``bundle-name`` is that value and
   whose ``device-ids`` is the guest UDID (the emulator only accepts debug
   signatures; this is what makes the device side meaningful);
4. refuse to install if the bundle already exists (record and stop that
   sample), install, record hdc's message text and error code, then uninstall
   if the install succeeded and re-check that the bundle is gone.

Outputs under ``evidence/``: ``samples.tsv`` (the comparison table inputs,
including a ``hapsim_token`` column), ``hapsim.log``, ``device.log``,
``device-versions.txt``, ``hapsim-stdout/<id>.json`` and
``hapsim-stderr/<id>.stderr`` (the two hapsim streams, saved separately so the
token is auditable), and ``SHA256SUMS`` (relative paths; run
``sha256sum -c SHA256SUMS`` inside the evidence directory).

Usage: python3 -I tools/apps/differential/run_diff.py [--cli PATH] [--out DIR]
"""

import argparse
import hashlib
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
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


def run_split(cmd, timeout=180):
    """Return (rc, stdout, stderr) with the two streams kept apart.

    The hapsim side needs this: ``--json`` writes exactly one document to
    stdout, while diagnostics (the human ``reason=`` line) go to stderr.
    Merging them, as the first evidence run did, makes the JSON unparsable on
    every failure and loses the typed token.
    """
    proc = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          text=True, timeout=timeout)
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
        token = "ok" if crc == 0 else "exit-%d" % crc
    return ("ok" if crc == 0 else "exit-%d" % crc), token


def sha256_file(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def read_manifest():
    rows = []
    with open(os.path.join(CORPUS, "manifest.tsv"), encoding="utf-8") as handle:
        for line in handle:
            line = line.rstrip("\n")
            if not line or line.startswith("id\t"):
                continue
            sample_id, sha, source, category = line.split("\t")
            rows.append({"id": sample_id, "sha256": sha, "source": source,
                         "category": category})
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


def hdc_target(hdc):
    rc, out = run([hdc, "list targets"], timeout=30)
    if rc != 0:
        raise SystemExit("hdc list targets failed: " + out)
    targets = []
    for line in out.splitlines():
        line = line.strip()
        if not line or line.startswith("[Empty]") or line.startswith("["):
            continue
        targets.append(line)
    if len(targets) != 1:
        raise SystemExit("expected exactly one hdc target, got %r" % (targets,))
    return targets[0]


class Device:
    def __init__(self, hdc, target, work, lib, udid):
        self.hdc = hdc
        self.target = target
        self.work = work
        self.lib = lib
        self.udid = udid
        self.profile_cache = {}
        self.keytool = os.path.join(os.path.dirname(shutil.which("java") or "/usr/bin/java"),
                                    "keytool")
        self.ca = self._export("openharmony application ca", "app-ca.pem")
        self.root = self._export("openharmony application root ca", "app-root.pem")

    def _export(self, alias, name):
        path = os.path.join(self.work, name)
        rc, out = run([self.keytool or "keytool", "-exportcert", "-alias", alias,
                       "-keystore", os.path.join(self.lib, "OpenHarmony.p12"),
                       "-storetype", "PKCS12", "-storepass", KEYSTORE_PASS,
                       "-rfc", "-file", path], timeout=60)
        if rc != 0:
            raise SystemExit("keytool export failed for %s: %s" % (alias, out))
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

    def install(self, path):
        rc, out = run([self.hdc, "-t", self.target, "install", path], timeout=180)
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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", default=os.path.join(ROOT, "target", "debug", "hapsim"))
    parser.add_argument("--hdc", default=DEFAULT_HDC)
    parser.add_argument("--lib", default=DEFAULT_LIB)
    parser.add_argument("--out", default=os.path.join(HERE, "evidence"))
    args = parser.parse_args()

    cli = os.path.abspath(args.cli)
    if not os.access(cli, os.X_OK):
        raise SystemExit("hapsim CLI not executable: " + cli)
    os.makedirs(args.out, exist_ok=True)
    work = tempfile.mkdtemp(prefix="hapsim-p6g-")
    try:
        target = hdc_target(args.hdc)
        rc, udid_out = run([args.hdc, "-t", target, "shell", "bm", "get", "-u"], timeout=60)
        udid = udid_out.strip().splitlines()[-1].strip() if rc == 0 else ""
        if not udid:
            raise SystemExit("could not read guest UDID: " + udid_out)
        device = Device(args.hdc, target, work, args.lib, udid)

        versions = []
        for cmd in (["param", "get", "const.ohos.apiversion"],
                    ["param", "get", "const.product.software.version"]):
            crc, cout = run([args.hdc, "-t", target, "shell"] + cmd, timeout=60)
            versions.append(" ".join(cmd[-1:]) + "=" + cout.strip())
        versions.append("hdc_target=" + target)
        versions.append("guest_udid=" + udid)
        with open(os.path.join(args.out, "device-versions.txt"), "w", encoding="utf-8") as handle:
            handle.write("\n".join(versions) + "\n")

        rows = []
        hapsim_log = []
        device_log = []
        stdout_dir = os.path.join(args.out, "hapsim-stdout")
        stderr_dir = os.path.join(args.out, "hapsim-stderr")
        for directory in (stdout_dir, stderr_dir):
            if os.path.isdir(directory):
                shutil.rmtree(directory)
            os.makedirs(directory)
        for sample in read_manifest():
            path = os.path.join(CORPUS, sample["id"] + (".hsp" if sample["id"] == "rich-hsp" else ".hap"))
            if not os.path.exists(path):
                raise SystemExit("missing corpus file: " + path)
            actual_sha = sha256_file(path)
            if actual_sha != sample["sha256"]:
                raise SystemExit("sha mismatch for %s: %s != %s"
                                 % (sample["id"], actual_sha, sample["sha256"]))
            # 1. hapsim preflight.  stdout is the one JSON document; stderr is
            # the human diagnostic.  Keep them separate and save both, so the
            # samples.tsv token can be re-derived from the evidence alone.
            crc, hout, herr = run_split([cli, path, "--json"], timeout=60)
            with open(os.path.join(stdout_dir, sample["id"] + ".json"), "w",
                      encoding="utf-8") as handle:
                handle.write(hout)
            with open(os.path.join(stderr_dir, sample["id"] + ".stderr"), "w",
                      encoding="utf-8") as handle:
                handle.write(herr)
            hapsim_verdict, hapsim_token = hapsim_outcome(crc, hout, herr)
            hapsim_log.append("%s rc=%d verdict=%s token=%s"
                              % (sample["id"], crc, hapsim_verdict, hapsim_token))
            # 2. bundle name.
            bundle, bundle_err = sample_bundle(path)
            device_verdict = ""
            device_detail = ""
            signed_sha = ""
            before = ""
            after = ""
            if not bundle:
                device_verdict = "n/a"
                device_detail = "module.json unreadable (%s)" % bundle_err
            else:
                out_ext = "hsp" if path.endswith(".hsp") else "hap"
                signed = os.path.join(work, sample["id"] + "-signed." + out_ext)
                ok, serr = device.sign(path, bundle, signed)
                if not ok:
                    device_verdict = "n/a"
                    device_detail = "signer refused: " + one_line(serr)[-200:]
                else:
                    signed_sha = sha256_file(signed)
                    present, first = device.dump(bundle)
                    before = ("present:" + first) if present else "absent"
                    if present:
                        device_verdict = "blocked"
                        device_detail = "target bundle already installed before the test; not touched"
                    else:
                        irc, iout = device.install(signed)
                        verdict, code, text = classify_device(iout)
                        device_verdict = verdict
                        device_detail = ("code=%s %s" % (code, text)).strip()
                        device_log.append("== %s install rc=%d\n%s" % (sample["id"], irc, iout.rstrip()))
                        if verdict == "install-ok":
                            urc, uout = device.uninstall(bundle)
                            device_log.append("-- %s uninstall rc=%d\n%s"
                                              % (sample["id"], urc, uout.rstrip()))
                            present2, first2 = device.dump(bundle)
                            after = ("still-present:" + first2) if present2 else "absent"
                        else:
                            present2, first2 = device.dump(bundle)
                            after = ("present:" + first2) if present2 else "absent"
            rows.append({
                "id": sample["id"],
                "sha256": sample["sha256"],
                "category": sample["category"],
                "source": sample["source"],
                "bundle": bundle,
                "hapsim": hapsim_verdict,
                "hapsim_token": hapsim_token,
                "device": device_verdict,
                "device_detail": device_detail,
                "signed_sha256": signed_sha,
                "before": before,
                "after": after,
            })
            print("P6G %s hapsim=%s device=%s %s"
                  % (sample["id"], hapsim_verdict, device_verdict, device_detail))

        columns = ["id", "sha256", "category", "source", "bundle", "hapsim",
                   "hapsim_token", "device", "device_detail", "signed_sha256",
                   "before", "after"]
        with open(os.path.join(args.out, "samples.tsv"), "w", encoding="utf-8") as handle:
            handle.write("\t".join(columns) + "\n")
            for row in rows:
                handle.write("\t".join(one_line(str(row[column])) for column in columns) + "\n")
        with open(os.path.join(args.out, "hapsim.log"), "w", encoding="utf-8") as handle:
            handle.write("\n".join(hapsim_log) + "\n")
        with open(os.path.join(args.out, "device.log"), "w", encoding="utf-8") as handle:
            handle.write("\n".join(device_log) + "\n")
        with open(os.path.join(args.out, "SHA256SUMS"), "w", encoding="utf-8") as handle:
            names = ["samples.tsv", "hapsim.log", "device.log", "device-versions.txt"]
            names += ["hapsim-stdout/" + row["id"] + ".json" for row in rows]
            names += ["hapsim-stderr/" + row["id"] + ".stderr" for row in rows]
            for name in sorted(names):
                handle.write("%s  %s\n" % (sha256_file(os.path.join(args.out, name)), name))
        print("P6G-DONE samples=%d" % len(rows))
        return 0
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
