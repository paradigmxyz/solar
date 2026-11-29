# Composing the driver's statement with the backend proof

These files compose the certification driver's published statement for
`solar-tv/examples/solidity/abi-bytecode/Entry.sol` with the solar-tv backend
proof of the same compile, and check the result in one kernel environment.

- `gen_match.py` retargets the backend's generated MIR path proofs
  (`ModelPaths.lean`) at the driver's exported first lowered MIR (`stage0`) and
  proves `stage_match`: both modules give the same result view on every call.
- `EntryCertificateCompiled.lean` proves `source_to_bytecode`: on every valid
  call, the source's result is what EthLib's frame does on the exact runtime
  bytes, at every gas.
- `EntryProperty.lean` proves `echo_property`, the function's NatSpec
  (`succeeds-if msg.value == 0 && enabled`, `ensures result == value`), on the
  exact bytes. `EntryPropertyMut.lean` states a wrong result and must fail.
- `EntryReceipt.lean` bundles the driver's statement, the byte binding,
  `stage_match`, `source_to_bytecode`, `echo_property` and a witness that the
  property's premises hold into one proposition, `Receipt`, for
  `tools/certify/replay_closure.lean`.
- `joint_check.sh` compiles all of them against the driver's own solidity-lean
  build. `FORK=fusaka` instantiates the EthLib side of the backend adapters at
  Osaka, the fork the driver compiles for; `return-to-revert` replaces the
  runtime's `RETURN` with `REVERT` and must fail. `control_stage.sh` mutates
  `stage0` and requires `stage_match` to fail.

Run the driver on the source (`tools/certify/certify Entry.sol none`), run
`solar-tv/tools/check_model_adapters.py --fixture Entry` against the driver's
solidity-lean pin, then
`NAME=<run name> CERT=EntryCertificateCompiled FORK=fusaka PROPERTY=EntryProperty RECEIPT=1 joint_check.sh <driver clone> <backend output> <backend cache> <out>`.
