# Perex source and local changes

Base: [`perex` 0.1.22](https://crates.io/crates/perex/0.1.22), upstream commit
`891bde527fab48569f39f1d71d310eeb50b72aeb` (from `.cargo_vcs_info.json`).
SHA-256 of `perex-0.1.22.crate`:
`965c576ef49116ad307fdb91221c55457fd67754b911f9ad130b3317c4d6c3d2`.

The registry crate is not a substitute for this copy. The stream parser calls
`prepare_ordered` and `find_with_reference_eq`, which are not in the archive.

## Differences from the archive

- `src/compiler.rs` and new `src/compiler/alternatives.rs`: add ordered literal
  alternatives and shared-prefix handling for V8 compatibility. Clamp decimal
  counts to `i32::MAX` instead of rejecting `u32` overflow.
- `src/executor.rs`: add a host comparator for equal-width UTF-16 backreferences
  under Unicode ignore-case matching, including reverse matching. Remove the
  selectable-Unicode layout attribute.
- `src/properties.rs`: use the bundled Unicode tables instead of a replaceable
  provider. Add `next_boundary` for class checks during alternative ordering.
  Omit `src/properties/tests.rs`.
- `src/lib.rs`: remove `no_std`, the conditional `std` import, the Unicode
  provider installation export, and the DFA and native modules. Omit
  `src/dfa.rs` and `src/native/`. Remove `scan_range` in
  `src/executor/candidate.rs`, and the selectable-Unicode layout attribute and
  `end_bound` accessor in `src/program.rs`.
- Replace the publication manifest with a private package manifest. Omit the
  upstream publication metadata, include list, `selectable-unicode` feature,
  `.cargo_vcs_info.json`, `Cargo.toml.orig`, `Cargo.lock`, `CHANGELOG.md`,
  `README.md`, `docs/`, and `tests/README.md`.
- `LICENSE` contains the upstream Perex MIT notice followed by the Unicode
  License V3 notice. `third_party/unicode/17.0.0/` retains the archive's
  license and source receipt. The generated Unicode tables are unchanged.

All other retained source files match the archive. The standalone package
includes both notices in its root `LICENSE`.
