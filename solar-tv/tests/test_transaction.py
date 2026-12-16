"""Kernel and evm2 agreement at the transaction boundary."""

import json
import subprocess
import tempfile
import unittest
from pathlib import Path

from test_cli import CLI, ROOT, SOLAR

EXAMPLES = ROOT / "examples/evmir/transactions"
CURVE_ORDER = 0xFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFEBAAEDCE6AF48A03BBFD25E8CD0364141
CREATED = "0xec1d6d2ccb96f0f8260795441d34dae634fd7047"
DEPLOY_STOP = "0x5f5f5260015ff3"

# The same public fixture signer authorizes clearing at nonce 1 for any chain.
CLEAR = {
    "chainId": "0x0",
    "address": "0x0000000000000000000000000000000000000000",
    "nonce": "0x1",
    "yParity": "0x1",
    "r": "0x79be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798",
    "s": "0x410fbe615676151886af9bd4c4397e2e0502f9fece21f46f30362b38502d424b",
}


def push(value):
    size = (value.bit_length() + 7) // 8
    return bytes([0x5F + size]) + value.to_bytes(size, "big")


def call(opcode, target, *, requested=0xFFFFFF, value=0, output=0):
    operands = [output, 0, 0, 0]
    if opcode in (0xF1, 0xF2):
        operands.append(value)
    return b"".join(map(push, [*operands, target, requested])) + bytes([opcode])


def account(address, code=b"", *, balance=0):
    return {
        "address": address,
        "nonce": 1,
        "balance": balance,
        "code": "0x" + code.hex(),
    }


def amsterdam_headers():
    zero = "0x" + "00" * 32
    parent = {
        "parentHash": zero,
        "sha3Uncles": "0x1dcc4de8dec75d7aab85b567b6ccd41ad312451b948a7413f0a142fd40d49347",
        "miner": "0x" + "00" * 20,
        "stateRoot": zero,
        "transactionsRoot": zero,
        "receiptsRoot": zero,
        "logsBloom": "0x" + "00" * 256,
        "difficulty": "0x0",
        "number": "0x12",
        "gasLimit": hex(30_000_000),
        "gasUsed": hex(20_000_000),
        "timestamp": "0x64",
        "extraData": "0x1234",
        "mixHash": zero,
        "nonce": "0x" + "00" * 8,
        "baseFeePerGas": "0x64",
        "withdrawalsRoot": zero,
        "blobGasUsed": hex(15 * 2**17),
        "excessBlobGas": "0x0",
        "parentBeaconBlockRoot": zero,
        "requestsHash": zero,
    }
    return {
        "parent": parent,
        "header": {
            **parent,
            "number": "0x13",
            "timestamp": "0x65",
            "gasUsed": "0x0",
            "baseFeePerGas": "0x68",
            "blobGasUsed": "0x0",
            "excessBlobGas": hex(5 * 2**17),
            "blockAccessListHash": zero,
            "slotNumber": "0x19",
        },
    }


