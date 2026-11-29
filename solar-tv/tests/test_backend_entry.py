"""A generated ABI-to-bytecode certificate rejects a changed runtime exit."""

import json
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

from test_cli import ROOT, SOLAR

sys.path.insert(0, str(ROOT))
sys.path.insert(0, str(ROOT / "tools"))
import check_backend_entry as backend
from validator import entry_proof, heap_entry, native, type_prune, world
from validator.common import Unsupported


class BackendEntryTests(unittest.TestCase):
    def test_generated_certificate_checks_the_emitted_exit(self):
        replay = native.default(SOLAR)
        entry_proof.success(
            backend.build_model(backend.TIMEOUT, backend.MODULE), backend.MODULE
        )
        with tempfile.TemporaryDirectory() as folder:
            directory = Path(folder)
            contract, _ = backend.compile_fixture(
                SOLAR,
                directory,
                ROOT / "examples/solidity/abi-bytecode/Entry.sol",
                optimization="gas",
                contract_name="Entry",
            )
            mir = backend.captured_mir(directory, "Entry")
            image = bytes.fromhex(contract["bin-runtime"])
            fixture_path = directory / "world.json"
            fixture_path.write_text(
                json.dumps(
                    {
                        "version": 1,
                        "calldata": "0x8f51edf8" + f"{1:064x}{11:064x}",
                        "accounts": [{"address": 65536, "storage": {"7": "42"}}],
                    }
                )
            )
            fixture = world.read(fixture_path, SOLAR, "exact")
            model = type_prune.export(mir, replay, backend.TIMEOUT)
            catalog = native.catalog(replay, backend.TIMEOUT)
            setup = backend.setup(fixture)
            proof = backend.certify(
                directory, backend.bindings(model, catalog, image, mir) + setup
            )
            rust = backend.replay(
                fixture_path,
                SimpleNamespace(solar=SOLAR, replay=replay),
                mir,
                image,
                proof,
            )
            minimum = proof["required"]
            funded = minimum + 17
            self.assertGreater(minimum, 0)
            self.assertEqual(minimum, proof["charged"])
            self.assertEqual(
                [rust["bytecode"][gas][0] for gas in (minimum - 1, minimum, funded)],
                ["out-of-gas", "success", "success"],
            )

            returns = []
            pc = 0
            while pc < len(image):
                opcode = image[pc]
                if opcode == 0xF3:
                    returns.append(pc)
                pc += 1 + (opcode - 0x5F if 0x60 <= opcode <= 0x7F else 0)
            (pc,) = returns
            changed = image[:pc] + b"\xfd" + image[pc + 1 :]
            altered = backend.bindings(model, catalog, changed, mir) + setup
            rejected = directory / "rejected"
            rejected.mkdir()
            with self.assertRaisesRegex(Unsupported, "MIR completion.*differs"):
                backend.certify(rejected, altered)

            backend.checked_module(
                rejected,
                "Disagreement",
                altered
                + f"""
theorem changedExit :
    ((EVM.State.execute 100 cfg journal {{frame with gas := {funded}}}).toOption.map Result.stop) =
      some Stop.reverted := by decide +kernel
theorem logicalExit : ((observeMir (runMir [])).map Exit.stop) =
    some Stop.success := by decide +kernel
#print axioms changedExit
#print axioms logicalExit
""",
                axioms=2,
            )
            mutation = heap_entry.observe(
                changed,
                {**fixture, "gas": funded},
                backend.FORK,
                replay,
                backend.TIMEOUT,
            )
            self.assertEqual(mutation, ["revert", *rust["bytecode"][funded][1:]])
