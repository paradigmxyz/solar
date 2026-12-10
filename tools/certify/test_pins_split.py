"""The two solidity-lean pins: tools/certify/solidity-lean.shell.rev, which generic.py and
scripts/certify run against, may lead or trail tools/certify/solidity-lean.rev, which the Rust
driver (solar-certify, its pins.json), the ERC20 runner (erc20_any/gen.pins) and the other tools
keep. Moving the shell pin must leave the shared pin, pins.json and gen.pins where they are."""

import hashlib
import json
import pathlib
import re
import unittest

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent

SHARED = "06e5da0847cd7ba7aafe354ac17b92262e12eec9"
SHELL = "46492dc3e4eb4f99f45b7f8e33af72d56d01bd49"
# erc20_any/gen.pins as it pins the frontend chain at SHARED.
GEN_PINS_SHA256 = "2709f12179f480f4b1521ad7b25782e3494d248b2b01dfec3fe2b52573189cbe"


def rev(name):
    return (HERE / name).read_text().strip()


class Pins(unittest.TestCase):
    def test_shared_pin_unmoved(self):
        self.assertEqual(rev("solidity-lean.rev"), SHARED)

    def test_pins_json_follows_the_shared_pin(self):
        body = json.loads((HERE / "pins.json").read_text())["body"]
        self.assertEqual(body["solidity_lean"]["commit"], SHARED)

    def test_gen_pins_unmoved(self):
        text = (HERE / "erc20_any" / "gen.pins").read_bytes()
        self.assertEqual(hashlib.sha256(text).hexdigest(), GEN_PINS_SHA256)
        self.assertIn(f"({SHARED})", text.decode())

    def test_shell_pin(self):
        self.assertEqual(rev("solidity-lean.shell.rev"), SHELL)

    def test_shell_driver_reads_the_shell_pin(self):
        """generic.py, scripts/certify and the checkout scripts/certify asks for read the shell
        pin, and never the shared one."""
        gen = (HERE / "generic.py").read_text()
        self.assertIn('PIN_FILE = "solidity-lean.shell.rev"', gen)
        self.assertNotIn('"solidity-lean.rev"', gen)
        sh = (ROOT / "scripts" / "certify").read_text()
        self.assertIn(
            'pin="$(tr -d \'[:space:]\' < "$here/solidity-lean.shell.rev")"', sh
        )
        self.assertRegex(
            sh,
            re.escape(
                'CERTIFY_PIN_REV=solidity-lean.shell.rev bash "$here/checkout.sh"'
            ),
        )
        self.assertNotRegex(sh, r'< "\$here/solidity-lean\.rev"')


if __name__ == "__main__":
    unittest.main()