class TransactionTests(unittest.TestCase):
    def check(self, fixture, *, timeout=60):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "tx.json"
            path.write_text(json.dumps(fixture))
            process = subprocess.run(
                [CLI, "transaction", path, "--solar", SOLAR, "--timeout", str(timeout)],
                text=True,
                capture_output=True,
                timeout=2 * timeout + 30,
                check=False,
            )
        self.assertEqual(process.returncode, 0, process.stdout + process.stderr)
        report = json.loads(process.stdout)
        self.assertEqual(report["evidence"], "kernel-and-rust-replay")
        return report["observation"]

    def test_revert_keeps_signed_authorization_and_refund(self):
        request = json.loads((EXAMPLES / "set-code-revert.json").read_text())
        report = self.check(request)
        self.assertTrue(report["admitted"])
        self.assertFalse(report["success"])
        self.assertEqual(report["accounts"][0], [1, []])
        nonce, code = report["accounts"][1]
        self.assertEqual(nonce, 1)
        self.assertEqual(code, [239, 1, 0, *int("0x10002", 16).to_bytes(20, "big")])
        self.assertEqual((report["spent"], report["refund"]), (46004, 9200))
        self.assertEqual(report["gas_used"], 36_804)

    def test_set_code_distinguishes_present_empty_and_absent_authorities(self):
        for fork in ("prague", "osaka"):
            for present, expected in ((True, (9_200, 36_804)), (False, (0, 46_004))):
                with self.subTest(fork=fork, present=present):
                    request = json.loads(
                        (EXAMPLES / "set-code-revert.json").read_text()
                    )
                    request["fork"] = fork
                    if present:
                        request["accounts"][-1]["balance"] = "0x0"
                    else:
                        request["accounts"].pop()
                    report = self.check(request)
                    self.assertTrue(report["admitted"])
                    self.assertEqual((report["refund"], report["gas_used"]), expected)

    def test_set_code_clears_only_the_touched_empty_recipient(self):
        for fork in ("prague", "osaka"):
            with self.subTest(fork=fork):
                request = json.loads((EXAMPLES / "set-code-revert.json").read_text())
                request["fork"] = fork
                request["accounts"][0].update(nonce=0, code="0x")
                untouched = "0x0000000000000000000000000000000000010003"
                request["accounts"].append({**account(untouched), "nonce": 0})
                request["inspect"].extend([request["tx"]["to"], untouched])
                report = self.check(request)
                self.assertTrue(report["success"])
                self.assertEqual(report["accounts"][-2:], [None, [0, []]])

    def test_clear_uses_updated_nonce_and_wildcard_chain(self):
        request = json.loads((EXAMPLES / "set-code-revert.json").read_text())
        request["fork"] = "osaka"
        request["tx"]["gas"] = hex(80000)
        request["tx"]["authorizationList"].append(CLEAR)
        report = self.check(request)
        self.assertEqual(report["accounts"], [[1, []], [2, []]])
        self.assertEqual(report["spent"], 71004)

    def test_high_s_and_wrong_chain_do_not_apply(self):
        for key in ("chainId", "s"):
            with self.subTest(key=key):
                request = json.loads((EXAMPLES / "set-code-revert.json").read_text())
                auth = request["tx"]["authorizationList"][0]
                if key == "s":
                    auth["s"] = hex(CURVE_ORDER - int(auth["s"], 16))
                    auth["yParity"] = hex(1 - int(auth["yParity"], 16))
                else:
                    auth["chainId"] = "0x2"
                report = self.check(request)
                self.assertEqual(report["accounts"], [[1, []], [0, []]])
                self.assertEqual(report["refund"], 0)

    def test_admission_rejects_unpaid_intrinsic_gas(self):
        request = json.loads((EXAMPLES / "set-code-revert.json").read_text())
        request["tx"]["gas"] = hex(45999)
        self.assertFalse(self.check(request)["admitted"])

    def test_receipt_floor_settles_balances_after_execution(self):
        request = json.loads((EXAMPLES / "set-code-revert.json").read_text())
        request["base_fee"] = "0x3"
        request["tx"].update(
            {
                "gas": hex(100_000),
                "maxFeePerGas": "0x8",
                "maxPriorityFeePerGas": "0x2",
                "value": "0x11",
                "input": "0x" + "01" * 600,
            }
        )
        other = "0x0000000000000000000000000000000000010003"
        for beneficiary, balance, reward in (
            (other, 775_000, 90_000),
            (request["sender"], 865_000, 865_000),
        ):
            with self.subTest(beneficiary=beneficiary):
                request["beneficiary"] = beneficiary
                report = self.check(request)
                self.assertTrue(report["admitted"])
                self.assertFalse(report["success"])
                self.assertEqual((report["spent"], report["refund"]), (55_604, 11_120))
                self.assertEqual(
                    (report["floor_gas"], report["gas_used"]), (45_000, 45_000)
                )
                self.assertEqual(int(report["sender_balance"], 0), balance)
                self.assertEqual(int(report["beneficiary_balance"], 0), reward)

        request["beneficiary"] = other
        request["accounts"][0]["code"] = "0x00"
        report = self.check(request)
        self.assertTrue(report["success"])
        self.assertEqual(report["gas_used"], 45_000)
        self.assertEqual(int(report["sender_balance"], 0), 774_983)
        self.assertEqual(int(report["beneficiary_balance"], 0), 90_000)

    def test_self_authorization_sees_sender_nonce_increment(self):
        request = json.loads((EXAMPLES / "set-code-revert.json").read_text())
        request["sender"] = request["inspect"][1]
        request["tx"]["authorizationList"] = [CLEAR]
        report = self.check(request)
        self.assertTrue(report["admitted"])
        self.assertEqual(report["accounts"], [[0, []], [2, []]])

    def test_amsterdam_dynamic_fee_commits_storage_and_both_gas_components(self):
        request = json.loads((EXAMPLES / "amsterdam-dynamic-fee.json").read_text())
        report = self.check(request)
        self.assertTrue(report["admitted"])
        self.assertEqual(report["stop"], "success")
        self.assertEqual(report["floor_gas"], 15_000)
        self.assertEqual(report["execution_gas"], 27_105)
        self.assertEqual(report["state_gas"], 97_920)
        self.assertEqual(report["gas_used"], 125_025)
        self.assertEqual(
            [(int(key, 0), int(value, 0)) for key, value in report["accounts"][1][3]],
            [(0, 1)],
        )
        self.assertEqual(int(report["sender_balance"], 0), 10**12 - 5 * 125_025)
        self.assertEqual(int(report["beneficiary_balance"], 0), 2 * 125_025)

    def test_amsterdam_legacy_price_and_chain_admission(self):
        request = json.loads((EXAMPLES / "amsterdam-dynamic-fee.json").read_text())
        request.update(kind="amsterdam_transaction", envelope="legacy")
        tx = request["tx"]
        for field in ("chainId", "maxFeePerGas", "maxPriorityFeePerGas", "accessList"):
            del tx[field]
        tx["gasPrice"] = "0x8"
        observed = self.check(request)
        self.assertTrue(observed["admitted"])
        self.assertEqual(observed["gas_used"], 125_025)
        self.assertEqual(int(observed["sender_balance"], 16), 10**12 - 8 * 125_025)
        self.assertEqual(int(observed["beneficiary_balance"], 16), 5 * 125_025)
        tx["chainId"] = "0x2"
        self.assertFalse(self.check(request)["admitted"])

    def test_amsterdam_access_list_prepays_and_warms_storage(self):
        request = json.loads((EXAMPLES / "amsterdam-dynamic-fee.json").read_text())
        request.update(kind="amsterdam_transaction", envelope="access_list")
        tx = request["tx"]
        del tx["maxFeePerGas"], tx["maxPriorityFeePerGas"]
        tx["gasPrice"] = "0x8"
        tx["accessList"] = [{"address": tx["to"], "storageKeys": ["0x" + "00" * 32]}]
        observed = self.check(request)
        self.assertTrue(observed["admitted"])
        self.assertEqual(observed["execution_gas"], 33_333)
        self.assertEqual(observed["state_gas"], 97_920)
        self.assertEqual(observed["gas_used"], 131_253)

    def test_amsterdam_mixed_block_uses_each_receipt_type(self):
        request = json.loads(
            (EXAMPLES / "amsterdam-dynamic-fee-block.json").read_text()
        )
        request["kind"] = "amsterdam_block"
        legacy, typed = request["transactions"]
        for row, envelope in ((legacy, "legacy"), (typed, "access_list")):
            row["envelope"] = envelope
            tx = row["tx"]
            del tx["maxFeePerGas"], tx["maxPriorityFeePerGas"]
            tx["gasPrice"] = "0x8"
        del legacy["tx"]["accessList"]
        typed["tx"]["accessList"] = [
            {"address": typed["tx"]["to"], "storageKeys": ["0x" + "00" * 32]}
        ]
        observed = self.check(request)
        self.assertTrue(observed["header_matches"])
        self.assertEqual([row["envelope_type"] for row in observed["receipts"]], [0, 1])
        self.assertEqual(observed["cumulative_gas"], 125_025 + 23_333)

    def test_amsterdam_blob_fee_and_versioned_hash_admission(self):
        request = json.loads((EXAMPLES / "amsterdam-dynamic-fee.json").read_text())
        request.update(
            kind="amsterdam_transaction", envelope="blob", blob_base_fee="0x2"
        )
        request["accounts"][0]["code"] = "0x5f495f5260205ff3"
        digest = "0x01" + "ab" * 31
        tx = request["tx"]
        tx.update(maxFeePerBlobGas="0x3", blobVersionedHashes=[digest])
        funded = self.check(request)
        self.assertTrue(funded["admitted"])
        self.assertEqual(funded["output"], list(bytes.fromhex(digest[2:])))
        self.assertEqual(funded["execution_gas"], 15_018)
        self.assertEqual(
            int(funded["sender_balance"], 16), 10**12 - 5 * 15_018 - 2 * 2**17
        )
        self.assertEqual(int(funded["beneficiary_balance"], 16), 2 * 15_018)

        for fee, hashes in (
            ("0x1", [digest]),
            ("0x3", ["0x02" + digest[4:]]),
            ("0x3", []),
            ("0x3", [digest] * 7),
        ):
            with self.subTest(fee=fee, count=len(hashes)):
                tx.update(maxFeePerBlobGas=fee, blobVersionedHashes=hashes)
                self.assertFalse(self.check(request)["admitted"])

    def test_amsterdam_block_accounts_for_blob_capacity(self):
        request = json.loads(
            (EXAMPLES / "amsterdam-dynamic-fee-block.json").read_text()
        )
        request["kind"] = "amsterdam_block"
        request["accounts"][0]["code"] = "0x00"
        sample = request["transactions"][0]
        digest = "0x01" + "ab" * 31
        request["transactions"] = [
            {
                "sender": sample["sender"],
                "envelope": "blob",
                "tx": {
                    **sample["tx"],
                    "nonce": hex(nonce),
                    "gas": hex(75_000),
                    "maxFeePerBlobGas": "0x1",
                    "blobVersionedHashes": [digest] * count,
                },
            }
            for nonce, count in enumerate((6, 6, 6, 3))
        ]
        request["header_blob_gas_used"] = 21 * 2**17
        request["header_gas_used"] = 60_000
        observed = self.check(request)
        self.assertTrue(observed["header_matches"])
        self.assertEqual(observed["blob_gas_used"], 21 * 2**17)
        self.assertEqual(
            [row["envelope_type"] for row in observed["receipts"]], [3] * 4
        )

        request["transactions"][-1]["tx"]["blobVersionedHashes"].append(digest)
        self.assertFalse(self.check(request)["admitted"])

    def test_amsterdam_set_code_stages_authorizations_before_message(self):
        request = json.loads((EXAMPLES / "set-code-revert.json").read_text())
        del request["fork"]
        request.update(
            kind="amsterdam_transaction", envelope="set_code", base_fee="0x1"
        )
        request["accounts"][1]["balance"] = hex(10**12)
        tx = request["tx"]
        tx.update(maxFeePerGas="0x2", maxPriorityFeePerGas="0x1")
        designator = [239, 1, 0, *int("0x10002", 16).to_bytes(20, "big")]
        for gas, outcome, installed in (
            (67_010, "revert", True),
            (67_006, "out-of-gas", True),
            (67_005, "out-of-gas", False),
        ):
            with self.subTest(gas=gas):
                tx["gas"] = hex(gas)
                observed = self.check(request)
                self.assertTrue(observed["admitted"])
                self.assertEqual(observed["stop"], outcome)
                self.assertEqual(observed["state_gas"], 35_190 if installed else 0)
                self.assertEqual(observed["accounts"][0][0], 1)
                self.assertEqual(
                    (observed["accounts"][1][0], observed["accounts"][1][2]),
                    (1, designator) if installed else (0, []),
                )
                self.assertEqual(int(observed["sender_balance"], 16), 10**12 - 2 * gas)

        del request["accounts"][-1]
        tx["gas"] = hex(250_610)
        fresh = self.check(request)
        self.assertEqual(fresh["stop"], "revert")
        self.assertEqual(fresh["state_gas"], 183_600 + 35_190)
        self.assertEqual(fresh["accounts"][1][2], designator)
        tx["authorizationList"] = []
        self.assertFalse(self.check(request)["admitted"])

    def test_amsterdam_set_code_block_commits_reverted_type4_receipt(self):
        message = json.loads((EXAMPLES / "set-code-revert.json").read_text())
        request = {
            "kind": "amsterdam_block",
            "block_gas_limit": message["block_gas_limit"],
            "base_fee": message["base_fee"],
            "accounts": message["accounts"],
            "inspect": message["inspect"],
            "header_gas_used": 35_190,
            "transactions": [
                {
                    "sender": message["sender"],
                    "envelope": "set_code",
                    "tx": {**message["tx"], "gas": hex(67_010)},
                }
            ],
        }
        observed = self.check(request)
        self.assertTrue(observed["header_matches"])
        self.assertEqual(observed["state_gas"], 35_190)
        self.assertEqual(observed["receipts"][0]["stop"], "revert")
        self.assertEqual(observed["receipts"][0]["envelope_type"], 4)
        self.assertEqual(observed["cumulative_gas"], 67_010)

    def test_amsterdam_dynamic_fee_rejects_bad_chain_nonce_and_fees(self):
        for field, value in (
            ("chainId", "0x2"),
            ("nonce", "0x1"),
            ("maxFeePerGas", "0x2"),
            ("maxPriorityFeePerGas", "0x9"),
        ):
            with self.subTest(field=field):
                request = json.loads(
                    (EXAMPLES / "amsterdam-dynamic-fee.json").read_text()
                )
                request["tx"][field] = value
                self.assertEqual(self.check(request), {"admitted": False})

    def test_amsterdam_dynamic_fee_caps_refund_and_enforces_floor(self):
        request = json.loads((EXAMPLES / "amsterdam-dynamic-fee.json").read_text())
        request["accounts"][0]["code"] = "0x60015f555f5f5500"
        request["tx"]["input"] = "0x" + "00" * 600
        report = self.check(request)
        self.assertEqual(report["stop"], "success")
        self.assertEqual(report["spent"], 29_609)
        self.assertEqual(report["refund"], 5_921)
        self.assertEqual(report["gas_used"], 53_400)
        self.assertEqual((report["execution_gas"], report["state_gas"]), (53_400, 0))
        self.assertEqual(report["accounts"][1][3], [])
        self.assertEqual(int(report["sender_balance"], 0), 10**12 - 5 * 53_400)

    def test_amsterdam_dynamic_fee_keeps_fees_but_reverts_transfer_and_storage(self):
        request = json.loads((EXAMPLES / "amsterdam-dynamic-fee.json").read_text())
        request["accounts"][0]["code"] = "0x60015f555f5ffd"
        request["tx"]["value"] = "0x11"
        report = self.check(request)
        self.assertEqual(report["stop"], "revert")
        self.assertEqual((report["gas_used"], report["state_gas"]), (33_109, 0))
        self.assertEqual(report["accounts"][0][0], 1)
        self.assertEqual(int(report["accounts"][1][1], 0), 0)
        self.assertEqual(report["accounts"][1][3], [])
        self.assertEqual(report["logs"], [])
        self.assertEqual(int(report["sender_balance"], 0), 10**12 - 5 * 33_109)

    def test_amsterdam_dynamic_fee_new_recipient_state_reservation(self):
        request = json.loads((EXAMPLES / "amsterdam-dynamic-fee.json").read_text())
        request["accounts"].pop(0)
        request["tx"].update(gas=hex(204_600), value="0x11")
        report = self.check(request)
        self.assertEqual(report["stop"], "success")
        self.assertEqual(
            (report["execution_gas"], report["state_gas"]), (21_000, 183_600)
        )
        self.assertEqual(int(report["accounts"][1][1], 0), 17)
        self.assertEqual(len(report["logs"]), 1)
        self.assertEqual(int(report["sender_balance"], 0), 10**12 - 5 * 204_600 - 17)

        request["tx"]["gas"] = hex(204_599)
        report = self.check(request)
        self.assertTrue(report["admitted"])
        self.assertEqual(report["stop"], "out-of-gas")
        self.assertEqual(report["execution_gas"], 204_599)
        self.assertEqual(report["state_gas"], 0)
        self.assertIsNone(report["accounts"][1])
        self.assertEqual(report["logs"], [])

    def test_amsterdam_dynamic_fee_delegation_resolves_warm_and_cold_targets(self):
        request = json.loads((EXAMPLES / "amsterdam-dynamic-fee.json").read_text())
        library = "0x0000000000000000000000000000000000010004"
        request["accounts"][0]["code"] = "0xef0100" + library[2:]
        request["accounts"].append(
            {"address": library, "nonce": 1, "balance": "0x0", "code": "0x60015f5500"}
        )
        for access_list, spent in (
            ([], 128_025),
            ([{"address": library, "storageKeys": []}], 129_305),
        ):
            with self.subTest(access_list=access_list):
                request["tx"]["accessList"] = access_list
                report = self.check(request)
                self.assertEqual(report["stop"], "success")
                self.assertEqual(report["spent"], spent)
                self.assertEqual(report["state_gas"], 97_920)
                self.assertEqual(int(report["accounts"][1][3][0][1], 0), 1)

    def test_amsterdam_block_separates_header_and_receipt_gas(self):
        request = json.loads(
            (EXAMPLES / "amsterdam-dynamic-fee-block.json").read_text()
        )
        report = self.check(request)
        self.assertTrue(report["admitted"])
        self.assertTrue(report["header_matches"])
        self.assertEqual(report["header_gas_used"], 97_920)
        self.assertEqual(report["execution_gas"], 44_210)
        self.assertEqual(report["state_gas"], 97_920)
        self.assertEqual(report["cumulative_gas"], 142_130)
        self.assertEqual(
            [row["cumulative_gas"] for row in report["receipts"]], [125_025, 142_130]
        )
        self.assertEqual(report["accounts"][0][0], 2)
        self.assertEqual(int(report["accounts"][0][1], 0), 10**12 - 5 * 142_130)

        request["header_gas_used"] = 142_130
        report = self.check(request)
        self.assertTrue(report["admitted"])
        self.assertFalse(report["header_matches"])

    def test_amsterdam_parent_header_validation(self):
        request = {"kind": "amsterdam_header", **amsterdam_headers()}
        parent = request["parent"]
        child = request["header"]
        observed = self.check(request)
        self.assertFalse(observed["valid"])
        self.assertEqual(observed["base_fee"], 104)
        self.assertEqual(observed["excess_blob_gas"], 5 * 2**17)
        self.assertEqual(int(observed["blob_base_fee"], 16), 1)
        child["parentHash"] = observed["parent_hash"]
        self.assertTrue(self.check(request)["valid"])
        for key, changed in (
            ("gasLimit", hex(30_000_000 + 30_000_000 // 1024)),
            ("baseFeePerGas", "0x69"),
            ("excessBlobGas", hex(2**17)),
            ("timestamp", parent["timestamp"]),
        ):
            with self.subTest(field=key):
                old = child[key]
                child[key] = changed
                self.assertFalse(self.check(request)["valid"])
                child[key] = old

    def test_amsterdam_header_binds_block_context_and_state(self):
        request = json.loads(
            (EXAMPLES / "amsterdam-dynamic-fee-block.json").read_text()
        )
        headers = amsterdam_headers()
        parent, child = headers["parent"], headers["header"]
        child["miner"] = request["beneficiary"]
        child["mixHash"] = "0x" + "00" * 30 + "1234"
        reads = [bytes([op]) for op in (0x43, 0x42, 0x41, 0x44, 0x45, 0x48, 0x4A, 0x4B)]
        reads += [
            push(int(parent["number"], 16) - distance) + b"\x40"
            for distance in (0, 1, 2)
        ]
        code = (
            b"".join(
                read + push(index * 32) + b"\x52" for index, read in enumerate(reads)
            )
            + push(len(reads) * 32)
            + b"\x5f\xf3"
        )
        request["accounts"][0]["code"] = "0x" + code.hex()
        request["transactions"] = request["transactions"][:1]
        request["transactions"][0]["tx"]["maxFeePerGas"] = "0x70"
        initial = self.check(
            {**request, "header_gas_used": 0, "transactions": []}, timeout=200
        )
        parent["stateRoot"] = initial["state_root"]
        child["parentHash"] = self.check(
            {"kind": "amsterdam_header", **headers}, timeout=200
        )["parent_hash"]
        headers["recent_hashes"] = {"17": f"0x{0xCAFE:064x}"}
        for key in ("block_gas_limit", "header_gas_used", "base_fee", "beneficiary"):
            request.pop(key)
        request["headers"] = headers
        observed = self.check(request, timeout=200)
        self.assertTrue(observed["admitted"])
        self.assertFalse(observed["header_matches"])
        data = bytes(observed["receipts"][0]["output"])
        self.assertEqual(
            [int.from_bytes(data[i : i + 32], "big") for i in range(0, len(data), 32)],
            [
                19,
                101,
                0x10003,
                0x1234,
                30_000_000,
                104,
                1,
                25,
                int(child["parentHash"], 16),
                0xCAFE,
                0,
            ],
        )
        child.update(
            gasUsed=hex(observed["header_gas_used"]),
            stateRoot=observed["state_root"],
            receiptsRoot=observed["receipts_root"],
            logsBloom=observed["logs_bloom"],
            withdrawalsRoot=observed["withdrawals_root"],
        )
        self.assertTrue(self.check(request, timeout=200)["header_matches"])
        request["accounts"][0]["balance"] = "0x1"
        self.assertEqual(self.check(request, timeout=200), {"admitted": False})
        request["accounts"][0]["balance"] = "0x0"
        headers["recent_hashes"]["18"] = child["parentHash"]
        self.assertEqual(self.check(request, timeout=200), {"admitted": False})

    def test_amsterdam_block_checks_both_inclusion_limits(self):
        request = json.loads(
            (EXAMPLES / "amsterdam-dynamic-fee-block.json").read_text()
        )
        request["transactions"][0]["tx"]["gas"] = hex(130_000)
        request["block_gas_limit"] = 217_920
        self.assertTrue(self.check(request)["admitted"])
        # Transaction two has room in execution but is short one unit of state gas.
        request["block_gas_limit"] -= 1
        self.assertFalse(self.check(request)["admitted"])

        request["accounts"][0]["storage"] = [["0x0", "0x1"]]
        # A cold no-op SSTORE uses 17,105 execution gas and zero state gas.
        request["block_gas_limit"] = 137_105
        request["header_gas_used"] = 34_210
        self.assertTrue(self.check(request)["header_matches"])
        request["block_gas_limit"] -= 1
        self.assertFalse(self.check(request)["admitted"])

    def test_amsterdam_signed_block_binds_recovered_senders_and_transaction_trie(self):
        request = json.loads((EXAMPLES / "amsterdam-wire-block.json").read_text())
        header = request["headers"]["header"]
        observed = self.check(request, timeout=200)
        self.assertTrue(observed["admitted"])
        self.assertTrue(observed["header_matches"])
        self.assertEqual(observed["transactions_root"], header["transactionsRoot"])
        self.assertEqual(observed["header_gas_used"], 91_119)
        self.assertEqual(observed["accounts"][0][0], 5)
        self.assertEqual(
            [row["envelope_type"] for row in observed["receipts"]], list(range(5))
        )
        for receipt in observed["receipts"]:
            self.assertEqual(
                bytes(receipt["output"]).hex(), "00" * 12 + request["inspect"][0][2:]
            )

        header["transactionsRoot"] = f"0x{int(header['transactionsRoot'], 16) ^ 1:064x}"
        mutated = self.check(request, timeout=200)
        self.assertTrue(mutated["admitted"])
        self.assertFalse(mutated["header_matches"])

    def test_amsterdam_signed_block_rejects_high_s(self):
        request = json.loads((EXAMPLES / "amsterdam-wire-block.json").read_text())
        wire = bytes.fromhex(request["wire_transactions"][0][2:])
        self.assertEqual(wire[-33], 0xA0)
        high_s = CURVE_ORDER - int.from_bytes(wire[-32:], "big")
        request["wire_transactions"] = [
            "0x" + (wire[:-32] + high_s.to_bytes(32, "big")).hex()
        ]
        observation = self.check(request)
        self.assertFalse(observation["admitted"])
        self.assertIsNone(observation["wire_fields"][0]["sender"])

    def test_amsterdam_system_calls_check_requests_and_post_state(self):
        request = json.loads((EXAMPLES / "amsterdam-system-block.json").read_text())
        header = request["headers"]["header"]
        observed = self.check(request, timeout=400)
        self.assertTrue(observed["admitted"])
        self.assertTrue(observed["header_matches"])
        self.assertEqual(observed["requests_hash"], header["requestsHash"])
        self.assertEqual(observed["header_gas_used"], 51_864)
        self.assertEqual(len(observed["receipts"]), 1)
        self.assertEqual(observed["accounts"][0][3], [["0x0", "0x4321"]])
        self.assertEqual(observed["accounts"][1][3], [["0x0", header["parentHash"]]])
        self.assertEqual(int(observed["accounts"][2][1], 16), 2 * 10**9)
        self.assertEqual(observed["accounts"][2][3], [["0x1", "0x3"]])

        header["requestsHash"] = f"0x{int(header['requestsHash'], 16) ^ 1:064x}"
        mutated = self.check(request, timeout=400)
        self.assertTrue(mutated["admitted"])
        self.assertFalse(mutated["header_matches"])

    def test_amsterdam_system_calls_reject_a_malformed_deposit_event(self):
        request = json.loads((EXAMPLES / "amsterdam-system-block.json").read_text())
        message = request["transactions"][0]["tx"]
        payload = bytes.fromhex(message["input"][2:])
        self.assertEqual(int.from_bytes(payload[:32], "big"), 160)
        message["input"] = "0x" + (bytes(32) + payload[32:]).hex()
        self.assertEqual(self.check(request, timeout=100), {"admitted": False})

    def test_amsterdam_full_block_commits_accesses_through_frame_rollback(self):
        request = json.loads(
            (EXAMPLES / "amsterdam-access-list-block.json").read_text()
        )
        header = request["headers"]["header"]
        report = self.check(request, timeout=360)
        self.assertTrue(report["admitted"])
        self.assertTrue(report["header_matches"])
        self.assertEqual(report["transactions_root"], header["transactionsRoot"])
        self.assertEqual(report["requests_hash"], header["requestsHash"])
        self.assertEqual(
            report["block_access_list_hash"], header["blockAccessListHash"]
        )
        self.assertEqual(report["block_access_list_items"], 17)
        access = {row["address"]: row for row in report["block_access_list"]}
        restored = access[f"0x{0x10009:040x}"]
        self.assertEqual(restored["storageReads"], ["0x0", "0x1"])
        self.assertEqual(restored["storageChanges"], [])
        self.assertIn(f"0x{0x1000A:040x}", access)
        self.assertNotIn(f"0x{0x1000B:040x}", access)

        header["blockAccessListHash"] = (
            f"0x{int(header['blockAccessListHash'], 16) ^ 1:064x}"
        )
        mutated = self.check(request, timeout=360)
        self.assertTrue(mutated["admitted"])
        self.assertFalse(mutated["header_matches"])

    def test_amsterdam_block_access_list_has_a_separate_capacity_bound(self):
        request = json.loads((EXAMPLES / "amsterdam-system-block.json").read_text())
        request["transactions"] = []
        request["withdrawals"] = []
        headers = request["headers"]
        parent, child = headers["parent"], headers["header"]
        parent.update(gasLimit=hex(5000), gasUsed="0x0")
        child.update(gasLimit=hex(5000), gasUsed="0x0", baseFeePerGas=hex(88))
        child["parentHash"] = self.check({"kind": "amsterdam_header", **headers})[
            "parent_hash"
        ]
        self.assertTrue(self.check(request, timeout=120)["admitted"])
        request["check_access_list"] = True
        self.assertEqual(self.check(request, timeout=120), {"admitted": False})

    def test_amsterdam_creation_reserves_and_deposits_at_exact_budget(self):
        request = json.loads((EXAMPLES / "amsterdam-dynamic-fee.json").read_text())
        request["inspect"].append(CREATED)
        request["tx"].update(
            {
                "to": None,
                "input": DEPLOY_STOP,
                "gas": hex(209_265),
                "value": "0x11",
            }
        )
        funded = self.check(request)
        self.assertEqual(funded["created_address"], CREATED)
        self.assertEqual(funded["state_gas"], 183_600 + 1530)
        self.assertEqual(funded["gas_used"], 209_265)
        self.assertEqual(funded["output"], [0])
        nonce, balance, code, slots = funded["accounts"][-1]
        self.assertEqual((nonce, int(balance, 0), code, slots), (1, 17, [0], []))
        self.assertEqual(len(funded["logs"]), 1)

        request["tx"]["gas"] = hex(209_264)
        short = self.check(request)
        self.assertEqual(short["stop"], "out-of-gas")
        self.assertIsNone(short["created_address"])
        self.assertIsNone(short["accounts"][-1])
        self.assertEqual(short["state_gas"], 0)
        self.assertEqual(short["accounts"][0][0], 1)
        self.assertEqual(int(short["sender_balance"], 0), 10**12 - 5 * 209_264)

        request["tx"]["gas"] = hex(400_000)
        request["tx"]["input"] = "0x60015f555f5ffd"
        reverted = self.check(request)
        self.assertEqual(reverted["stop"], "revert")
        self.assertIsNone(reverted["accounts"][-1])
        self.assertEqual(reverted["state_gas"], 0)
        self.assertEqual(reverted["logs"], [])
        self.assertEqual(reverted["accounts"][0][0], 1)

    def test_amsterdam_block_calls_a_contract_created_in_the_same_block(self):
        request = json.loads(
            (EXAMPLES / "amsterdam-dynamic-fee-block.json").read_text()
        )
        request["transactions"][0]["tx"].update(
            {"to": None, "gas": hex(209_265), "input": DEPLOY_STOP}
        )
        request["transactions"][1]["tx"]["to"] = CREATED
        request["inspect"].append(CREATED)
        request["header_gas_used"] = 185_130
        report = self.check(request)
        self.assertTrue(report["header_matches"])
        self.assertEqual(report["state_gas"], 185_130)
        self.assertEqual(report["cumulative_gas"], 209_265 + 15_000)
        self.assertEqual(
            [(row["stop"], row["created_address"]) for row in report["receipts"]],
            [("success", CREATED), ("success", None)],
        )
        self.assertEqual(report["accounts"][-1], [1, "0x0", [0], []])

    def test_amsterdam_header_binds_state_receipts_and_bloom(self):
        request = json.loads(
            (EXAMPLES / "amsterdam-dynamic-fee-block.json").read_text()
        )
        request["transactions"][0]["tx"]["value"] = "0x11"
        observed = self.check(request, timeout=200)
        self.assertTrue(observed["header_matches"])
        self.assertNotEqual(int(observed["logs_bloom"], 16), 0)
        fields = ("state_root", "receipts_root", "logs_bloom")
        request.update({"header_" + field: observed[field] for field in fields})
        self.assertTrue(self.check(request, timeout=200)["header_matches"])
        for field in fields:
            with self.subTest(field=field):
                key = "header_" + field
                bits = len(observed[field]) - 2
                request[key] = "0x" + format(int(observed[field], 16) ^ 1, f"0{bits}x")
                result = self.check(request, timeout=200)
                self.assertTrue(result["admitted"])
                self.assertFalse(result["header_matches"])
                self.assertEqual(result[field], observed[field])
                request[key] = observed[field]

    def test_amsterdam_withdrawals_credit_post_state_and_commit_order(self):
        request = json.loads(
            (EXAMPLES / "amsterdam-dynamic-fee-block.json").read_text()
        )
        request["transactions"] = []
        request["header_gas_used"] = 0
        new = "0x0000000000000000000000000000000000010004"
        request["inspect"].append(new)
        request["withdrawals"] = [
            {
                "index": hex(index),
                "validatorIndex": hex(index + 100),
                "address": address,
                "amount": hex(amount),
            }
            for index, (address, amount) in enumerate(
                [(request["inspect"][1], 1), (new, 2), (new, 3)], start=4
            )
        ]
        result = self.check(request)
        self.assertTrue(result["header_matches"])
        self.assertEqual(result["header_gas_used"], 0)
        self.assertEqual(result["receipts"], [])
        self.assertEqual(int(result["accounts"][1][1], 16), 10**9)
        self.assertEqual(int(result["accounts"][-1][1], 16), 5 * 10**9)
        request["header_withdrawals_root"] = result["withdrawals_root"]
        request["header_state_root"] = result["state_root"]
        self.assertTrue(self.check(request)["header_matches"])
        request["withdrawals"].reverse()
        for index, withdrawal in enumerate(request["withdrawals"], start=4):
            withdrawal["index"] = hex(index)
        reordered = self.check(request)
        self.assertFalse(reordered["header_matches"])
        self.assertEqual(reordered["state_root"], result["state_root"])
        self.assertNotEqual(reordered["withdrawals_root"], result["withdrawals_root"])

    def test_amsterdam_withdrawals_commit_zero_amounts_and_index_gaps(self):
        request = json.loads(
            (EXAMPLES / "amsterdam-dynamic-fee-block.json").read_text()
        )
        request.update(transactions=[], header_gas_used=0)
        absent = "0x0000000000000000000000000000000000010004"
        request["inspect"].append(absent)
        request["withdrawals"] = [
            {
                "index": "0x4",
                "validatorIndex": "0x1",
                "address": request["inspect"][1],
                "amount": "0x1",
            }
        ]
        baseline = self.check(request)
        request["withdrawals"].append(
            {
                "index": "0x9",
                "validatorIndex": "0x2",
                "address": absent,
                "amount": "0x0",
            }
        )
        zero = self.check(request)
        self.assertTrue(zero["admitted"])
        self.assertIsNone(zero["accounts"][-1])
        self.assertEqual(zero["state_root"], baseline["state_root"])
        self.assertNotEqual(zero["withdrawals_root"], baseline["withdrawals_root"])

        request["withdrawals"][-1]["amount"] = "0x2"
        credited = self.check(request)
        self.assertTrue(credited["admitted"])
        self.assertEqual(int(credited["accounts"][-1][1], 16), 2 * 10**9)
        self.assertNotEqual(credited["withdrawals_root"], zero["withdrawals_root"])

    def test_amsterdam_withdrawals_cannot_fund_earlier_admission(self):
        request = json.loads(
            (EXAMPLES / "amsterdam-dynamic-fee-block.json").read_text()
        )
        request["accounts"][1]["balance"] = "0x0"
        request["withdrawals"] = [
            {
                "index": "0x1",
                "validatorIndex": "0x2",
                "address": request["transactions"][0]["sender"],
                "amount": "0x100",
            }
        ]
        self.assertFalse(self.check(request)["admitted"])

    def test_amsterdam_block_keeps_fees_and_nonce_after_message_revert(self):
        request = json.loads(
            (EXAMPLES / "amsterdam-dynamic-fee-block.json").read_text()
        )
        request["accounts"][0]["code"] = "0x60015f555f5ffd"
        request["transactions"][0]["tx"]["value"] = "0x11"
        request["transactions"][1]["tx"]["to"] = (
            "0x0000000000000000000000000000000000010004"
        )
        request["header_gas_used"] = 48_109
        report = self.check(request)
        self.assertTrue(report["header_matches"])
        self.assertEqual(
            [row["stop"] for row in report["receipts"]], ["revert", "success"]
        )
        self.assertEqual([row["logs"] for row in report["receipts"]], [[], []])
        self.assertEqual(report["state_gas"], 0)
        self.assertEqual(report["accounts"][0][0], 2)
        self.assertEqual(int(report["accounts"][0][1], 0), 10**12 - 5 * 48_109)
        self.assertEqual(int(report["accounts"][1][1], 0), 0)
        self.assertEqual(report["accounts"][1][3], [])

    def test_amsterdam_dynamic_fee_precompile_uses_only_execution_gas(self):
        request = json.loads((EXAMPLES / "amsterdam-dynamic-fee.json").read_text())
        request["tx"].update(
            to="0x0000000000000000000000000000000000000004",
            gas=hex(15_192),
            input="0x010203",
        )
        report = self.check(request)
        self.assertEqual(report["output"], [1, 2, 3])
        self.assertEqual((report["spent"], report["gas_used"]), (15_066, 15_192))
        self.assertEqual(report["state_gas"], 0)

        request["tx"].update(input="0x", gas=hex(15_015))
        self.assertEqual(self.check(request)["stop"], "success")
        request["tx"]["gas"] = hex(15_014)
        report = self.check(request)
        self.assertTrue(report["admitted"])
        self.assertEqual(report["stop"], "out-of-gas")
        self.assertEqual(report["state_gas"], 0)

    def test_amsterdam_precompile_dispatch_uses_the_original_callee(self):
        target = 65538
        designator = bytes.fromhex("ef0100") + target.to_bytes(20, "big")
        delegate = account(target, bytes.fromhex("60995f5260205ff3"))
        precompile = account(4, designator)

        request = json.loads((EXAMPLES / "amsterdam-dynamic-fee.json").read_text())
        request["tx"].update(to="0x" + (4).to_bytes(20, "big").hex(), input="0x010203")
        precompile_address = request["tx"]["to"]
        request["accounts"].extend(
            [
                {**precompile, "address": precompile_address},
                {**delegate, "address": "0x" + target.to_bytes(20, "big").hex()},
            ]
        )
        self.assertEqual(self.check(request)["output"], [1, 2, 3])

        program = bytes.fromhex("60075f52")
        program += b"".join(map(push, [32, 32, 32, 0, 4, 18]))
        program += bytes.fromhex("fa5f5260405ff3")
        result = self.check_amsterdam_frame(
            program, gas=6000, reservoir=100_000, accounts=[precompile, delegate]
        )
        self.assertEqual(result[0], "success")
        self.assertEqual(
            bytes(result[1]), (1).to_bytes(32, "big") + (7).to_bytes(32, "big")
        )

    def test_amsterdam_state_gas_spills_after_reservoir(self):
        request = json.loads((EXAMPLES / "amsterdam-reservoir.json").read_text())
        self.assertEqual(
            self.check(request),
            [
                [16756216, 150, 0, 0],
                [16756216, 50, 100, 0],
                [16756213, 50, 100, 0],
                [16756209, 0, 154, 4],
                [16756204, 0, 154, 4],
                [16756208, 150, 0, 0],
            ],
        )
        request["charges"] = [{"execution": 16756217}]
        self.assertEqual(self.check(request), [[16756216, 150, 0, 0], None])
        request["charges"] = [{"state": 16756367}]
        self.assertEqual(self.check(request), [[16756216, 150, 0, 0], None])

    def test_amsterdam_split_gas_world_checks_and_replays_compiled_pairs(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            before = directory / "before.evmir"
            after = directory / "after.evmir"
            fixture = directory / "world.json"
            report = directory / "report.json"
            program = "@module Storage\nbb0:\n  push 1\n  push 0\n  sstore\n  stop\n"
            before.write_text(program)
            fixture.write_text('{"version":1,"gas":20000,"reservoir":100000}')
            for word, expected in ((1, 0), (2, 1)):
                with self.subTest(word=word):
                    after.write_text(program.replace("push 1", f"push {word}"))
                    process = subprocess.run(
                        [
                            CLI,
                            "evmir",
                            before,
                            after,
                            "--solar",
                            SOLAR,
                            "--evm-version=amsterdam",
                            "--gas=exact",
                            "--world",
                            fixture,
                            "--report",
                            report,
                        ],
                        text=True,
                        capture_output=True,
                        timeout=90,
                        check=False,
                    )
                    self.assertEqual(
                        process.returncode, expected, process.stdout + process.stderr
                    )
                    record = json.loads(report.read_text())
                    self.assertEqual(record["world"]["native_samples"], 1)
                    if expected == 1:
                        witness = record["witness"]
                        self.assertEqual(
                            witness["observations"], witness["native_observations"]
                        )
                        self.assertNotEqual(*witness["observations"])

    def test_amsterdam_refills_spill_before_reservoir(self):
        request = json.loads((EXAMPLES / "amsterdam-reservoir.json").read_text())
        request["charges"] = [
            {"state": 154},
            {"refill": 2},
            {"refill": 7},
            {"refill": 155},
            {"execution": 3},
            {"rollback": None},
        ]
        self.assertEqual(
            self.check(request),
            [
                [16756216, 150, 0, 0],
                [16756212, 0, 154, 4],
                [16756214, 0, 152, 2],
                [16756216, 5, 145, 0],
                [16756216, 160, -10, 0],
                [16756213, 160, -10, 0],
                [16756213, 150, 0, 0],
            ],
        )

    def test_amsterdam_child_success_merges_negative_ledger_after_grandchild_revert(
        self,
    ):
        request = json.loads((EXAMPLES / "amsterdam-nested-reservoir.json").read_text())
        self.assertEqual(
            self.check(request),
            [
                [16756216, 150, 0, 0, 0, 0],
                [16756212, 0, 154, 4, 0, 0],
                [16756212, 0, 154, 4, 19, 0],
                [100, 0, 0, 0, 0, 1],
                [100, 6, -6, 0, 0, 1],
                [100, 6, -6, 0, -3, 1],
                [30, 0, 0, 0, 0, 2],
                [27, 0, 0, 0, 0, 2],
                [18, 0, 9, 9, 0, 2],
                [18, 0, 9, 9, 7, 2],
                [97, 6, -6, 0, -3, 1],
                [16756213, 2, 148, 0, 16, 0],
                [16756213, 150, 0, 0, 16, 0],
            ],
        )

    def test_amsterdam_sibling_refill_partially_repays_parent_spill(self):
        request = json.loads((EXAMPLES / "amsterdam-nested-reservoir.json").read_text())
        request["actions"] = [
            {"enter": {"forward": 200, "stipend": 0, "reserved": 0}},
            {"state": 154},
            {"finish": "success"},
            {"enter": {"forward": 100, "stipend": 0, "reserved": 0}},
            {"refill": 2},
            {"finish": "success"},
            {"rollback": None},
        ]
        self.assertEqual(
            self.check(request),
            [
                [16756216, 150, 0, 0, 0, 0],
                [200, 150, 0, 0, 0, 1],
                [196, 0, 154, 4, 0, 1],
                [16756212, 0, 154, 4, 0, 0],
                [100, 0, 0, 0, 0, 1],
                [100, 2, -2, 0, 0, 1],
                [16756214, 0, 152, 2, 0, 0],
                [16756216, 150, 0, 0, 0, 0],
            ],
        )

    def test_amsterdam_child_halt_consumes_forwarded_gas_and_releases_reservation(self):
        request = json.loads((EXAMPLES / "amsterdam-nested-reservoir.json").read_text())
        request["actions"] = [
            {"enter": {"forward": 30, "stipend": 0, "reserved": 154}},
            {"refill": 10},
            {"refund": 5},
            {"finish": "halt"},
            {"finish": "revert"},
        ]
        self.assertEqual(
            self.check(request),
            [
                [16756216, 150, 0, 0, 0, 0],
                [30, 0, 0, 0, 0, 1],
                [30, 10, -10, 0, 0, 1],
                [30, 10, -10, 0, 5, 1],
                [16756186, 150, 0, 0, 0, 0],
                None,
            ],
        )

    def test_amsterdam_storage_refills_reservoir_and_spill(self):
        request = json.loads((EXAMPLES / "amsterdam-storage-refill.json").read_text())
        for gas, reservoir in ((20000, 100000), (120000, 0)):
            with self.subTest(gas=gas, reservoir=reservoir):
                request["world"]["gas"] = gas
                request["reservoir"] = reservoir
                report = self.check(request)
                self.assertEqual(report[:4], ["success", [0] * 32, gas - 12324, 10000])
                self.assertEqual(report[-1], [gas - 12324, reservoir, 0, 0])
                contract = next(
                    account for account in report[4] if account[0] == "65536"
                )
                self.assertEqual(contract[4], [])

    def test_amsterdam_revert_returns_spill_and_restores_storage(self):
        request = json.loads((EXAMPLES / "amsterdam-storage-refill.json").read_text())
        request.update(runtime="0x60015f555f5ffd", reservoir=0)
        request["world"]["gas"] = 120000
        report = self.check(request)
        self.assertEqual(report[:4], ["revert", [], 107891, 0])
        self.assertEqual(report[-1], [107891, 0, 0, 0])
        contract = next(account for account in report[4] if account[0] == "65536")
        self.assertEqual(contract[4], [])

    def test_amsterdam_storage_sentry_uses_execution_gas(self):
        request = json.loads((EXAMPLES / "amsterdam-storage-refill.json").read_text())
        request["runtime"] = "0x5f5f5500"
        request["world"]["gas"] = 2304
        report = self.check(request)
        self.assertEqual(report[:4], ["out-of-gas", [], 0, 0])
        self.assertEqual(report[-1], [0, 100000, 0, 0])

    def test_amsterdam_clearing_uses_warm_and_cold_execution_prices(self):
        request = json.loads((EXAMPLES / "amsterdam-storage-refill.json").read_text())
        request["runtime"] = "0x5f5f5500"
        request["world"]["gas"] = 15000
        request["world"]["accounts"] = [
            {"address": 65536, "nonce": 1, "storage": {"0": "7"}}
        ]
        for warm, cost in ((False, 12100), (True, 10100)):
            with self.subTest(warm=warm):
                request["world"]["warm_slots"] = [[65536, 0]] if warm else []
                report = self.check(request)
                self.assertEqual(report[:4], ["success", [], 15000 - 4 - cost, 11616])
                self.assertEqual(report[-1], [15000 - 4 - cost, 100000, 0, 0])
                self.assertEqual(report[4][0][4], [])

    def check_amsterdam_frame(self, code, *, gas, reservoir=0, accounts=(), warm=()):
        return self.check(
            {
                "kind": "amsterdam_storage",
                "runtime": "0x" + code.hex(),
                "reservoir": reservoir,
                "world": {
                    "version": 1,
                    "address": 65536,
                    "gas": gas,
                    "accounts": list(accounts),
                    "warm_addresses": list(warm),
                },
            }
        )

    def test_amsterdam_extended_stack_operations_use_execution_gas(self):
        publish = bytes.fromhex("5f5260205ff3")
        for opcode, immediate, depth, trailing in (
            (0xE6, 0x80, 17, b""),
            (0xE7, 0x80, 18, b""),
            (0xE8, 0x8E, 3, b"\x50"),
        ):
            with self.subTest(opcode=opcode):
                stack = b"".join(push(value) for value in range(1, depth + 1))
                code = stack + bytes([opcode, immediate]) + trailing + publish
                threshold = depth * 3 + 3 + 2 * len(trailing) + 13
                result = self.check_amsterdam_frame(code, gas=threshold, reservoir=91)
                self.assertEqual(result[:4], ["success", [0] * 31 + [1], 0, 0])
                self.assertEqual(result[-1], [0, 91, 0, 0])
                short = self.check_amsterdam_frame(
                    stack + bytes([opcode, immediate]),
                    gas=depth * 3 + 2,
                    reservoir=91,
                )
                self.assertEqual(short[:4], ["out-of-gas", [], 0, 0])
                self.assertEqual(short[-1], [0, 91, 0, 0])

    def test_amsterdam_extended_stack_failures_and_jump_boundaries(self):
        for code in ("e65b", "e780", "5fe88e", "600556e6605b00"):
            with self.subTest(code=code):
                result = self.check_amsterdam_frame(bytes.fromhex(code), gas=100)
                self.assertEqual(result[:4], ["exception", [], 0, 0])
        actual_destination = self.check_amsterdam_frame(
            bytes.fromhex("600456e65b00"), gas=12
        )
        self.assertEqual(actual_destination[:4], ["success", [], 0, 0])

    def test_amsterdam_account_access_tariffs_and_copy(self):
        address = 65537
        # BALANCE, EXTCODESIZE and EXTCODEHASH read the authority's own bytes.
        designator = bytes.fromhex("ef0100") + (65538).to_bytes(20, "big")
        target = account(address, designator, balance=7)
        for opcode, execution, data in (
            (0x31, 3016, (7).to_bytes(32, "big")),
            (0x3B, 3116, (23).to_bytes(32, "big")),
            (0x3F, 3016, None),
            (0x3C, 3122, designator[1:] + bytes(10)),
        ):
            for warm in (False, True):
                with self.subTest(opcode=opcode, warm=warm):
                    if opcode == 0x3C:
                        program = (
                            push(32)
                            + push(1)
                            + push(0)
                            + push(address)
                            + bytes([opcode])
                        )
                    else:
                        program = (
                            push(address) + bytes([opcode]) + bytes.fromhex("5f52")
                        )
                    program += bytes.fromhex("60205ff3")
                    result = self.check_amsterdam_frame(
                        program,
                        gas=5000,
                        reservoir=400_000,
                        accounts=[target],
                        warm=[address] if warm else [],
                    )
                    self.assertEqual(result[0], "success")
                    self.assertEqual(
                        result[-1], [5000 - execution + 2900 * warm, 400_000, 0, 0]
                    )
                    if data is not None:
                        self.assertEqual(bytes(result[1]), data)
        result = self.check_amsterdam_frame(
            push(address) + bytes.fromhex("3100"),
            gas=3002,
            reservoir=400_000,
            accounts=[target],
        )
        self.assertEqual((result[0], result[-1]), ("out-of-gas", [0, 400_000, 0, 0]))

    def test_amsterdam_call_family_caps_only_execution(self):
        address = 65537
        child = account(address, bytes.fromhex("5a5f5260205ff3"))
        for opcode in (0xF1, 0xF2, 0xF4, 0xFA):
            with self.subTest(opcode=opcode):
                before = call(opcode, address, output=32)
                program = before + bytes.fromhex("5060205ff3")
                result = self.check_amsterdam_frame(
                    program, gas=12_000, reservoir=200_000, accounts=[child]
                )
                # Three nonzero pushes, the zero operands, a cold access and one memory word.
                setup = 9 + 2 * (4 if opcode in (0xF1, 0xF2) else 3)
                paid = 12_000 - setup - 3000 - 3
                forwarded = paid - paid // 64
                self.assertEqual(result[0], "success")
                self.assertEqual(int.from_bytes(bytes(result[1]), "big"), forwarded - 2)
                self.assertEqual(result[-1][1:], [200_000, 0, 0])

    def test_amsterdam_nested_precompile_obeys_its_execution_budget(self):
        for requested, success in ((18, True), (17, False)):
            with self.subTest(requested=requested):
                # Pass one memory word to identity and store the success bit
                # before its output. One gas below the tariff leaves zeros.
                program = bytes.fromhex("60075f52")
                program += b"".join(map(push, [32, 32, 32, 0, 4, requested]))
                program += bytes.fromhex("fa5f5260405ff3")
                result = self.check_amsterdam_frame(
                    program, gas=2000, reservoir=100_000
                )
                self.assertEqual(result[0], "success")
                self.assertEqual(
                    bytes(result[1]),
                    int(success).to_bytes(32, "big")
                    + (7 if success else 0).to_bytes(32, "big"),
                )
                self.assertEqual(result[-1][1:], [100_000, 0, 0])

    def test_amsterdam_value_call_reserves_and_refunds_a_new_account(self):
        destination = 65537
        program = call(0xF1, destination, requested=0, value=1) + bytes.fromhex(
            "5f5260205ff3"
        )
        for funded in (True, False):
            with self.subTest(funded=funded):
                result = self.check_amsterdam_frame(
                    program,
                    gas=16_000,
                    reservoir=183_600,
                    accounts=[account(65536, balance=int(funded))],
                )
                self.assertEqual(result[0], "success")
                self.assertEqual(result[1][-1], int(funded))
                self.assertEqual(
                    result[-1][1:], [0, 183_600, 0] if funded else [183_600, 0, 0]
                )
                self.assertEqual(len(result[5]), int(funded))

        # The charge can spill exactly the 1,684 execution gas left after the
        # instruction's setup and cold value-call charge. One gas below fails.
        for reservoir, stop in ((181_916, "success"), (181_915, "out-of-gas")):
            with self.subTest(reservoir=reservoir):
                result = self.check_amsterdam_frame(
                    program,
                    gas=16_000,
                    reservoir=reservoir,
                    accounts=[account(65536, balance=1)],
                )
                self.assertEqual(result[0], stop)
                self.assertEqual(
                    result[-1][1:],
                    [0, 183_600, 1684] if stop == "success" else [reservoir, 0, 0],
                )

    def test_amsterdam_nested_delegate_rollback_and_negative_ledger(self):
        # The parent owns slot zero. The child restores it to its original
        # zero and the grandchild creates slot one before reverting.
        grandchild = account(65538, bytes.fromhex("60026001555f5ffd"))
        child_code = bytes.fromhex("5f5f55") + call(0xF4, 65538) + bytes.fromhex("50")
        program = (
            bytes.fromhex("60015f55")
            + call(0xF4, 65537)
            + bytes.fromhex("5f5260205ff3")
        )
        for tail, successful in (("00", True), ("5f5ffd", False), ("fe", False)):
            with self.subTest(tail=tail):
                result = self.check_amsterdam_frame(
                    program,
                    gas=190_000,
                    reservoir=50_000,
                    accounts=[
                        account(65537, child_code + bytes.fromhex(tail)),
                        grandchild,
                    ],
                )
                self.assertEqual(result[0], "success")
                self.assertEqual(result[1][-1], int(successful))
                self.assertEqual(result[3], 10_000 if successful else 0)
                self.assertEqual(
                    result[-1][1:],
                    [50_000, 0, 0] if successful else [0, 97_920, 47_920],
                )
                owner = next(row for row in result[4] if int(row[0]) == 65536)
                self.assertEqual(owner[4], [] if successful else [["0", "1"]])

    def test_amsterdam_create_and_create2_charge_account_and_code_state_gas(self):
        for opcode in (0xF0, 0xF5):
            for init, success in (("5f5f5360015ff3", True), ("5f5ffd", False)):
                with self.subTest(opcode=opcode, success=success):
                    initcode = bytes.fromhex(init)
                    args = [1] if opcode == 0xF5 else []
                    program = (
                        push(int.from_bytes(initcode, "big"))
                        + bytes.fromhex("5f52")
                        + b"".join(
                            map(push, [*args, len(initcode), 32 - len(initcode), 0])
                        )
                        + bytes([opcode])
                        + bytes.fromhex("5f5260205ff3")
                    )
                    result = self.check_amsterdam_frame(
                        program, gas=40_000, reservoir=185_130
                    )
                    self.assertEqual(result[0], "success")
                    target = int.from_bytes(bytes(result[1]), "big")
                    self.assertEqual(target != 0, success)
                    self.assertEqual(
                        result[-1][1:], [0, 185_130, 0] if success else [185_130, 0, 0]
                    )
                    creator = next(row for row in result[4] if int(row[0]) == 65536)
                    self.assertEqual(creator[1], "2")
                    if success:
                        deployed = next(
                            row for row in result[4] if int(row[0]) == target
                        )
                        self.assertEqual(deployed[3], [0])

    def test_amsterdam_create_deposit_halt_refunds_account_reservation(self):
        # The constructor returns one byte. Its execution balance cannot
        # cover the deposit without a reservoir after the upfront charge.
        program = bytes.fromhex("665f5f5360015ff35f52600760195ff05f5260205ff3")
        result = self.check_amsterdam_frame(program, gas=13_200, reservoir=183_600)
        self.assertEqual(result[:2], ["success", [0] * 32])
        self.assertEqual(result[-1][1:], [183_600, 0, 0])
        self.assertEqual(
            [(int(row[0]), int(row[1])) for row in result[4]], [(65536, 2)]
        )

    def test_amsterdam_call_creation_refills_and_rolls_back(self):
        # CREATE2 initcode stores and clears a word before depositing one byte.
        initcode = bytes.fromhex("60015f555f5f555f5f5360015ff3")
        create = (
            push(int.from_bytes(initcode, "big"))
            + bytes.fromhex("5f52")
            + b"".join(map(push, [1, len(initcode), 32 - len(initcode), 0]))
            + b"\xf5"
        )
        caller = call(0xF1, 65537, output=32) + bytes.fromhex("60205260405ff3")
        cold = self.check_amsterdam_frame(
            caller,
            gas=160_000,
            reservoir=200_000,
            accounts=[account(65537, create + bytes.fromhex("5f5260205ff3"))],
        )
        warm = self.check_amsterdam_frame(
            caller,
            gas=160_000,
            reservoir=200_000,
            accounts=[account(65537, create + bytes.fromhex("5f5260205ff3"))],
            warm=[65537],
        )
        self.assertEqual(cold[0], "success")
        target = int.from_bytes(bytes(cold[1][:32]), "big")
        self.assertNotEqual(target, 0)
        self.assertEqual(cold[1][32:], [0] * 31 + [1])
        self.assertEqual(warm[1], cold[1])
        self.assertEqual(warm[2] - cold[2], 2900)
        self.assertEqual(cold[-1][1:], [14_870, 185_130, 0])
        self.assertEqual(warm[-1][1:], cold[-1][1:])
        deployed = next(row for row in cold[4] if int(row[0]) == target)
        self.assertEqual(deployed[3:5], [[0], []])

        reverted = self.check_amsterdam_frame(
            caller,
            gas=160_000,
            reservoir=200_000,
            accounts=[account(65537, create + bytes.fromhex("5f5ffd"))],
        )
        self.assertEqual(reverted[:2], ["success", [0] * 64])
        self.assertEqual(reverted[-1][1:], [200_000, 0, 0])
        self.assertEqual(reverted[3], 0)
        self.assertNotIn(target, [int(row[0]) for row in reverted[4]])
        creator = next(row for row in reverted[4] if int(row[0]) == 65537)
        self.assertEqual(creator[1], "1")

        halted = self.check_amsterdam_frame(
            caller,
            gas=160_000,
            reservoir=200_000,
            accounts=[
                account(
                    65537,
                    create.replace(initcode, initcode[:-1] + b"\xfe")
                    + bytes.fromhex("5f5260205ff3"),
                )
            ],
        )
        self.assertEqual(halted[:2], ["success", [0] * 63 + [1]])
        self.assertEqual(halted[-1][1:], [200_000, 0, 0])
        self.assertEqual(halted[3], 0)
        self.assertNotIn(target, [int(row[0]) for row in halted[4]])

    def test_amsterdam_transaction_prices_nested_value_transfer(self):
        request = json.loads((EXAMPLES / "amsterdam-dynamic-fee.json").read_text())
        recipient = 65540
        request["inspect"].append(f"0x{recipient:040x}")
        request["accounts"][0].update(
            balance="0x07",
            code="0x"
            + (
                call(0xF1, recipient, requested=0, value=2)
                + bytes.fromhex("5f5260205ff3")
            ).hex(),
        )
        result = self.check(request)
        self.assertEqual(result["stop"], "success")
        self.assertEqual(result["state_gas"], 183_600)
        self.assertEqual(result["gas_used"], result["execution_gas"] + 183_600)
        self.assertEqual(int(result["accounts"][1][1], 0), 5)
        self.assertEqual(int(result["accounts"][-1][1], 0), 2)
        self.assertEqual(len(result["logs"]), 1)

    def test_amsterdam_nested_delegation_keeps_caller_warmth_on_revert(self):
        authority, implementation, child_read = 65537, 65538, 65539
        designator = bytes.fromhex("ef0100") + implementation.to_bytes(20, "big")

        def access(address):
            return push(address) + bytes.fromhex("3150")

        program = call(0xF4, authority, requested=10_000) + bytes.fromhex("50")
        program += (
            access(authority) + access(implementation) + access(child_read) + bytes(1)
        )
        for tail, spent in (("00", 9336), ("5f5ffd", 12240)):
            with self.subTest(tail=tail):
                result = self.check_amsterdam_frame(
                    program,
                    gas=40_000,
                    accounts=[
                        account(authority, designator),
                        account(
                            implementation, access(child_read) + bytes.fromhex(tail)
                        ),
                    ],
                )
                self.assertEqual(result[0], "success")
                self.assertEqual(result[2], 40_000 - spent)

    def test_amsterdam_selfdestruct_prices_and_preserves_existing_account(self):
        target = 65537
        program = push(target) + bytes.fromhex("ff")
        owner = account(65536, balance=7)
        for gas, result in ((17003, "success"), (17002, "out-of-gas")):
            with self.subTest(gas=gas):
                observation = self.check_amsterdam_frame(
                    program, gas=gas, reservoir=183_600, accounts=[owner]
                )
                self.assertEqual(observation[0], result)
                success = result == "success"
                self.assertEqual(
                    observation[-1],
                    [0, 0, 183_600, 0] if success else [0, 183_600, 0, 0],
                )
                balances = {int(row[0]): int(row[2]) for row in observation[4]}
                self.assertEqual(balances[65536], 0 if success else 7)
                self.assertEqual(balances.get(target), 7 if success else None)
                self.assertEqual(len(observation[5]), int(success))

    def test_amsterdam_created_selfdestruct_keeps_balance_only(self):
        # The constructor selfdestructs to itself with a nonzero endowment.
        program = bytes.fromhex("6130ff5f526002601e6001f05f5260205ff3")
        result = self.check_amsterdam_frame(
            program, gas=40_000, reservoir=183_600, accounts=[account(65536, balance=1)]
        )
        self.assertEqual(result[0], "success")
        address = int.from_bytes(bytes(result[1]), "big")
        self.assertNotEqual(address, 0)
        created = next(row for row in result[4] if int(row[0]) == address)
        self.assertEqual(created[1:], ["0", "1", [], []])
        self.assertEqual(result[-1][1:], [0, 183_600, 0])

    def test_amsterdam_block_resets_transient_storage_after_nested_call(self):
        request = json.loads(
            (EXAMPLES / "amsterdam-dynamic-fee-block.json").read_text()
        )
        destination = int(request["transactions"][0]["tx"]["to"], 16)
        implementation = destination + 10
        root = next(
            row for row in request["accounts"] if int(row["address"], 16) == destination
        )
        root["code"] = (
            "0x"
            + (
                call(0xF4, implementation, output=32) + bytes.fromhex("5060205ff3")
            ).hex()
        )
        library = account(implementation, bytes.fromhex("5f5c5f5260015f5d60205ff3"))
        library.update(address=f"0x{implementation:040x}", balance="0x0")
        request["accounts"].append(library)
        result = self.check(request)
        self.assertEqual([row["output"] for row in result["receipts"]], [[0] * 32] * 2)
        self.assertEqual(result["state_gas"], 0)
