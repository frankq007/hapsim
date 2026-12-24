#!/usr/bin/env python3
"""P6-E deterministic engine conf/arg parsing mutation fuzzer (stdlib only).

Scope: the *parsing* surfaces of the engine and CLI, not HAP bytes:

* ``native/engine/conf.c``   — launcher.conf grammar, ``${NAME}`` substitution
* ``native/engine/launcher.c`` — param merge order, argv/CLI switch parsing,
  the fd 3 status / ``HAPSIM-*`` event stream
* ``crates/hapsim-cli``      — the Rust CLI switch parser (``run ...``)

Oracle: the real host engine (``native/engine/build.sh``, ``cc
-DHAPSIM_NO_RUNTIME``) and the real ``target/debug/hapsim`` CLI.  The host
engine shares conf.c/launcher.c with the image engine, so it is a faithful
oracle for the parsing half; it needs no emulator, KVM or network.  ``--check``
is read-only, which keeps the fuzz fast and side-effect free.

Determinism contract:

* a fixed ``SEEDS`` list and a fixed operator list below; every mutation is a
  pure function of ``(base conf, operator, seed)`` — no ``random``, clock or
  directory enumeration order;
* all mutated files live in a fresh ``tempfile.mkdtemp`` tree and are never
  committed; printed text has the temp prefix normalised to ``<TMP>``;
* each case prints ``P6E case=... seed=... op=... base=... result=...`` and
  the final ``HAPSIM-P6E-CASES`` line carries counts only, so two runs of the
  same commit are byte-identical (the shell wrapper adds the one timing line).

Oracles asserted for every engine case:

* no panic/abort: exit code is 0 or 2, never a signal (negative rc);
* a failure is typed: exactly one ``HAPSIM-ENGINE-START-FAILED`` line with
  ``appStarted=false`` and a ``reason`` in the config/usage set (``--check``)
  or ``runtime-stub`` (host live run), never ``internal-error``;
* a success is exactly one ``HAPSIM-ENGINE-CONFIG-OK`` and no START-FAILED;
* **no injected event line**: after a strict ``str.splitlines()`` (which also
  splits CR/VT/FF/FS/GS/RS/NEL/LS/PS), every line starting with ``HAPSIM-``
  must be an allowed prefix for that stream, ``HAPSIM-ENGINE-READY`` /
  ``HAPSIM-UNIMPL`` may never start a line, and the CLIs are never forged.
  This is what a hand-edited conf value or a hostile engine argv would target.

Not covered (documented in DESIGN/README): resource-exhaustion stress (multi-
GB files, millions of lines) because it would destabilise the test host; the
gate only exercises moderate sizes and asserts no abort.  Signature/CRC and
device behaviour are out of scope (P6-D / p5d3e cover those).  ``persist.para``
is user state: it is asserted unchanged, never privileged.
"""

import argparse
import hashlib
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading

REPO_ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

# A forged event payload.  The token makes a genuine line distinguishable from
# one that only *mentions* the token inside an arbitrary value field.
INJECT = "P6E-FORGED"

PAYLOADS = [
    "HAPSIM-ENGINE-READY appStarted=true " + INJECT,
    "HAPSIM-ENGINE-CONFIG-OK params=99 merged=99 envs=99 " + INJECT,
    "HAPSIM-ENGINE-START-FAILED appStarted=true " + INJECT,
    "HAPSIM-WM-FAIL reason=wm-without-frame appStarted=true " + INJECT,
    "HAPSIM-UNIMPL injected " + INJECT,
]

# Forged prefixes that must never begin a *physical* line produced by the
# host engine.  START-FAILED/CONFIG-OK are legitimate only once and only on
# the expected stream; the count assertion below pins that.
NEVER_LINE_START = (
    "HAPSIM-ENGINE-READY",
    "HAPSIM-UNIMPL",
    "HAPSIM-BOOTSTRAP-OK",
)

SEEDS = [0, 1, 2, 7, 13]

# P6-F parse limits.  These mirror native/engine/conf.h; the fuzz states the
# expected numbers independently so a drift in either side turns a case red.
# Exactly the limit must be accepted, one more unit must be a typed refusal.
CONF_MAX_LINE = 64 * 1024
CONF_MAX_FILE = 1024 * 1024
CONF_MAX_ENTRIES = 1024
PARAM_MAX_LINE = 64 * 1024
PARAM_MAX_FILE = 1024 * 1024
PARAM_MAX_LINES = 4096
CLI_MAX_ARG = 64 * 1024

# Engine reasons a bounded parse may report (P6-F).  They join the ordinary
# parse/config reasons; anything else (internal-error, a signal, a forged
# event) is still a failure.
LIMIT_REASONS = {
    "conf-too-large",
    "conf-line-too-long",
    "conf-too-many-keys",
    "param-too-large",
    "param-too-many-lines",
    "param-line-too-long",
}

REQUIRED_KEYS = [
    "var.H",
    "var.SYSROOT",
    "ark_lib",
    "ui_lib",
    "ability_lib",
    "bundle_lib",
    "window_lib",
    "samgr_lib",
    "instance_root",
    "instance",
    "env",
    "classpath_abc",
    "main_module",
    "main_function",
    "param_file",
    "param",
]


class CaseError(Exception):
    pass


def strict_lines(text):
    """Split on every code point Python's str.splitlines() treats as a break.

    A consumer that reads a log with splitlines() (common) would see these as
    separate records, so a forged line is a real injection there even when a
    POSIX text reader would fold CR back onto the same line.
    """
    return text.splitlines()


def norm(text, tmp):
    return text.replace(tmp, "<TMP>") if tmp else text


def one_line(msg):
    return re.sub(r"\s+", " ", str(msg)).strip()


