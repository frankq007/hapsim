#!/usr/bin/env python3
"""Generate the linker version script and generic trap stubs for one shim.

The export surface is data, not guesswork: surface/<tag>.syms is the set of
symbols the extracted image closure imports from the real library (see
surface/README.md for the exact nm/comm commands).  Symbols listed in
surface/semantic_<tag>.list get a hand-written implementation; everything else
becomes a trap that logs the symbol and returns 0.

Run from native/shims:
    python3 -I gen_surface.py samgr_proxy
    python3 -I gen_surface.py ipc_single
"""

import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
SURFACE = os.path.join(HERE, "surface")
GENERATED = os.path.join(HERE, "generated")


def read_lines(path):
    if not os.path.exists(path):
        return []
    with open(path, encoding="utf-8") as handle:
        return [line.strip() for line in handle if line.strip()]


def main():
    if len(sys.argv) != 2 or sys.argv[1] not in ("samgr_proxy", "ipc_single"):
        sys.exit("usage: gen_surface.py samgr_proxy|ipc_single")
    tag = sys.argv[1]
    syms = read_lines(os.path.join(SURFACE, tag + ".syms"))
    semantic = set(read_lines(os.path.join(SURFACE, "semantic_" + tag.split("_")[0] + ".list")))
    sizes = {}
    for line in read_lines(os.path.join(SURFACE, "data_sizes")):
        name, size = line.split()
        sizes[name] = int(size)

    unknown = semantic - set(syms)
    if unknown:
        sys.exit("semantic symbols missing from %s.syms: %s" % (tag, sorted(unknown)))

    traps = [sym for sym in syms if sym not in semantic]
    data = [sym for sym in traps if sym in sizes]
    functions = [sym for sym in traps if sym not in sizes]
    # Every data symbol needs a recorded size; a guessed size trades a loader
    # failure for silent memory corruption.  `_ZGV`/`_ZZ` are guard variables
    # and local statics, `_ZGR` are reference temporaries: they are data, so a
    # function trap would be wrong even though the linker may not catch it.
    data_prefixes = ("_ZTV", "_ZTT", "_ZTI", "_ZGV", "_ZZ", "_ZGR")
    missing_size = [
        sym for sym in traps
        if sym.startswith(data_prefixes) and sym not in sizes
    ]
    if missing_size:
        sys.exit("data symbols without a recorded size: %s" % missing_size)

    handler = "hapsim_shim_unhandled_" + tag.split("_")[0]

    # P5-B coverage categories.  Keep these in sync with ipc_single.c /
    # samgr_proxy.c: a symbol is listed exactly once.
    #   forward: the shim body calls the real library (transparent).
    #   local:   the shim body implements local semantics (handle table,
    #            identity, dispatch, registry index).
    #   stub:    generated trap (log + 0).
    #   data:    a data object (VTT), zero-filled to its recorded size.
    ipc_forward = {
        "_ZN4OHOS20IPCPayloadStatistics13GetTotalCountEv",
        "_ZN4OHOS18BrokerRegistration3GetEv",
        "_ZN4OHOS18BrokerRegistration8RegisterERKNSt3__h12basic_stringIDsNS1_11char_traitsIDsEENS1_9allocatorIDsEEEERKNS1_8functionIFNS_4sptrINS_13IRemoteBrokerEEERKNSB_INS_13IRemoteObjectEEEEEEPKNS_19BrokerDelegatorBaseE",
        "_ZN4OHOS18BrokerRegistration10UnregisterERKNSt3__h12basic_stringIDsNS1_11char_traitsIDsEENS1_9allocatorIDsEEEE",
        "_ZN4OHOS18BrokerRegistration11NewInstanceERKNSt3__h12basic_stringIDsNS1_11char_traitsIDsEENS1_9allocatorIDsEEEERKNS_4sptrINS_13IRemoteObjectEEE",
        "_ZN4OHOS13MessageParcelC1Ev",
        "_ZN4OHOS13MessageParcelC1EPNS_9AllocatorE",
        "_ZN4OHOS13MessageParcelD1Ev",
        "_ZN4OHOS13MessageParcel6AppendERS0_",
        "_ZN4OHOS13MessageParcel11ReadRawDataEm",
        "_ZN4OHOS13MessageParcel12WriteRawDataEPKvm",
        "_ZN4OHOS13MessageParcel18ReadInterfaceTokenEv",
        "_ZN4OHOS13MessageParcel19WriteInterfaceTokenENSt3__h12basic_stringIDsNS1_11char_traitsIDsEENS1_9allocatorIDsEEEE",
        "_ZNK4OHOS13MessageParcel14GetRawDataSizeEv",
        "_ZNK4OHOS13MessageParcel18GetRawDataCapacityEv",
    }
    ipc_local = {
        "_ZN4OHOS11IPCSkeleton11GetInstanceEv",
        "_ZN4OHOS11IPCSkeleton13GetCallingPidEv",
        "_ZN4OHOS11IPCSkeleton13GetCallingSidEv",
        "_ZN4OHOS11IPCSkeleton13GetCallingUidEv",
        "_ZN4OHOS11IPCSkeleton14GetSelfTokenIDEv",
        "_ZN4OHOS11IPCSkeleton14IsLocalCallingEv",
        "_ZN4OHOS11IPCSkeleton14JoinWorkThreadEv",
        "_ZN4OHOS11IPCSkeleton16GetContextObjectEv",
        "_ZN4OHOS11IPCSkeleton16GetLocalDeviceIDEv",
        "_ZN4OHOS11IPCSkeleton17GetCallingRealPidEv",
        "_ZN4OHOS11IPCSkeleton17GetCallingTokenIDEv",
        "_ZN4OHOS11IPCSkeleton18GetCallingDeviceIDEv",
        "_ZN4OHOS11IPCSkeleton18SetCallingIdentityERNSt3__h12basic_stringIcNS1_11char_traitsIcEENS1_9allocatorIcEEEEb",
        "_ZN4OHOS11IPCSkeleton19SetMaxWorkThreadNumEi",
        "_ZN4OHOS11IPCSkeleton20ResetCallingIdentityEv",
        "_ZN4OHOS11IPCSkeleton21GetCallingFullTokenIDEv",
        "_ZN4OHOS18IPCProcessSkeleton21ConvertToSecureStringERKNSt3__h12basic_stringIcNS1_11char_traitsIcEENS1_9allocatorIcEEEE",
        "_ZN4OHOS13IPCObjectStub11SendRequestEjRNS_13MessageParcelES2_RNS_13MessageOptionE",
        "_ZN4OHOS13IPCObjectStub15OnRemoteRequestEjRNS_13MessageParcelES2_RNS_13MessageOptionE",
        "_ZN4OHOS13IPCObjectStub12ProcessProtoEjRNS_13MessageParcelES2_RNS_13MessageOptionE",
        "_ZN4OHOS13MessageParcel16ReadRemoteObjectEv",
        "_ZN4OHOS13MessageParcel17WriteRemoteObjectERKNS_4sptrINS_13IRemoteObjectEEE",
        "_ZN4OHOS13MessageParcel18ReadFileDescriptorEv",
        "_ZN4OHOS13MessageParcel19WriteFileDescriptorEi",
        "_ZN4OHOS13MessageParcel10ReadAshmemEv",
        "_ZN4OHOS13MessageParcel11WriteAshmemENS_4sptrINS_6AshmemEEE",
        "_ZNK4OHOS13MessageParcel22ContainFileDescriptorsEv",
    }
    samgr_forward = {"_ZN4OHOS15ServiceRegistry11GetInstanceEv"}
    samgr_local = set(semantic) - samgr_forward
    if tag == "ipc_single":
        forward, local = ipc_forward, ipc_local
    else:
        forward, local = samgr_forward, samgr_local

    os.makedirs(GENERATED, exist_ok=True)

    asm_path = os.path.join(GENERATED, tag + "_stubs.S")
    with open(asm_path, "w", encoding="utf-8") as out:
        out.write("/* generated by gen_surface.py from surface/%s.syms; do not edit */\n" % tag)
        out.write(".section .note.GNU-stack,\"\",@progbits\n")
        if functions:
            out.write(".section .rodata\n")
            for index, sym in enumerate(functions):
                out.write(".Lname_%d:\n    .asciz \"%s\"\n" % (index, sym))
            out.write(".text\n")
            for index, sym in enumerate(functions):
                out.write(
                    ".globl %s\n"
                    ".type %s, @function\n"
                    "%s:\n"
                    "    movl $%d, %%edi\n"
                    "    leaq .Lname_%d(%%rip), %%rsi\n"
                    "    jmp %s\n"
                    ".size %s, .-%s\n"
                    % (sym, sym, sym, index, index, handler, sym, sym)
                )
        if data:
            out.write(".bss\n")
            for sym in data:
                out.write(
                    ".globl %s\n"
                    ".align 8\n"
                    ".type %s, @object\n"
                    ".size %s, %d\n"
                    "%s:\n"
                    "    .zero %d\n"
                    % (sym, sym, sym, sizes[sym], sym, sizes[sym])
                )

    map_path = os.path.join(SURFACE, tag + ".map")
    with open(map_path, "w", encoding="utf-8") as out:
        out.write("/* generated by gen_surface.py from surface/%s.syms; do not edit */\n" % tag)
        out.write("1.0 {\n  global:\n")
        for sym in syms:
            out.write("    %s;\n" % sym)
        # The resolver is exported only so the anti-self-recursion probe can
        # call it; it is not part of the intercepted library's real surface.
        out.write("    hapsim_shim_resolve_real;\n")
        if tag == "ipc_single":
            # P5-B probe hook: lets the on-image test register a fake SA so
            # IPCObjectStub dispatch has a success path.  No image library
            # imports these names, so they cannot interpose anything.
            out.write("    hapsim_sa_register;\n")
            out.write("    hapsim_sa_unregister;\n")
            out.write("    hapsim_sa_count;\n")
            # P5-C local proxy/stub hooks used by the samgr shim (dlsym) and
            # the on-image probe.  Exported with the shim's own version so the
            # probe can resolve them; no image import collides.
            out.write("    hapsim_local_manager_sptr;\n")
            out.write("    hapsim_local_get_ability;\n")
            out.write("    hapsim_local_release_sptr;\n")
            out.write("    hapsim_local_refcount;\n")
            out.write("    hapsim_local_manager_refcount;\n")
            out.write("    hapsim_local_is_stub;\n")
            out.write("    hapsim_local_stub_send;\n")
            out.write("    hapsim_local_registered_count;\n")
        out.write("  local: *;\n};\n")

    print("%s: %d symbols, %d semantic, %d traps (%d data)" %
          (tag, len(syms), len(semantic), len(functions) + len(data), len(data)))

    coverage_path = os.path.join(SURFACE, tag + "_coverage.md")
    with open(coverage_path, "w", encoding="utf-8") as out:
        out.write("# %s symbol coverage (generated)\n\n" % tag)
        out.write("Source: `surface/%s.syms` (symbols the extracted image closure\n" % tag)
        out.write("imports from the real library). Regenerate with `gen_surface.py %s`.\n\n" % tag)
        out.write("| symbol | coverage |\n|---|---|\n")
        missing = (forward | local) - set(syms)
        if missing:
            sys.exit("coverage categories name symbols outside %s.syms: %s" % (tag, sorted(missing)))
        overlap = forward & local
        if overlap:
            sys.exit("coverage categories overlap for %s: %s" % (tag, sorted(overlap)))
        for sym in syms:
            if sym not in semantic:
                kind = "data-zero (VTT/object)" if sym in sizes else "stub (trap: logs HIT, returns 0)"
            elif sym in forward:
                kind = "forward (transparent; calls the real library, logs HIT)"
            elif sym in local:
                kind = "local (shim semantics; no wire/kernel object)"
            else:
                kind = "entry (hand-written controlled result)"
            out.write("| `%s` | %s |\n" % (sym, kind))


if __name__ == "__main__":
    main()
