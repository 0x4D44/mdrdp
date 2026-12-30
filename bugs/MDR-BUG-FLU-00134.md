# MDR-BUG-FLU-00134 — Windows: a closed SSH port is diagnosed as dropped, not as nothing listening

- **State:** Open
- **Priority:** Should
- **Severity:** Low
- **Area:** native/sshsetup
- **Raised:** 2026-12-30T23:30:49Z
- **Discovery source:** Agent
- **Owner:** -
- **Owner role:** -
- **Owner run:** -
- **Owner host:** -
- **Owner branch:** -
- **Owner base:** -
- **Owner fingerprint:** -
- **Owner since:** -
- **Owner until:** -
- **Verify retry after:** -
- **Held branch:** -
- **Legacy fixed run:** -
- **Attempts:** fix=0, doubt=0, indeterminate=0
- **State history:** Open (2026-12-30T23:30:49Z, raised via `deltic bugs new --land` model=claude-opus-5-6@low)

## Observation

On Windows, sshsetup::diagnose_on reports Dropped for a closed local port instead of NothingListening, so the
SSH set-up advice names the wrong cause. The connect attempt ran for about 2 s and did not come back as refused
within PROBE_TIMEOUT.

Seen on ANNEAL, 2026-12-30, at a3f93db: `cargo test --lib closed_port` failed twice out of two
(sshsetup::tests::a_closed_port_is_diagnosed_as_nothing_listening_end_to_end, left: Dropped, right: NothingListening).
The Windows unit tests are not part of the usual checks, which only type-check that target.

Seen once in two full runs on the same busy machine, probably load:
native::session::tests::auxiliary_startup_rolls_back_after_post_worker_spawn_failures ("did not stop within 100ms").

Evidence fingerprint: `manual:v1:windows-a-closed-ssh-port-is-diagnosed-as-dropp-f6e0a943cc48b7d4`


## Fix

<unfixed — raised only>

## Notes
