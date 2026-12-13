# Fixed offline namespace candidate

This profile is used only by the operator readiness harness with both `-NamespaceDiagnostics` and `-SeccompCandidate`. It does not configure the application, Docker daemon, native workers or simulation workers. The default harness selection still uses Docker's built-in profile.

Source: [Moby seccomp v0.1.0 default](https://github.com/moby/profiles/blob/c936cc7b4074219137bc0bee45670f5e4618d462/seccomp/default.json), Apache-2.0; the upstream license is included beside the profile. Upstream Git blob: `dafe5cf6a6a3e7f4766037ed0366631b06968160`. Original SHA-256: `01536f1d1df938ae611eba20d6349e0de7a99b6ecdee1549427a0b01b8301e28`.

The complete profile retains all 31 original rules, default action/errno and architecture map. Exactly two rules are appended, each allowing `unshare` with argument 0 equal to one value and `includes.arches = ["amd64"]`:

| Decimal | Hexadecimal | Flags |
| --- | --- | --- |
| 268435456 | 0x10000000 | CLONE_NEWUSER |
| 268566528 | 0x10020000 | CLONE_NEWUSER with CLONE_NEWNS |

Reviewed complete candidate SHA-256: `caf718df997f94093554a52dd4388dc739e2174e095b0062caab0a4fe26a78fa`. Its tab indentation and absent final newline match the reviewed byte generation. No clone, clone3, mount, pivot_root, umount2 or setns rule is added. Existing capability-gated rules remain intact; the worker still drops every outer capability.

The harness accepts only Engine 29.1.3, commit `fbf3ed25f893e6ce21336f1101590e40a13934f4`, Linux amd64 for the candidate. It snapshots exact bytes in a generated private directory and checks the daemon's complete returned policy before starting a worker. A path, unconfined option, altered body, extra permission or different engine is rejected. The host's selected-policy evidence is separate from the child measurement; neither establishes complete Codex readiness.

This permission applies to every process inside the selected fixture container, not specifically to an executable. Success of the two raw calls does not establish Bubblewrap readiness. Broader namespace and mount allowances require a separate exact review. Do not reuse this fixed engine-era profile as an automatically maintained production security baseline.

## Reviewed Bubblewrap offline candidate

`bubblewrap-offline.json` is selected only with `-NamespaceDiagnostics -BubblewrapCandidate`; it is mutually exclusive with `-SeccompCandidate`. The built-in and two-rule controls remain available. SHA-256: `9fa1686a9040f72795ad4176eee5d3adb77a9d04ea635cc3f4e6cd589e044150`.

This complete profile preserves the two-rule candidate's 33 rules and appends twelve amd64 allowances in the following order. All other rules, architecture mapping, default errno and default action are unchanged.

| Syscall | Exact argument condition |
| --- | --- |
| clone | argument0 = 0x10020011 and argument1 = 0 |
| clone | argument0 = 0x78020011 and argument1 = 0 |
| mount | argument3 = 0x8c000 |
| mount | argument3 = 0x6 |
| mount | argument3 = 0xc0edd000 |
| mount | argument3 = 0xd000 |
| mount | argument3 = 0xe |
| mount | argument3 = 0xa |
| mount | argument3 = 0x4c000 |
| mount | argument3 AND 0xffffffffffdff3f2 = 0x9022 |
| pivot_root | No argument filter |
| umount2 | argument1 = 2, MNT_DETACH |

The masked remount rule uses exact UInt64 integer `18446744073707451378`, with valueTwo `36898`; floating-point conversion is not accepted. It permits only the source's six optional read-only/nodev/noexec/access-time flag bits, covering 64 combinations. A remount is not necessarily read-only: device binds also use this path. Seccomp cannot inspect the pointed-to mount path, filesystem type or options string, and these allowances are not limited to the Bubblewrap executable.

References: Codex 0.162.1, commit `092d3acd6bec3e3a14bdc7e7a2810ab628ab759d`, `codex-rs/vendor/bubblewrap/{bubblewrap.c,bind-mount.c,utils.c}` and `codex-rs/linux-sandbox/src/bwrap.rs`. The pinned runtime package and engine remain unchanged. The new negative canary enters its own user/mount namespace and attempts write-enabling bind-remounts of fixed covering mounts for `/source`, `/tmp` and `/output`. It requires permission-class errors, preserved other flags and unchanged mounts. Unknown or ambiguous mount options, an unrelated errno, failed namespace creation or a successful remount cannot establish safety.

This profile remains an offline test artifact. No application execution gate or daemon default is changed; real/model-turn behavior requires separate validation and authorization.
