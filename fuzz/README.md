# Fuzz testing

The cargo-fuzz targets exercise each legacy binary reader, the compiled MECCA
decoder, the CTL lexer/loader, Telnet negotiation, FTN packet decoding, the
MECCA compiler, and the MEX VM image loader. Small starting corpora are kept
under `corpus/<target>/`.

Install the nightly toolchain and cargo-fuzz once, then run an individual
target from the repository root:

```sh
rustup toolchain install nightly
cargo install cargo-fuzz
cargo +nightly fuzz run ctl_parser
```

To match the scheduled CI run:

```sh
cargo +nightly fuzz run ctl_parser -- -max_total_time=600
```

CI runs every target for ten minutes on its weekly schedule and on manual
workflow dispatch. A reproduced crash can be minimized and saved to the
target's corpus with `cargo +nightly fuzz tmin <target> <crash-file>`.

The 64-caller server benchmark is opt-in because its latency threshold is
hardware-dependent:

```sh
cargo test -p impd --release --test load -- --ignored --nocapture
```

It exercises 32 Telnet and 32 SSH users. While all callers stay online, 16
read a message and 16 list files, evenly split across transports; all then
join a shared chat channel. It reports p99 prompt latency and resident-memory
measurements, and fails if p99 exceeds 100 ms or any operation errors.
