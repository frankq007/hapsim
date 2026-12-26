# `o5-steps-fail.txt` — unit-test-only step script

This file exists only for the `o5record` unit test
`record_loop_propagates_expect_failure_and_removes_out` (item 183).  The fake
hdc returns a UITree that lacks `cmp_home_open`, so the capture itself
succeeds and the script's `expect` line must stop the recording with
`record-expect-failed` (exit 1) and remove the output directory.

The second `capture 02-unreached` exists so the unit test can prove the loop
really stopped instead of merely ending after the last step: the test asserts
exactly one `snapshot_display`/screenshot receive, which a run that continued
past the failed expectation would double.  The second capture must never
execute.

It is **not** the app's recording script; that one is
[`../dist/o5-steps.txt`](../dist/o5-steps.txt).  Do not record with this file
against a real emulator — it asserts a deliberately absent node.

The file has no comment syntax (the step parser rejects unknown verbs such as
`#`), so this note lives beside it instead of in its header.
