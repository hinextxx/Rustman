# simsimd-pure compatibility crate

This private crate provides the small `simsimd::SpatialSimilarity` API surface
used by Turso 0.7.2. The upstream SimSIMD package compiles a C implementation,
which conflicts with Rustman's pure-Rust runtime requirement.

The implementation intentionally supports only the `f32` and `f64` dense-vector
operations referenced by Turso. It contains no unsafe code, native build script,
or foreign-function interface. Remove the crates.io patch when Turso exposes a
pure-Rust vector backend or makes SimSIMD optional.