class Runner:
    def __init__(self, engine, cli, fixture, tmp):
        self.engine = engine
        self.cli = cli
        self.fixture = fixture
        self.tmp = tmp
        self.base = self._make_base()
        self.counter = 0
        self.cli_runs = 0
        # Keep every CLI invocation away from the real ~/.hapsim: point HOME
        # and the XDG roots at the case temp tree, and give each `run` an
        # explicit per-call --data-root below.
        self.cli_home = os.path.join(tmp, "home")
        os.makedirs(self.cli_home, exist_ok=True)

    # ---- fixture / bases -------------------------------------------------
    def _make_base(self):
        text = open(self.fixture, "r", encoding="utf-8").read()
        text = text.replace("/tmp/hapsim-run", self.tmp + "/run")
        text = text.replace("/opt/hapsim/sysroot", self.tmp + "/sysroot")
        text = text.replace("/opt/hapsim/host", self.tmp + "/host")
        # --check never opens these paths; the param_file layer is created
        # explicitly by the precedence cases.
        os.makedirs(self.tmp + "/run", mode=0o700, exist_ok=True)
        os.makedirs(self.tmp + "/sysroot/system/etc/param", exist_ok=True)
        with open(
            self.tmp + "/sysroot/system/etc/param/system.para", "w", encoding="utf-8"
        ) as f:
            f.write("const.product.devicetype=phone\nconst.hapsim=0\n")
        return text

    def write_case(self, text):
        self.counter += 1
        path = os.path.join(self.tmp, "case-%05d.conf" % self.counter)
        with open(path, "wb") as f:
            f.write(text.encode("utf-8", "surrogateescape")
                    if isinstance(text, str) else text)
        return path

    # ---- process helpers -------------------------------------------------
    def run_engine(self, argv):
        return subprocess.run(
            [self.engine] + argv,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=20,
        )

    def run_cli(self, argv_bytes):
        argv = list(argv_bytes)
        if argv[:1] == [b"run"] and b"--data-root" not in argv:
            self.cli_runs += 1
            data_root = os.path.join(self.tmp, "cli-data-%d" % self.cli_runs)
            pos = 2 if len(argv) >= 2 else 1
            argv[pos:pos] = [b"--data-root", os.fsencode(data_root)]
        env = dict(os.environ)
        env["HOME"] = self.cli_home
        env["XDG_CONFIG_HOME"] = os.path.join(self.tmp, "xdg-config")
        env["XDG_DATA_HOME"] = os.path.join(self.tmp, "xdg-data")
        env["XDG_CACHE_HOME"] = os.path.join(self.tmp, "xdg-cache")
        env["XDG_STATE_HOME"] = os.path.join(self.tmp, "xdg-state")
        env.pop("HAPSIM_HOME", None)
        return subprocess.run(
            [os.fsencode(self.cli)] + argv,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            env=env,
            timeout=20,
        )


# ---------------------------------------------------------------------------
# assertions
# ---------------------------------------------------------------------------


def decode(data):
    return data.decode("utf-8", "replace")


def assert_no_panic(rc, out, err, label):
    if rc < 0:
        raise CaseError("%s: killed by signal %d" % (label, -rc))
    if rc not in (0, 2):
        raise CaseError("%s: exit %d (expected 0 or 2)" % (label, rc))
    blob = out + err
    for bad in (b"panicked at", b"RUST_BACKTRACE", b"stack backtrace"):
        if bad in blob:
            raise CaseError("%s: panic marker %r" % (label, bad))
    for bad in ("Aborted", "Segmentation fault", "malloc(): "):
        if bad in decode(blob):
            raise CaseError("%s: abort marker %r" % (label, bad))


def count_prefix(lines, prefix):
    return sum(1 for line in lines if line.startswith(prefix))


def assert_engine(rc, out_b, err_b, mode, expected_reason, tmp):
    """mode: 'check' or 'live'."""
    out = norm(decode(out_b), tmp)
    err = norm(decode(err_b), tmp)
    olines = strict_lines(out)
    elines = strict_lines(err)

    for line in olines + elines:
        for never in NEVER_LINE_START:
            if line.startswith(never):
                raise CaseError("forged event line on output: %r" % line)
        if INJECT in line and line.startswith("HAPSIM-") and not line.startswith(
            "HAPSIM-ENGINE-PARAM"
        ):
            raise CaseError("injected token reached an event line: %r" % line)

    if rc == 0:
        if expected_reason is not None:
            raise CaseError(
                "expected failure reason %r but the run succeeded" % expected_reason
            )
        if mode != "check":
            raise CaseError("live host run must not exit 0")
        if count_prefix(olines, "HAPSIM-ENGINE-CONFIG-OK") != 1:
            raise CaseError("success needs exactly one CONFIG-OK line")
        if count_prefix(olines, "HAPSIM-ENGINE-START-FAILED") != 0:
            raise CaseError("success must not contain START-FAILED")
    else:
        starts = [l for l in olines if l.startswith("HAPSIM-ENGINE-START-FAILED")]
        if len(starts) != 1:
            raise CaseError("failure needs exactly one START-FAILED, got %d" %
                            len(starts))
        line = starts[0]
        if "appStarted=false" not in line:
            raise CaseError("START-FAILED must say appStarted=false: %r" % line)
        m = re.search(r"reason=([a-z0-9-]+)", line)
        if not m:
            raise CaseError("START-FAILED has no typed reason: %r" % line)
        reason = m.group(1)
        allowed = (
            {"config-error", "usage-error"} | LIMIT_REASONS
            if mode == "check"
            else {"runtime-stub"}
        )
        if reason not in allowed:
            raise CaseError("unexpected reason %r (allowed %s)" % (reason, sorted(allowed)))
        if expected_reason is not None and reason != expected_reason:
            raise CaseError("reason %r != expected %r" % (reason, expected_reason))
        if count_prefix(olines, "HAPSIM-ENGINE-CONFIG-OK") != 0:
            raise CaseError("failure must not contain CONFIG-OK")

    # stderr may only carry the read-only merged-param table on --check, or
    # WARN lines on a live run.  Anything else starting with HAPSIM- is a
    # forged event.
    allowed_err = {"HAPSIM-ENGINE-PARAM"} if mode == "check" else {
        "HAPSIM-ENGINE-PARAM",
        "HAPSIM-WARN",
    }
    for line in elines:
        if line.startswith("HAPSIM-") and not any(
            line.startswith(p) for p in allowed_err
        ):
            raise CaseError("unexpected HAPSIM line on stderr: %r" % line)

    return out, err


def merged_params(err):
    """Parse the --check merged table (stderr) into an ordered dict."""
    out = {}
    for line in strict_lines(err):
        if not line.startswith("HAPSIM-ENGINE-PARAM "):
            continue
        body = line[len("HAPSIM-ENGINE-PARAM "):]
        if "=" not in body:
            continue
        key, value = body.split("=", 1)
        out[key] = value
    return out


