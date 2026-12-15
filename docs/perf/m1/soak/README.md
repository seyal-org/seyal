# Scale-10 soak

**Result: PASS, exit 0.** The seven scenarios and the 610-second flood run stayed within the measured budgets at source SHA `9ce9fe972b6d2f8f13ac45bfd8a759acaebc5090`.

Scenario budgets for the round were +24 MiB RSS after completion, +64 MiB peak RSS, +8 file descriptors, +8 threads, 72 MiB peak disk, and at most 5% refused calls.

| Scenario | Operations | Result |
|---|---:|---|
| Session churn | 2,024 | Pass. No refused or unexpected operations. RSS ended +2,224 KiB, with +15,936 KiB peak growth. |
| Client churn | 80,000 | Pass. No refusals or unexpected results. Peak 23/128 connections, 14 in flight, no waiting requests, and no busy refusals. |
| Event churn | 8,026 | Pass. No refused or unexpected operations. RSS ended +3,376 KiB, with +35,408 KiB peak growth. |
| Job spool | 450 | Pass. No refused or unexpected operations. Peak disk use was 18,856 KiB. |
| Hook storm | 37,877 | Pass. No refused or unexpected operations. |
| Bulk | 5,702 | Pass. No refused or unexpected operations. |
| Restart | 4 | Pass. All 16 files remained present. |

The flood series contains 61 samples over 610 seconds. The fit uses the last 46 samples. RSS slope was +0.032 MiB/min against a 2.0 limit. File-descriptor slope was −0.027/min against a 0.2 limit. Thread slope was −0.027/min against a 0.2 limit. All three passed.

The [numeric flood CSV](flood.csv) preserves the measured `t`, RSS, file-descriptor and thread values. Per-scenario figures above are sanitized from the completed soak summary.
