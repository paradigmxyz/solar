# Composing the driver's statement with the backend proof

These files compose the certification driver's published statement for
`solar-tv/examples/solidity/abi-bytecode/Entry.sol` with the solar-tv backend
proof of the same compile, and check the result in one kernel environment.

- `gen_match.py` retargets the backend's generated MIR path proofs
  (`ModelPaths.lean`) at the driver's exported first lowered MIR (`stage0`) and
  proves `stage_match`: both modules give the same result view on every call.
- `EntryCertificate.lean` proves `spec_to_bytecode` from the driver's statement
  at the certified tier: on every call it covers, the source's result, which
  solar-verify's exported spec allows and meets, is what EthLib's frame does on
  the exact runtime bytes, at every gas. `EntryCertificateCompiled.lean` is the
  same composition for a run without a specification (`source_to_bytecode`).
- `EntryReceiptSpec.lean` bundles the driver's statement, the byte binding,
  `stage_match` and `spec_to_bytecode` into one proposition, `Receipt`, for
  the closure replay (solidity-lean's `certify replay`). `EntryReceipt.lean` does the same for
  the compiled tier with `EntryProperty.lean`, a statement of the function's
  NatSpec on the exact bytes; `EntryPropertyMut.lean` states a wrong result and
  must fail.
- `joint_check.sh` compiles them against the driver's own solidity-lean build.
  `FORK=fusaka` instantiates the EthLib side of the backend adapters at Osaka,
  the fork the driver compiles for; `return-to-revert` replaces the runtime's
  `RETURN` with `REVERT` and must fail. `control_stage.sh` mutates `stage0`
  and requires `stage_match` to fail.

Run the driver on the annotated source (`tools/certify/certify Entry.sol
natspec`), run solar-tv's model-adapter check against the driver's solidity-lean pin with
`adapters.py`, which passes the pin as an explicit argument to the unchanged
`solar-tv/tools/check_model_adapters.py` (`PYTHONPATH=solar-tv uv run --locked
--all-packages python tools/certify/backend_compose/adapters.py --source-pin
"$(cat tools/certify/solidity-lean.rev)" --fixture Entry ...`), then
`NAME=<run name> CERT=EntryCertificate FORK=fusaka RECEIPT=1 RECEIPT_SRC=EntryReceiptSpec joint_check.sh <driver clone> <backend output> <backend cache> <out>`.

This is a hand-run harness, not a driver step: `scripts/certify` does not call
it and CI does not run it.
