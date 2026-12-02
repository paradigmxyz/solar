# Solar TV

Lean models for the compiler’s execution and translation checks.

Build the models from `solar-tv` with `lake build SolarTV`.
The typed MIR model uses the EVM model for external messages.

The opt-in compiler capture is available with `-Zsolar-tv=<directory>` and
`-Zsolar-tv-capture`. The `solar-tv-replay` bridge accepts the original
captured IR as JSON and exports typed models with `--mir-model` and
`--evm-model`.
