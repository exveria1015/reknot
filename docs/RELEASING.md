# Preparing a release

English | [日本語](../docs_ja/RELEASING.md)

The release candidate is `v0.1.0-rc.3`. The `reknot`,
`reknot_abi` and `reknot_macros` crate versions are `0.1.0-rc.3`; internal registry
requirements use that exact version. Examples and generated application versions
are independent of the SDK version. The GitHub source prerelease and the three
crates.io packages are published separately from the same verified commit.

## Select the source revision

Use the final release-preparation commit on `main`. Compare it with the previous
tag using `git diff --stat v0.1.0-rc.2 HEAD` and review the matching entry in the
[changelog](../CHANGELOG.md). Verify from a clean working tree and record
`git rev-parse HEAD` in the release notes. Keep published tags at their original commits.

For a later candidate, update all three SDK versions, the exact internal dependency
requirements, `Cargo.lock`, the changelog and the intended tag together. Run
`cargo metadata --format-version 1 --offline` after the version change and inspect
the lockfile diff; unrelated dependency upgrades are not part of release preparation.

## Verify the candidate

The final source revision must pass all nine jobs in
[CI](../.github/workflows/ci.yml): Windows/Linux core and package checks,
Windows/Linux core MSRV, Bevy MSRV, both Miri borrow models and Windows/Linux GUI.
The core jobs also run typed native reload, the generated project, the framework
bridge and the extracted-package consumer. Linux GUI includes real WebView
interaction; Windows GUI covers the backend without opening a window.
Also verify the three [object JIT jobs](../.github/workflows/jit.yml) for this
candidate: Rust ELF on Linux, Rust COFF on Windows and the Windows LLVM bridge.

Check both lockfiles against current advisories from the repository root. The
Rust command requires `cargo-audit`. For each finding, check which feature and
target actually pull the dependency into the build and record any unresolved advisory.

```sh
cargo audit
npm audit --prefix examples/quiz_room/js --package-lock-only
```

Run the package publish rehearsal from a clean checkout:

```sh
cargo publish --dry-run --locked -p reknot_abi -p reknot_macros -p reknot
```

Use a Cargo version supporting multi-package publication. The core build MSRV is Rust 1.95. A successful
dry-run or patched extracted-package consumer does not reserve names, prove
registry ownership or verify an actual download from crates.io.

Confirm the candidate can be fetched into a fresh checkout and the documented
commands resolve there. Verify repository links after changing the default branch
or repository name. Keep local logs outside the source tree committed to Git.

## Prepare and publish the source RC

Prepare a GitHub **draft prerelease** with title `Reknot v0.1.0-rc.3`, tag
`v0.1.0-rc.3` and the verified full commit SHA as its target. Include:

- The source SHA and links to the successful Rust and object JIT workflow runs.
- Changes since rc.2, including typed layered COFF/ELF development, optional
  MessagePack, Managed collection, the built-in producer and the loader and cleanup fixes.
  Include the Rust API migration notes from the changelog.
- Windows/Linux coverage; Rust 1.95 core and Rust 1.97.1 Bevy requirements.
- The limitations below and links to the changelog and compatibility contract.
- Source-checkout instructions and the issue reporting destination.

Publish the prerelease when ready to make the candidate available. Creating a draft
alone does not publish its tag. After publication, fetch the tag and confirm that
it resolves to the verified commit. Use a new version for subsequent fixes.
The following commands are for an already published candidate:

```sh
git clone --branch v0.1.0-rc.3 --depth 1 https://github.com/exveria1015/reknot.git
cd reknot
cargo run -p typed_bot_host --locked
```

The installed `reknot-new` can use a fixed Git commit without retaining this checkout.
Use the same verified full SHA for `cargo install --git ... --rev SHA` and `reknot-new PATH --sdk-rev SHA`.
The default registry route requires separate crates.io publication. See [typed handlers](TYPED_HANDLERS.md).

## State the limits

Reknot targets trusted Rust logic during local development. Build host and logic
together against the same SDK and compatible target/toolchain. Typed development
supports native libraries and the experimental layered COFF/ELF backend. Both
support Drain and registered-worker Restart. Typed contracts use format v2 and
require `JsonSchema`. JSON is the default message format. Changing a handler
to MessagePack requires the `typed-binary` feature and a contract-version update.
Handler input/output contract changes require rebuilding/restarting the host; worker state changes use explicit migration.

Handler ABI 5 and task-control ABI 2 retain their bounded prefix reads and optional
extension headers. This does not promise interoperability between different SDK
revisions; use the same SDK for host and logic. Request cancellation waits require
the cancellation ABI 1 extension and fail explicitly if it is absent.

`REKNOT_CACHE_ROOT` is the only cache-root environment variable, and
`reknot-cache-v1` is the only supported session marker. Earlier aliases are ignored;
unsupported existing cache files are not migrated or deleted. See
[retention and cleanup](RETENTION_AND_CLEANUP.md).

Native images stay loaded by default. The default router budget is 32 cumulative
load attempts, including failed native loads. Explicit native reclamation needs
the application's quiescence proof and does not refund that budget. Checked
COFF/ELF also offers an unsafe opt-in Managed policy with live image/page budgets
and owner-thread collection. Its std/support foundation stays resident.
External-effect rollback, production rollout and macOS validation are outside
the current scope. Windows interactive GUI behavior is not covered by the automated
backend tests. See [compatibility](COMPATIBILITY.md) and [testing](TESTING.md).

## Publish crates separately

Recheck crate name availability
and account ownership immediately before publication. Use one agreed version across
the SDK packages and exact internal requirements, rerun the final CI and dry-run,
then publish `reknot_abi` and `reknot_macros` before `reknot`.

After publication, build a new consumer outside this workspace with registry
dependencies only: no `path`, Git dependency, `[patch]` or inherited local Cargo
configuration. Check both default typed/native and `default-features = false`
configurations. Only this verifies the actual registry installation route.

## Report problems

Report reproducible issues at
[Reknot issues](https://github.com/exveria1015/reknot/issues). Include the version or
commit, OS/target, `rustc --version`, feature flags, reproduction steps and relevant
error output. Remove credentials and private application data before posting.
