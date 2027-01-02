# third_party

Submodules for living forks we rebase; our own JS engine; vendored copies
for small frozen deltas; snapshots for test input. Only the forks, the JS
engine and the vendored crates ship in the binary.

## Linked worktrees

A linked worktree needs the build submodules but not a second copy of
their objects, and not the 1.2 GB WPT tree. After `git worktree add`,
run:

    tools/worktree-init

It initializes html5ever, stylo, and vello with the canonical
checkout's clones as git alternates: the
worktree keeps its own checkouts and refs, while immutable objects are
read from the canonical store. It also sets
`submodule.third_party/wpt.update=none` in that worktree's config, so a
later `git submodule update --init` skips WPT (`--recursive` also pulls
upstream test fixtures the build does not use). The harness resolves the
canonical WPT checkout through `git worktree list` and still runs the
worktree's binary against the full suite. A branch that bumps the WPT pin
needs its own checkout plus `--wpt-root`.

Keep the canonical checkout: the alternates point into it. Initialize
worktrees with this script, not a bare `git submodule update --init`,
which clones each submodule's object store again.

## Forks (submodules, ship in binary)

- html5ever at third_party/html5ever, branch master.
  [patch.crates-io] html5ever, xml5ever, markup5ever, tendril and web_atoms.
  They share types, so all of them come from the fork.
- stylo at third_party/stylo, branch main.
  [patch.crates-io] every crate of its workspace, since they share types.
- vello at third_party/vello, branch sparse-strips-0.5.
  [patch.crates-io] vello_common, vello_cpu, and glifo (carrying Cloudflare
  Kitesurf's Apache-2.0 patches for backdrop-filter, ColorMatrix filters,
  shared gradient LUT, bounded row bands, blurred rounded-rect polynomial
  p-norm, glyph mask cache, and SIMD fine-kernel optimizations). Own workspace,
  excluded from ours.
- Update: pull upstream in the submodule, push the fork branch, bump
  the pointer here. Check pins with git submodule status. Fresh clones
  (canonical checkout): git submodule update --init.
- Patch scope: keep fork changes small and self-contained so pulling from
  upstream stays easy. Track larger upstream or feature gaps as GitHub issues;
  `git log upstream/<branch>..HEAD` is the live patch list.
- Conflicts: upstream wins — take upstream's shape and re-apply our patch
  on top. The fork carries fixes upstream has not taken yet, not a competing
  design.

## JS engine (ours, ships in binary)

- QuickJS and its Rust bindings at third_party/rquickjs (the C code is in
  sys/quickjs). [patch.crates-io] paths; own workspace and Cargo.lock,
  excluded from ours.
- We own this code and do not sync it with upstream. Change it in place.
  Its history up to the move is on the `vendored-2027-01` branches of
  tinybrowser-dev/rquickjs (d918222, upstream 8d6028f) and
  tinybrowser-dev/quickjs (d9e9545, upstream fb0deb2).
- Left out of the copy: the qjs shell, napi tests, fuzzers, examples, docs,
  packaging, and the wasm32-unknown-unknown libc.
- `tools/quickjs test` (`tools/check quickjs`) runs its tests.
  `tools/quickjs codegen` rebuilds the bytecode headers of the built-ins
  written in JS after a bytecode change.
- Atom constants come from quickjs-atom.h at build time. The other bundled
  bindings in sys/src/bindings are per target; declare a new C function once,
  in sys/src/lib.rs.

## Vendored crates (ship in binary)

- weedle4: sagudev/weedle4 at 7dd96ea plus our async_sequence grammar
  patch (WebIDL async-iterable). Build-only dep via
  crates/webidl-bindgen/Cargo.toml. Update: copy new tree over,
  re-apply the grammar patch, rebuild over all pinned extracts.
  Upstream tip is our pin (2026-10-15); recent commits are bot data syncs.
- fontconfig-parser 0.5.8 with roxmltree moved 0.20.0 -> 0.21.1
  (usvg/fontique already pull 0.21; one parser linked).
  [patch.crates-io] path. Update: copy new release over, re-apply the
  one-line bump, run crate tests + workspace build. Upstream inactive
  since 2025-05-12.

## Test data (never ships)

- WPT submodule at third_party/wpt. IDL extracts snapshotted to
  crates/webidl-bindgen/idl/ via tools/webidl/import (manifest pins
  revision + sha256; tools/check enforces). Never edit extracts to
  match code. Runner: tools/wpt/cli.py; parser gate:
  html/syntax/parsing/html5lib_*.html.
- Blink inspector-protocol snapshot at third_party/blink-cdp.
  Revision in REVISION file. Update: set REVISION, run
  tools/cdp-tests/update. Runner: tools/cdp-tests/run.
- Chromium extension API test snapshot at
  third_party/chromium-extension-tests. Revision in REVISION file.
  Update: set REVISION, run tools/extension-tests/update. Runner:
  tools/extension-tests/run.
