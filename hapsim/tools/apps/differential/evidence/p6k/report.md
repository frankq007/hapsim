# P6-K differential report (auto-generated)

Generated: 2026-12-24T12:08:09Z  ·  HEAD: `6889bf3`  ·  samples: 60  ·  wall time: 85.8s  ·  restarts: 0

Command: `python3 -I tools/apps/differential/run_diff.py --out tools/apps/differential/evidence/p6k`

## Summary

| classification | count |
|---|---|
| consistent-accept | 20 |
| consistent-reject | 11 |
| consistent-reject-masked | 3 |
| over-strict | 14 |
| leak | 5 |
| untestable | 4 |
| unattributable | 3 |
| skipped-time-cap | 0 |

## Device

```
const.ohos.apiversion=26
const.product.software.version=emulator 7.0.0.130(SP8DEVC00E999R4P11)
hdc_target=127.0.0.1:5555
guest_udid=454D5504C4E5805838360776889C1EEB84CA9A122531F7061931D00000000000
collected_at=2026-12-24T12:06:44Z
```

## Rows

| id | category | expect | hapsim | device | classification | disposition |
|---|---|---|---|---|---|---|
| fx-good-deflate | control-good | accept | ok/ok | install-error `code=9568259 install parse profile missing prop.` | leak | device install-manifest requirement, outside the bare-preflight input contract |
| fx-version-missing | metadata-missing-field | accept | ok/ok | install-error `code=9568259 install parse profile missing prop.` | leak | device install-manifest requirement, outside the bare-preflight input contract |
| fx-symlink | symlink | reject | exit-2/hap-zip-unsafe | install-error `code=9568259 install parse profile missing prop.` | consistent-reject-masked | no action; device refusal is the install manifest, not the injected defect |
| fx-bad-metadata-space | bundle-name-invalid | reject | exit-2/hap-metadata-invalid | install-error `code=9568259 install parse profile missing prop.` | consistent-reject-masked | no action; device refusal is the install manifest, not the injected defect |
| rich-good | control-good | accept | ok/ok | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-bundle-7 | bundle-name-accepted | accept | ok/ok | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-bundle-128 | bundle-name-accepted | accept | ok/ok | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-bundle-upper | bundle-name-accepted | accept | ok/ok | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-version-missing | metadata-missing-field | accept | ok/ok | install-error `code=9568259 install parse profile missing prop.` | leak | device install-manifest requirement, outside the bare-preflight input contract |
| rich-bundle-digit | bundle-name-invalid | reject | exit-2/hap-metadata-invalid | install-error `code=9568344 install parse profile prop check error.` | consistent-reject | no action (both refuse) |
| rich-bundle-short | bundle-name-invalid | reject | exit-2/hap-metadata-invalid | install-error `code=9568344 install parse profile prop check error.` | consistent-reject | no action (both refuse) |
| rich-bundle-long | bundle-name-invalid | reject | exit-2/hap-metadata-invalid | install-error `code=9568344 install parse profile prop check error.` | consistent-reject | no action (both refuse) |
| rich-bundle-hyphen | bundle-name-invalid | reject | exit-2/hap-metadata-invalid | install-error `code=9568344 install parse profile prop check error.` | consistent-reject | no action (both refuse) |
| rich-dep | multi-module-dependency | reject | exit-2/hap-module-dependency | install-error `code=9568305 Failed to install the HAP or HSP because the dependent module does ` | consistent-reject | no action (both refuse) |
| rich-hsp | hsp-standalone | reject | exit-2/hap-shared-module | install-ok `code=` | over-strict | retain: single-HAP entry; the multi-HAP path takes the HSP list |
| rich-symlink | symlink | reject | exit-2/hap-zip-unsafe | install-ok `code=` | over-strict | retain: safety-oriented refusal of path escape |
| rich-traversal | path-traversal | reject | exit-2/hap-zip-unsafe | install-ok `code=` | over-strict | retain: safety-oriented refusal of path escape |
| rich-nul-name | name-invalid | reject | exit-2/hap-zip-unsafe | install-ok `code=` | over-strict | retain: safety-oriented refusal of path escape |
| rich-size-under | size-lie-declared-under | reject | exit-2/hap-entry-too-large | n/a `sample signer refused: ign-app failed 12-24 20:07:13.228 ERROR - ERROR: 11112002` | untestable | record limit |
| rich-type-bogus | module-type-invalid | accept | ok/ok | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-no-resources | resource-missing | accept | ok/ok | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-bundle-127 | bundle-name-accepted | accept | ok/ok | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-bundle-underscore | bundle-name-accepted | accept | ok/ok | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-bundle-leading-underscore | bundle-name-invalid | reject | exit-2/hap-metadata-invalid | install-error `code=9568344 install parse profile prop check error.` | consistent-reject | no action (both refuse) |
| rich-bundle-trailing-dot | bundle-name-syntax-unverified | accept | ok/ok | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-bundle-double-dot | bundle-name-syntax-unverified | accept | ok/ok | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-bundle-nonascii | bundle-name-invalid | reject | exit-2/hap-metadata-invalid | install-error `code=9568344 install parse profile prop check error.` | consistent-reject | no action (both refuse) |
| rich-module-long | module-name-invalid | reject | exit-2/hap-metadata-invalid | install-error `code=9568344 install parse profile prop check error.` | consistent-reject | no action (both refuse) |
| rich-module-empty | module-name-invalid | reject | exit-2/hap-metadata-invalid | install-error `code=9568344 install parse profile prop check error.` | consistent-reject | no action (both refuse) |
| rich-module-slash | module-name-invalid | reject | exit-2/hap-metadata-invalid | install-error `code=9568269 install file path invalid.` | consistent-reject | no action (both refuse) |
| rich-module-dotdot | module-name-invalid | reject | exit-2/hap-metadata-invalid | install-error `code=9568344 install parse profile prop check error.` | consistent-reject | no action (both refuse) |
| rich-ability-empty | ability-name-invalid | reject | exit-2/hap-metadata-invalid | install-ok `code=` | over-strict | retain: defensive (line-oriented conf / ambiguous parse); device is measurably more lenient |
| rich-ability-long | ability-name-invalid | reject | exit-2/hap-metadata-invalid | install-ok `code=` | over-strict | retain: defensive (line-oriented conf / ambiguous parse); device is measurably more lenient |
| rich-ability-slash | ability-name-invalid | reject | exit-2/hap-metadata-invalid | install-ok `code=` | over-strict | retain: defensive (line-oriented conf / ambiguous parse); device is measurably more lenient |
| rich-ability-nul | ability-name-invalid | reject | exit-2/hap-metadata-invalid | install-ok `code=` | over-strict | retain: defensive (line-oriented conf / ambiguous parse); device is measurably more lenient |
| rich-ability-newline | ability-name-invalid | reject | exit-2/hap-metadata-invalid | install-ok `code=` | over-strict | retain: defensive (line-oriented conf / ambiguous parse); device is measurably more lenient |
| rich-ability-missing-name | metadata-missing-field | reject | exit-2/hap-metadata-invalid | install-error `code=9568259 install parse profile missing prop.` | consistent-reject-masked | no action; device refusal is the install manifest, not the injected defect |
| rich-version-long | metadata-version-unverified | accept | ok/ok | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-version-slash | metadata-version-unverified | accept | ok/ok | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-version-empty | metadata-version-unverified | accept | ok/ok | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-empty-resources | resource-empty | accept | ok/ok | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-permission-unknown | permission-undeclared | accept | ok/ok | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-permission-request-missing-decl | permission-undeclared | accept | ok/ok | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-permission-empty-name | permission-undeclared | accept | ok/ok | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-api-min-newer | api-version-newer | accept | ok/ok | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-api-target-12 | api-version-mismatch | accept | ok/ok | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-hsp-lib | hsp-standalone | reject | exit-2/hap-shared-module | install-ok `code=` | over-strict | retain: single-HAP entry; the multi-HAP path takes the HSP list |
| rich-entry-dep-lib | multi-module-dependency-combo | reject | exit-2/hap-module-dependency | install-ok `code=` | over-strict | retain: single-HAP entry; the multi-HAP path takes the HSP list |
| rich-json-trailing-garbage | json-invalid | reject | exit-2/hap-json-invalid | n/a `sample signer refused: ign-app failed 12-24 20:07:57.353 ERROR - ERROR: 11112002` | untestable | record limit |
| rich-json-dup-bundle | json-duplicate-key | reject | exit-2/hap-json-invalid | install-ok `code=` | over-strict | retain: defensive (line-oriented conf / ambiguous parse); device is measurably more lenient |
| rich-json-unknown-in-app | metadata-unknown-field | accept | ok/ok | install-ok `code=` | consistent-accept | no action (both accept) |
| rich-json-versioncode-float | metadata-version-code-invalid | reject | exit-2/hap-metadata-invalid | install-ok `code=` | over-strict | retain: defensive (line-oriented conf / ambiguous parse); device is measurably more lenient |
| p6d-comment-benign | zip-eocd-comment | accept | ok/ok | install-error `code=9568337 install parse unexpected.` | leak | retain: legal EOCD comment is never echoed, so there is no injection risk; device refuses it — option: reject non-empty comments to match the device |
| p6d-usize-over | size-lie-declared-over | reject | exit-2/hap-zip-invalid | install-error `code=9568340 install parse no profile.` | unattributable | record limit: profile/signature-pipeline refusal, not evidence about the defect |
| p6d-dotdot | path-traversal | reject | exit-2/hap-zip-unsafe | install-ok `code=` | over-strict | retain: safety-oriented refusal of path escape |
| p6d-flip-central-crc | zip-crc-mismatch | reject | exit-2/hap-zip-invalid | install-error `code=9568340 install parse no profile.` | unattributable | record limit: profile/signature-pipeline refusal, not evidence about the defect |
| p6d-trailing-append | zip-trailing-data | reject | exit-2/hap-not-zip | n/a `sample signer refused: file can support a maximum size of 4G and 65535 sub files` | untestable | record limit |
| p6d-comment-inject-valid | zip-eocd-comment | accept | ok/ok | install-error `code=9568337 install parse unexpected.` | leak | retain: legal EOCD comment is never echoed, so there is no injection risk; device refuses it — option: reject non-empty comments to match the device |
| p6d-lie-usize-zero | size-lie-declared-zero | reject | exit-2/hap-entry-too-large | install-error `code=9568340 install parse no profile.` | unattributable | record limit: profile/signature-pipeline refusal, not evidence about the defect |
| p6d-encrypted-flag | zip-encrypted | reject | exit-2/hap-zip-unsupported | n/a `sample signer refused: cate in profile: OpenHarmony Application Release 12-24 20` | untestable | record limit |
