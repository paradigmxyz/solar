# Solar TV

The validator checks MIR and EVM IR pairs with the Lean kernel and independently
replays candidate counterexamples in Rust.

```sh
cargo build -p solar-compiler -p solar-tv-replay
(cd solar-tv && lake build SolarTV)
solar-tv/solar-tv mir solar-tv/examples/mir/dce/{before,after}.mir
solar-tv/solar-tv evmir solar-tv/examples/evmir/peephole/{before,after}.evmir
```

The capture hook is opt-in. Capturing preserves the ABI and emitted bytecode.