# ---------------------------------------------------------------------------
# operators: pure functions (base_text, seed) -> (mutated_text, expected_reason)
# ---------------------------------------------------------------------------

MODEL_LINE = "param      = const.product.model=Fixture Model"


def _payload(seed):
    return PAYLOADS[seed % len(PAYLOADS)]


def op_lf_line(base, seed):
    # A raw LF inside a value necessarily becomes a *new conf line*.  It must
    # be rejected as a config error, never emitted as an event.
    return base.replace(MODEL_LINE, MODEL_LINE + "\n" + _payload(seed)), "config-error"


def op_cr_value(base, seed):
    return base.replace(
        MODEL_LINE, MODEL_LINE + "\r" + _payload(seed)
    ), None


def op_cr_key(base, seed):
    return base + "badkey\r" + _payload(seed) + " = 1\n", "config-error"


def op_nul_value(base, seed):
    return base.replace(MODEL_LINE, MODEL_LINE + "\x00" + _payload(seed)), None


def op_bad_utf8(base, seed):
    raw = base.encode("utf-8")
    return raw.replace(
        MODEL_LINE.encode("utf-8"), MODEL_LINE.encode("utf-8") + b"\xff\xfe"
    ), None


def op_bom(base, seed):
    return "﻿" + base, "config-error"


def op_unterminated_var(base, seed):
    return base + "param = const.z=${UNTERM" + "\n", "config-error"


def op_unknown_var(base, seed):
    return base + "param = const.z=${NOPE%d}\n" % seed, "config-error"


def op_dup_instance(base, seed):
    return base + "instance = again\n", "config-error"


def op_orphan(base, seed):
    return "   orphan continuation\n" + base, "config-error"


def op_missing_key(base, seed):
    key = REQUIRED_KEYS[seed % len(REQUIRED_KEYS)]
    kept = []
    for line in base.splitlines(True):
        bare = line.split("=", 1)[0].strip()
        if bare == key:
            continue
        kept.append(line)
    return "".join(kept), "config-error"


def op_empty_main(base, seed):
    which = "main_module" if seed % 2 == 0 else "main_function"
    out = []
    for line in base.splitlines(True):
        if line.split("=", 1)[0].strip() == which:
            out.append(which + " =\n")
        else:
            out.append(line)
    return "".join(out), "config-error"


def op_quote(base, seed):
    return base.replace(MODEL_LINE, MODEL_LINE + "\"'quoted\"'"), None


def op_escaped_newline(base, seed):
    return base.replace(MODEL_LINE, MODEL_LINE + "\\n" + _payload(seed)), None


def op_long_line(base, seed):
    # Stays under the P6-F 64 KiB line cap: the boundary cases below own the
    # accept/reject edge.
    size = [8, 16, 32, 48][seed % 4] * 1024
    return base.replace(MODEL_LINE, MODEL_LINE + ("a" * size)), None


def op_many_keys(base, seed):
    # Stays under the P6-F 1024-entry cap (base already contributes entries);
    # the boundary cases below own the accept/reject edge.
    n = [64, 256, 700][seed % 3]
    extra = "".join("param = const.bulk%d=%d\n" % (i, i) for i in range(n))
    return base + extra, None


def op_comment(base, seed):
    return base + "# " + _payload(seed) + "\n", None


def op_crlf(base, seed):
    return base.replace("\n", "\r\n"), None


def op_control_bytes(base, seed):
    # ESC/TAB/DEL/SOH are not line terminators; they must be accepted and must
    # not split a line.  (Display sanitization of these belongs to the event
    # fields that use hapsim_sanitize_event_value, not to the raw param echo.)
    poison = "\x1b\x01\x7f\t"
    return base.replace(MODEL_LINE, MODEL_LINE + poison), None


def op_unknown_key(base, seed):
    return base + "frobnicate_%d = 1\n" % seed, None


TEXT_OPS = [
    ("lf_inject", op_lf_line),
    ("cr_value", op_cr_value),
    ("cr_key", op_cr_key),
    ("nul_value", op_nul_value),
    ("bad_utf8", op_bad_utf8),
    ("bom", op_bom),
    ("unterminated_var", op_unterminated_var),
    ("unknown_var", op_unknown_var),
    ("dup_instance", op_dup_instance),
    ("orphan_continuation", op_orphan),
    ("missing_key", op_missing_key),
    ("empty_main", op_empty_main),
    ("quote", op_quote),
    ("escaped_newline", op_escaped_newline),
    ("long_line", op_long_line),
    ("many_keys", op_many_keys),
    ("comment", op_comment),
    ("crlf", op_crlf),
    ("control_bytes", op_control_bytes),
    ("unknown_key", op_unknown_key),
]


# ---------------------------------------------------------------------------
# P6-F limit fixtures
# ---------------------------------------------------------------------------


def entry_count(text):
    """Count the entries the conf parser would push (key lines + continuations).

    Blank lines and comments are skipped; an indented continuation is itself
    an entry, so every non-blank, non-comment physical line counts once.
    """
    n = 0
    for line in text.splitlines():
        stripped = line.strip()
        if stripped and not stripped.startswith("#"):
            n += 1
    return n


def pad_conf_to_size(text, target):
    """Append whole comment lines until the encoded file is exactly `target`
    bytes.  Each appended line stays far below the per-line cap, so a size
    case cannot fail on the line cap instead."""
    need = target - len(text.encode("utf-8"))
    if need < 0:
        raise CaseError("base conf is larger than the size target")
    pad = []
    payload = 997
    while need > 0:
        if need >= payload + 2:
            pad.append("#" + "x" * payload + "\n")
            need -= payload + 2
        elif need == 1:
            pad.append("\n")
            need = 0
        else:
            pad.append("#" + "x" * (need - 2) + "\n")
            need = 0
    return text + "".join(pad)


def add_conf_entries(base, total_entries):
    have = entry_count(base)
    if total_entries < have:
        raise CaseError("base conf already has %d entries" % have)
    extra = "".join(
        "param = const.bulk%d=%d\n" % (i, i) for i in range(total_entries - have)
    )
    return base + extra


def with_param_file(base, path):
    return re.sub(r"(?m)^param_file\s*=.*$", "param_file = " + path, base, count=1)


