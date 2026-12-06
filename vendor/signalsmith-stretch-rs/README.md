# Vendored Signalsmith Stretch Rust wrapper

This is a local, reproducible copy of the Rust FFI wrapper used by Lemon Studio's
time-stretch DSP. The Rust wrapper API and C++ bridge are from
[colinmarc/signalsmith-stretch-rs](https://github.com/colinmarc/signalsmith-stretch-rs)
at commit `92b8b438c313a727de704c6cf7cabce213e10593`.

The native headers are refreshed from:
- [Signalsmith Stretch](https://github.com/Signalsmith-Audio/signalsmith-stretch), commit
  `88061fd4eda56a2353c5d65c74aa3f4ccf76f9da` (version 1.3.2).
- [Signalsmith Linear](https://github.com/Signalsmith-Audio/linear), commit
  `7bb1c8f36794d6980080ce817c91f8da8fe56a66`.

The headers are kept locally so CI and Android builds use exactly the same
source without depending on nested Git submodules or a moving upstream branch.
Original MIT notices are preserved in the adjacent license files.

The wrapper constructs each stretcher with a fixed seed (0) instead of using
`std::random_device`. This makes offline clip rendering reproducible across
instances and prevents identical tempo-sync operations from producing different
waveforms due to phase randomisation.