def param_comment_file(size, line_bytes=512):
    """A param file of exactly `size` bytes made of `line_bytes`-sized comment
    lines (so file-size cases stay under the line-count and line-length caps)."""
    body = "#" + "x" * (line_bytes - 2) + "\n"
    count, rest = divmod(size, line_bytes)
    text = body * count
    if rest:
        text += "#" + "x" * (rest - 2) + "\n" if rest >= 2 else "\n"
    return text


def fifo_writer(path, payload, chunk=8192):
    """Feed `payload` into a FIFO from a background thread.

    The engine's fstat() sees a non-regular file, so only the in-loop byte
    counter can stop it.  The thread blocks until the engine opens the read
    end; once the engine dies at the limit, the write fails with EPIPE and is
    ignored.  Daemonised so a case that refuses before opening cannot hang the
    process.
    """
    def writer():
        try:
            fd = os.open(path, os.O_WRONLY)
            try:
                for start in range(0, len(payload), chunk):
                    os.write(fd, payload[start:start + chunk])
            finally:
                os.close(fd)
        except OSError:
            pass

    thread = threading.Thread(target=writer, daemon=True)
    thread.start()
    return thread


# ---------------------------------------------------------------------------
# case registry
# ---------------------------------------------------------------------------


def build_cases(r):
    cases = []

    # 1. generated conf mutations: (op, seed)
    for op_name, op in TEXT_OPS:
        for seed in SEEDS:
            mutated, expected = op(r.base, seed)

            def run(op=op, seed=seed, mutated=mutated, expected=expected):
                path = r.write_case(mutated)
                p = r.run_engine([path, "--check"])
                assert_no_panic(p.returncode, p.stdout, p.stderr, "engine")
                return assert_engine(
                    p.returncode, p.stdout, p.stderr, "check", expected, r.tmp
                )

            cases.append(
                {
                    "case": "%s.%d" % (op_name, seed),
                    "seed": seed,
                    "op": op_name,
                    "base": "fixture",
                    "run": run,
                }
            )

    # 2. param merge order + persist.para is user state (read-only)
    def precedence():
        inst = os.path.join(r.tmp, "run", "selftest")
        pdir = os.path.join(inst, "data", "param")
        shutil.rmtree(inst, ignore_errors=True)
        os.makedirs(pdir, mode=0o700)
        persist = os.path.join(pdir, "persist.para")
        persist_text = (
            "const.product.devicetype=watch\n"
            "const.product.model=Persisted Model\n"
            "const.hapsim=2\n"
            "const.hapsim.instance=evil\n"
            "ro.x=ignored\n"
            "hapsim.userKey=user\n"
        )
        with open(persist, "w", encoding="utf-8") as f:
            f.write(persist_text)
        os.chmod(persist, 0o600)
        before = hashlib.sha256(open(persist, "rb").read()).hexdigest()
        mode_before = os.stat(persist).st_mode & 0o777
        path = r.write_case(r.base)
        p = r.run_engine([path, "--check"])
        assert_no_panic(p.returncode, p.stdout, p.stderr, "precedence")
        out, err = assert_engine(p.returncode, p.stdout, p.stderr, "check", None, r.tmp)
        m = merged_params(err)
        want = {
            "const.product.devicetype": "watch",       # persist wins (allowed)
            "const.product.model": "Persisted Model",  # persist wins (allowed)
            "const.hapsim": "1",                       # persist reserved -> conf wins
            "const.hapsim.instance": "selftest",       # persist reserved ignored
            "hapsim.userKey": "user",
        }
        for k, v in want.items():
            if m.get(k) != v:
                raise CaseError("precedence: %s=%r, want %r" % (k, m.get(k), v))
        if "ro.x" in m:
            raise CaseError("precedence: reserved ro.* leaked from persist.para")
        if "reserved param const.hapsim ignored" not in err:
            raise CaseError("precedence: reserved const.hapsim violation was not warned")
        after = hashlib.sha256(open(persist, "rb").read()).hexdigest()
        if before != after:
            raise CaseError("precedence: persist.para was rewritten")
        if (os.stat(persist).st_mode & 0o777) != mode_before:
            raise CaseError("precedence: persist.para mode changed")
        return out, err

    cases.append(
        {
            "case": "params.precedence_and_persist_readonly",
            "seed": 0,
            "op": "precedence",
            "base": "fixture",
            "run": precedence,
        }
    )

    def persist_bad_line():
        inst = os.path.join(r.tmp, "run", "selftest")
        os.makedirs(os.path.join(inst, "data", "param"), mode=0o700, exist_ok=True)
        persist = os.path.join(inst, "data", "param", "persist.para")
        with open(persist, "w", encoding="utf-8") as f:
            f.write("garbage-no-equals\nhapsim.k=7\n")
        path = r.write_case(r.base)
        p = r.run_engine([path, "--check"])
        assert_no_panic(p.returncode, p.stdout, p.stderr, "persist-bad")
        out, err = assert_engine(p.returncode, p.stdout, p.stderr, "check", None, r.tmp)
        if "garbage-no-equals" not in err:
            raise CaseError("persist-bad: bad line was not warned about")
        if merged_params(err).get("hapsim.k") != "7":
            raise CaseError("persist-bad: good line after bad line was not applied")
        return out, err

    cases.append(
        {
            "case": "params.persist_bad_line",
            "seed": 0,
            "op": "persist_bad_line",
            "base": "fixture",
            "run": persist_bad_line,
        }
    )

    def param_file_missing():
        inst = os.path.join(r.tmp, "run", "selftest")
        shutil.rmtree(inst, ignore_errors=True)
        text = re.sub(
            r"(?m)^param_file\s*=.*$",
            "param_file = ${SYSROOT}/does/not/exist.para",
            r.base,
        )
        path = r.write_case(text)
        p = r.run_engine([path, "--check"])
        assert_no_panic(p.returncode, p.stdout, p.stderr, "param-missing")
        out, err = assert_engine(p.returncode, p.stdout, p.stderr, "check", None, r.tmp)
        if "param_file" not in err or "No such file" not in err:
            raise CaseError("param-missing: missing param_file was not warned about")
        # A missing param_file is a warning, not a failure; the conf `param`
        # layer still applies.
        if merged_params(err).get("const.hapsim") != "1":
            raise CaseError("param-missing: conf param layer did not apply")
        return out, err

    cases.append(
        {
            "case": "params.param_file_missing",
            "seed": 0,
            "op": "param_file_missing",
            "base": "fixture",
            "run": param_file_missing,
        }
    )

    # 3. live host run: a bad param layer must not fake a successful start.
    def live_bad_persist():
        inst = os.path.join(r.tmp, "run", "selftest")
        shutil.rmtree(inst, ignore_errors=True)
        os.makedirs(os.path.join(inst, "data", "param"), mode=0o700)
        persist = os.path.join(inst, "data", "param", "persist.para")
        with open(persist, "wb") as f:
            f.write(b"garbage\nconst.hapsim=8\rHAPSIM-ENGINE-READY appStarted=true "
                    + INJECT.encode() + b"\n")
        path = r.write_case(r.base)
        p = r.run_engine([path, "--bundle", "com.example", "--headless"])
        assert_no_panic(p.returncode, p.stdout, p.stderr, "live-bad")
        out, err = assert_engine(p.returncode, p.stdout, p.stderr, "live", "runtime-stub", r.tmp)
        if "appStarted=true" in "".join(
            l for l in strict_lines(out) + strict_lines(err) if l.startswith("HAPSIM-")
        ):
            raise CaseError("live-bad: a param layer forged appStarted=true")
        return out, err

    cases.append(
        {
            "case": "live.bad_persist_no_fake_start",
            "seed": 0,
            "op": "live_bad_persist",
            "base": "fixture",
            "run": live_bad_persist,
        }
    )

    # 4. engine argv parsing (the CLI passes --ps/--instance/... verbatim)
    def argv_case(argv, expected, label):
        def run():
            path = r.write_case(r.base)
            p = r.run_engine([path] + argv)
            assert_no_panic(p.returncode, p.stdout, p.stderr, label)
            return assert_engine(
                p.returncode, p.stdout, p.stderr, "check", expected, r.tmp
            )

        return run

    for seed, payload in enumerate(PAYLOADS):
        cases.append(
            {
                "case": "argv.want_lf_inject.%d" % seed,
                "seed": seed,
                "op": "argv_want_lf",
                "base": "fixture",
                "run": argv_case(
                    ["--check", "--ps", "k", "v\n" + payload], None, "want-lf"
                ),
            }
        )
        cases.append(
            {
                "case": "argv.want_cr_inject.%d" % seed,
                "seed": seed,
                "op": "argv_want_cr",
                "base": "fixture",
                "run": argv_case(
                    ["--check", "--ps", "k", "v\r" + payload], None, "want-cr"
                ),
            }
        )

    cases.append(
        {
            "case": "argv.instance_lf_inject",
            "seed": 0,
            "op": "argv_instance_lf",
            "base": "fixture",
            "run": argv_case(
                ["--check", "--instance", "selftest\nHAPSIM-ENGINE-READY appStarted=true " + INJECT],
                "config-error",
                "instance-lf",
            ),
        }
    )
    cases.append(
        {
            "case": "argv.unknown_option",
            "seed": 0,
            "op": "argv_unknown",
            "base": "fixture",
            "run": argv_case(["--check", "--nope"], "usage-error", "unknown"),
        }
    )
    cases.append(
        {
            "case": "argv.ps_key_only",
            "seed": 0,
            "op": "argv_ps_key_only",
            "base": "fixture",
            "run": argv_case(["--check", "--ps", "k"], "usage-error", "ps-key"),
        }
    )
    cases.append(
        {
            "case": "argv.ps_no_value",
            "seed": 0,
            "op": "argv_ps_no_value",
            "base": "fixture",
            "run": argv_case(["--check", "--ps"], "usage-error", "ps-none"),
        }
    )
    cases.append(
        {
            "case": "argv.check_twice_and_fresh",
            "seed": 0,
            "op": "argv_repeat",
            "base": "fixture",
            "run": argv_case(["--check", "--check", "--fresh", "--headless"], None,
                             "repeat"),
        }
    )
    cases.append(
        {
            "case": "argv.dash_prefix_value",
            "seed": 0,
            "op": "argv_dash_value",
            "base": "fixture",
            "run": argv_case(["--check", "--ability", "--headless"], None,
                             "dash-value"),
        }
    )
    cases.append(
        {
            "case": "argv.long_module",
            "seed": 0,
            "op": "argv_long",
            "base": "fixture",
            "run": argv_case(["--check", "--module", "m" * 65536], None, "long"),
        }
    )

    # 5. P6-F parse limits: exactly the limit is accepted, one more unit is a
    #    typed refusal.  Each case asserts the exact reason token, not merely
    #    "it failed".
    def engine_limit_case(text, expected, label, expect_success=False, detail=None):
        def run():
            path = r.write_case(text)
            p = r.run_engine([path, "--check"])
            assert_no_panic(p.returncode, p.stdout, p.stderr, label)
            # An "at" case must be *accepted*: expected=None alone is not
            # enough, because the failure branch accepts any allowed reason.
            if expect_success and p.returncode != 0:
                raise CaseError(
                    "%s: the exact limit was rejected (rc=%d): %r" %
                    (label, p.returncode, one_line(decode(p.stderr)))
                )
            out, err = assert_engine(
                p.returncode, p.stdout, p.stderr, "check", expected, r.tmp
            )
            if detail is not None and detail not in err:
                raise CaseError("%s: missing detail %r in %r" %
                                (label, detail, one_line(err)))
            return out, err

        return run

    def add_limit(label, op, text, expected, expect_success=False, detail=None):
        cases.append(
            {
                "case": label,
                "seed": 0,
                "op": op,
                "base": "fixture",
                "run": engine_limit_case(text, expected, label, expect_success,
                                         detail),
            }
        )

    # launcher.conf: one line at / over 64 KiB.
    line_prefix = len(MODEL_LINE)
    at_line = r.base.replace(
        MODEL_LINE, MODEL_LINE + "a" * (CONF_MAX_LINE - line_prefix)
    )
    over_line = r.base.replace(
        MODEL_LINE, MODEL_LINE + "a" * (CONF_MAX_LINE - line_prefix + 1)
    )
    add_limit("limits.conf_line_at", "conf_line_limit", at_line, None,
              expect_success=True)
    add_limit(
        "limits.conf_line_over", "conf_line_limit", over_line, "conf-line-too-long"
    )

    # launcher.conf: file exactly 1 MiB / one byte more.  The over case pins
    # the fstat layer's detail; the FIFO case below pins the byte counter.
    add_limit(
        "limits.conf_size_at",
        "conf_size_limit",
        pad_conf_to_size(r.base, CONF_MAX_FILE),
        None,
        expect_success=True,
    )
    add_limit(
        "limits.conf_size_over",
        "conf_size_limit",
        pad_conf_to_size(r.base, CONF_MAX_FILE + 1),
        "conf-too-large",
        detail="file size",
    )

    # launcher.conf: exactly 1024 / 1025 parsed entries.
    add_limit(
        "limits.conf_keys_at",
        "conf_key_limit",
        add_conf_entries(r.base, CONF_MAX_ENTRIES),
        None,
        expect_success=True,
    )
    add_limit(
        "limits.conf_keys_over",
        "conf_key_limit",
        add_conf_entries(r.base, CONF_MAX_ENTRIES + 1),
        "conf-too-many-keys",
    )

    # A FIFO has no regular-file size, so fstat() is skipped and only the
    # in-loop byte counter can stop it.  The detail differs from the fstat
    # layer ("file exceeds" vs "file size ... exceeds").
    def fifo_conf_case(payload, label):
        def run():
            path = os.path.join(r.tmp, "conf-%s.fifo" % label)
            try:
                os.unlink(path)
            except FileNotFoundError:
                pass
            os.mkfifo(path, 0o600)
            writer = fifo_writer(path, payload)
            try:
                p = r.run_engine([path, "--check"])
                assert_no_panic(p.returncode, p.stdout, p.stderr, label)
                out, err = assert_engine(
                    p.returncode, p.stdout, p.stderr, "check",
                    "conf-too-large", r.tmp
                )
                if "file exceeds the limit" not in err:
                    raise CaseError("%s: missing counter detail in %r" %
                                    (label, one_line(err)))
                return out, err
            finally:
                writer.join(timeout=5)
                try:
                    os.unlink(path)
                except FileNotFoundError:
                    pass

        return run

    cases.append(
        {
            "case": "limits.conf_size_fifo",
            "seed": 0,
            "op": "conf_size_fifo",
            "base": "fifo",
            "run": fifo_conf_case(
                (b"#" + b"x" * 4000 + b"\n") * 300, "conf-size-fifo"
            ),
        }
    )

    # param_file (system.para/hapsim.para layer): size, line count, line
    # length, at and over each cap.
    def param_file_case(text, expected, label, expect_success=False, detail=None):
        path = os.path.join(r.tmp, "param-%s.para" % label)
        with open(path, "w", encoding="utf-8") as f:
            f.write(text)
        return engine_limit_case(with_param_file(r.base, path), expected, label,
                                 expect_success, detail)

    def add_param_file_limit(label, text, expected, expect_success=False,
                             detail=None):
        cases.append(
            {
                "case": label,
                "seed": 0,
                "op": "param_file_limit",
                "base": "param_file",
                "run": param_file_case(text, expected, label, expect_success,
                                       detail),
            }
        )

    add_param_file_limit(
        "limits.param_size_at", param_comment_file(PARAM_MAX_FILE), None,
        expect_success=True
    )
    add_param_file_limit(
        "limits.param_size_over",
        param_comment_file(PARAM_MAX_FILE + 1),
        "param-too-large",
        detail="file size",
    )
    add_param_file_limit("limits.param_lines_at", "#\n" * PARAM_MAX_LINES, None,
                         expect_success=True)
    add_param_file_limit(
        "limits.param_lines_over",
        "#\n" * (PARAM_MAX_LINES + 1),
        "param-too-many-lines",
    )
    add_param_file_limit(
        "limits.param_line_at", "#" + "x" * (PARAM_MAX_LINE - 1) + "\n", None,
        expect_success=True
    )
    add_param_file_limit(
        "limits.param_line_over",
        "#" + "x" * PARAM_MAX_LINE + "\n",
        "param-line-too-long",
    )

    # The param side has the same two size guards: fstat for a regular file,
    # the byte counter for a FIFO.  This case reaches the latter.
    def fifo_param_case(payload, label):
        def run():
            fifo = os.path.join(r.tmp, "param-%s.fifo" % label)
            try:
                os.unlink(fifo)
            except FileNotFoundError:
                pass
            os.mkfifo(fifo, 0o600)
            conf = os.path.join(r.tmp, "conf-%s.conf" % label)
            with open(conf, "w", encoding="utf-8") as f:
                f.write(with_param_file(r.base, fifo))
            writer = fifo_writer(fifo, payload)
            try:
                p = r.run_engine([conf, "--check"])
                assert_no_panic(p.returncode, p.stdout, p.stderr, label)
                out, err = assert_engine(
                    p.returncode, p.stdout, p.stderr, "check",
                    "param-too-large", r.tmp
                )
                if "file exceeds the limit" not in err:
                    raise CaseError("%s: missing counter detail in %r" %
                                    (label, one_line(err)))
                return out, err
            finally:
                writer.join(timeout=5)
                try:
                    os.unlink(fifo)
                except FileNotFoundError:
                    pass

        return run

    cases.append(
        {
            "case": "limits.param_size_fifo",
            "seed": 0,
            "op": "param_size_fifo",
            "base": "fifo",
            "run": fifo_param_case(
                (b"#" + b"x" * 4000 + b"\n") * 300, "param-size-fifo"
            ),
        }
    )

    # persist.para (user state, read-only): same three caps.  The file is
    # removed after each case so later cases see no persist layer.
    def persist_case(content, expected, label, expect_success=False, detail=None):
        def run():
            pdir = os.path.join(r.tmp, "run", "selftest", "data", "param")
            os.makedirs(pdir, mode=0o700, exist_ok=True)
            persist = os.path.join(pdir, "persist.para")
            with open(persist, "wb") as f:
                f.write(content.encode("utf-8"))
            try:
                path = r.write_case(r.base)
                p = r.run_engine([path, "--check"])
                assert_no_panic(p.returncode, p.stdout, p.stderr, label)
                if expect_success and p.returncode != 0:
                    raise CaseError(
                        "%s: the exact limit was rejected (rc=%d): %r" %
                        (label, p.returncode, one_line(decode(p.stderr)))
                    )
                out, err = assert_engine(
                    p.returncode, p.stdout, p.stderr, "check", expected, r.tmp
                )
                if detail is not None and detail not in err:
                    raise CaseError("%s: missing detail %r in %r" %
                                    (label, detail, one_line(err)))
                return out, err
            finally:
                try:
                    os.remove(persist)
                except FileNotFoundError:
                    pass

        return run

    def add_persist_limit(label, content, expected, expect_success=False,
                          detail=None):
        cases.append(
            {
                "case": label,
                "seed": 0,
                "op": "persist_limit",
                "base": "persist",
                "run": persist_case(content, expected, label, expect_success,
                                    detail),
            }
        )

    add_persist_limit(
        "limits.persist_size_at", param_comment_file(PARAM_MAX_FILE), None,
        expect_success=True
    )
    add_persist_limit(
        "limits.persist_size_over",
        param_comment_file(PARAM_MAX_FILE + 1),
        "param-too-large",
        detail="file size",
    )
    add_persist_limit("limits.persist_lines_at", "#\n" * PARAM_MAX_LINES, None,
                      expect_success=True)
    add_persist_limit(
        "limits.persist_lines_over",
        "#\n" * (PARAM_MAX_LINES + 1),
        "param-too-many-lines",
    )
    add_persist_limit(
        "limits.persist_line_at", "#" + "x" * (PARAM_MAX_LINE - 1) + "\n", None,
        expect_success=True
    )
    add_persist_limit(
        "limits.persist_line_over",
        "#" + "x" * PARAM_MAX_LINE + "\n",
        "param-line-too-long",
    )

    # 6. the Rust CLI switch parser
    def cli_assert(p, label):
        assert_no_panic(p.returncode, p.stdout, p.stderr, label)
        if p.returncode != 2:
            raise CaseError("%s: exit %d (expected a usage error 2)" %
                            (label, p.returncode))
        err = decode(p.stderr)
        for bad in ("panicked at", "RUST_BACKTRACE", "stack backtrace"):
            if bad in err:
                raise CaseError("%s: panic marker %r" % (label, bad))

    def cli_simple(argv, label):
        def run():
            p = r.run_cli(argv)
            cli_assert(p, label)
            return decode(p.stdout), decode(p.stderr)

        return run

    def cli_nonutf8(label, argv):
        def run():
            p = r.run_cli(argv)
            cli_assert(p, label)
            err = decode(p.stderr)
            if "not valid UTF-8" not in err:
                raise CaseError("%s: expected a typed non-UTF-8 error, got %r" %
                                (label, one_line(err)))
            return decode(p.stdout), err

        return run

    cases.append(
        {
            "case": "cli.nonutf8_bundle",
            "seed": 0,
            "op": "cli_nonutf8",
            "base": "argv",
            "run": cli_nonutf8("bundle", [b"run", b"com.example.\xff", b"--config-only"]),
        }
    )
    cases.append(
        {
            "case": "cli.nonutf8_value",
            "seed": 0,
            "op": "cli_nonutf8",
            "base": "argv",
            "run": cli_nonutf8("value", [b"run", b"com.example", b"--profile", b"\xc3"]),
        }
    )
    cases.append(
        {
            "case": "cli.nonutf8_want",
            "seed": 0,
            "op": "cli_nonutf8",
            "base": "argv",
            "run": cli_nonutf8(
                "want", [b"run", b"com.example", b"--dry-run", b"--", b"--ps", b"k", b"\xff"]
            ),
        }
    )

    def cli_nonutf8_json():
        p = r.run_cli([b"run", b"x\xff", b"--json"])
        cli_assert(p, "json")
        out = decode(p.stdout)
        if '"code": "usage"' not in out or "schemaVersion" not in out:
            raise CaseError("json: non-UTF-8 error was not the one-document form: %r" %
                            one_line(out))
        return out, decode(p.stderr)

    cases.append(
        {
            "case": "cli.nonutf8_json",
            "seed": 0,
            "op": "cli_nonutf8_json",
            "base": "argv",
            "run": cli_nonutf8_json,
        }
    )

    order_pairs = [
        (
            "mutex_config_dry",
            ["run", "com.example", "--config-only", "--dry-run"],
            ["run", "com.example", "--dry-run", "--config-only"],
        ),
        (
            "mutex_emu_config",
            ["run", "com.example", "--via-emulator", "--hap", "x", "--config-only"],
            ["run", "com.example", "--config-only", "--hap", "x", "--via-emulator"],
        ),
        (
            "mutex_emu_dry",
            ["run", "com.example", "--via-emulator", "--hap", "x", "--dry-run"],
            ["run", "com.example", "--dry-run", "--hap", "x", "--via-emulator"],
        ),
    ]
    for name, a, b in order_pairs:
        def run(a=a, b=b, name=name):
            pa = r.run_cli([s.encode() for s in a])
            pb = r.run_cli([s.encode() for s in b])
            cli_assert(pa, name + "-a")
            cli_assert(pb, name + "-b")
            if decode(pa.stderr) != decode(pb.stderr):
                raise CaseError("%s: result depends on flag order:\n%r\n%r" %
                                (name, decode(pa.stderr), decode(pb.stderr)))
            return decode(pa.stdout), decode(pa.stderr)

        cases.append(
            {
                "case": "cli." + name,
                "seed": 0,
                "op": "cli_order_independence",
                "base": "argv",
                "run": run,
            }
        )

    simple = [
        ("emu_only_flag", ["run", "com.example", "--device-id", "x"]),
        ("multi_hap", ["run", "com.example", "--hap", "a", "--hap", "b"]),
        ("missing_profile_value", ["run", "com.example", "--profile"]),
        ("missing_timeout_value", ["run", "com.example", "--timeout"]),
        ("unknown_option", ["run", "com.example", "--nope"]),
        ("want_unknown", ["run", "com.example", "--dry-run", "--", "--bogus"]),
        ("want_ps_missing", ["run", "com.example", "--dry-run", "--", "--ps", "k"]),
        ("want_pi_bad", ["run", "com.example", "--dry-run", "--", "--pi", "k", "nope"]),
        ("want_pb_bad", ["run", "com.example", "--dry-run", "--", "--pb", "k", "maybe"]),
        ("long_arg", ["run", "com.example", "--profile", "p" * 65536]),
        ("repeated_profile", [
            "run", "com.example", "--profile", "phone", "--profile", "nope"
        ]),
        ("repeat_config_only", [
            "run", "com.example", "--config-only", "--config-only", "--dry-run"
        ]),
    ]
    for name, argv in simple:
        cases.append(
            {
                "case": "cli." + name,
                "seed": 0,
                "op": "cli_switch",
                "base": "argv",
                "run": cli_simple([s.encode() for s in argv], name),
            }
        )

    # 7. CLI argv length cap (P6-F): <= 64 KiB per element (the whole
    #    `--key=value` token counts), over it is a usage error before any
    #    data-root/HAP/hdc work.
    def cli_at_size():
        p = r.run_cli([b"run", b"com.example", b"--profile", b"p" * CLI_MAX_ARG])
        cli_assert(p, "arg-len-at")
        err = decode(p.stderr)
        if "argument is too long" in err:
            raise CaseError("arg-len-at: the exact limit was rejected for length")
        return decode(p.stdout), err

    def cli_over_size():
        data = os.path.join(r.tmp, "cli-data-over")
        p = r.run_cli(
            [
                b"run",
                b"com.example",
                b"--data-root",
                os.fsencode(data),
                b"--profile",
                b"p" * (CLI_MAX_ARG + 1),
            ]
        )
        cli_assert(p, "arg-len-over")
        if "argument is too long" not in decode(p.stderr):
            raise CaseError("arg-len-over: the length error token is missing")
        if os.path.exists(data):
            raise CaseError("arg-len-over: the data root was created")
        return decode(p.stdout), decode(p.stderr)

    def cli_over_size_inline():
        # `--profile=<value>` is one element; the combined length is capped.
        token = b"--profile=" + b"p" * (CLI_MAX_ARG - len(b"--profile=") + 1)
        p = r.run_cli([b"run", b"com.example", token])
        cli_assert(p, "arg-len-inline-over")
        if "argument is too long" not in decode(p.stderr):
            raise CaseError("arg-len-inline-over: the length error token is missing")
        return decode(p.stdout), decode(p.stderr)

    def cli_over_size_json():
        p = r.run_cli(
            [b"run", b"com.example", b"--json", b"--profile", b"p" * (CLI_MAX_ARG + 1)]
        )
        cli_assert(p, "arg-len-json")
        out = decode(p.stdout)
        if '"code": "usage"' not in out or "schemaVersion" not in out:
            raise CaseError(
                "arg-len-json: not the one-document form: %r" % one_line(out)
            )
        return out, decode(p.stderr)

    for name, op, fn in [
        ("limits.cli_arg_at", "cli_arg_limit", cli_at_size),
        ("limits.cli_arg_over", "cli_arg_limit", cli_over_size),
        ("limits.cli_arg_inline_over", "cli_arg_limit", cli_over_size_inline),
        ("limits.cli_arg_json_over", "cli_arg_limit", cli_over_size_json),
    ]:
        cases.append({"case": name, "seed": 0, "op": op, "base": "argv", "run": fn})

    # 8. The CLI's per-argv cap and the engine's per-conf-line cap are two
    #    different defences.  A 64 KiB argv element is accepted by the CLI,
    #    but the generated conf line adds the key/prefix and is then refused
    #    by the engine.  Pin that shape end to end.
    def cli_generated_conf_line_case():
        data = os.path.join(r.tmp, "e2e-conf-data")
        profile = os.path.join(REPO_ROOT, "config", "profiles", "phone.json")
        p = r.run_cli([
            b"run", b"com.example", b"--config-only",
            b"--profile", os.fsencode(profile),
            b"--instance", b"e2e",
            b"--data-root", os.fsencode(data),
            b"--host", os.fsencode(os.path.join(r.tmp, "host")),
            b"--sysroot", os.fsencode(os.path.join(r.tmp, "sysroot")),
            b"--", b"--ps", b"big", b"p" * CLI_MAX_ARG,
        ])
        if p.returncode != 0:
            raise CaseError("e2e-conf-line: the CLI rejected a 64 KiB argv: %r" %
                            one_line(decode(p.stderr)))
        conf = os.path.join(data, "run", "e2e", "launcher.conf")
        if not os.path.isfile(conf):
            raise CaseError("e2e-conf-line: no launcher.conf at %s" % conf)
        longest = max(open(conf, "rb").read().split(b"\n"), key=len)
        if len(longest) <= CONF_MAX_LINE:
            raise CaseError(
                "e2e-conf-line: generated line %d is not over the engine cap" %
                len(longest)
            )
        q = r.run_engine([conf, "--check"])
        assert_no_panic(q.returncode, q.stdout, q.stderr, "e2e-conf-line")
        out, err = assert_engine(
            q.returncode, q.stdout, q.stderr, "check", "conf-line-too-long", r.tmp
        )
        if "line length %d exceeds" % len(longest) not in err:
            raise CaseError("e2e-conf-line: wrong detail: %r" % one_line(err))
        return out, err

    cases.append(
        {
            "case": "limits.cli_generated_conf_line",
            "seed": 0,
            "op": "cli_to_engine_line",
            "base": "argv+conf",
            "run": cli_generated_conf_line_case,
        }
    )

    return cases


# ---------------------------------------------------------------------------
# main
# ---------------------------------------------------------------------------


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--engine", required=True)
    ap.add_argument("--cli", required=True)
    ap.add_argument("--fixture", required=True)
    args = ap.parse_args()

    for path, what in (
        (args.engine, "engine"),
        (args.cli, "cli"),
        (args.fixture, "fixture"),
    ):
        if not os.path.exists(path):
            print("p6e: missing %s at %s" % (what, path), file=sys.stderr)
            return 2

    tmp = tempfile.mkdtemp(prefix="hapsim-p6e.XXXXXX")
    failures = 0
    total = 0
    try:
        runner = Runner(args.engine, args.cli, args.fixture, tmp)
        cases = build_cases(runner)
        for c in cases:
            total += 1
            try:
                c["run"]()
                result = "ok"
            except CaseError as exc:
                failures += 1
                result = "FAIL:" + one_line(exc)
            except subprocess.TimeoutExpired:
                failures += 1
                result = "FAIL:timeout"
            print(
                "P6E case=%s seed=%s op=%s base=%s result=%s"
                % (c["case"], c["seed"], c["op"], c["base"], result)
            )
    finally:
        shutil.rmtree(tmp, ignore_errors=True)

    print("HAPSIM-P6E-CASES total=%d failed=%d" % (total, failures))
    return 0 if failures == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
