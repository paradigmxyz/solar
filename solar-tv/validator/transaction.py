"""Check an explicit transaction or Amsterdam gas fixture against evm2."""

import argparse
import hashlib
import json
import os
import subprocess
import tempfile
from pathlib import Path

from . import audit, entry_proof, native, world
from .common import Unsupported

SET_CODE = "SolarTV.EVMIR.State.Transactions.SetCode"
AMSTERDAM_MESSAGE = "SolarTV.EVMIR.State.Transactions.AmsterdamMessage"
AMSTERDAM_BLOCK = "SolarTV.EVMIR.State.Transactions.AmsterdamBlock"
AMSTERDAM_HEADER = "SolarTV.EVMIR.State.Transactions.AmsterdamHeader"
AMSTERDAM_STORAGE = "SolarTV.EVMIR.State.Transactions.Storage"
RESERVOIR = "SolarTV.EVMIR.State.Transactions.Reservoir"
NESTED_RESERVOIR = "SolarTV.EVMIR.State.Transactions.NestedReservoir"


def natural(value):
    number = value if type(value) is int else int(value, 0)
    if not 0 <= number < 2**256:
        raise ValueError("expected an unsigned 256-bit integer")
    return number


def bytes_of(value):
    return list(bytes.fromhex(value.removeprefix("0x")))


def slots(rows):
    return (
        "["
        + ",".join(f"({natural(key)},{natural(value)})" for key, value in rows)
        + "]"
    )


def account(row):
    return (
        f"{{address := {natural(row['address'])},nonce := {row['nonce']},"
        f"balance := {natural(row['balance'])},code := {bytes_of(row['code'])},"
        f"storage := {slots(row.get('storage', []))}}}"
    )


def access_list(tx):
    return (
        "["
        + ",".join(
            f"({natural(row['address'])},{list(map(natural, row['storageKeys']))})"
            for row in tx["accessList"]
        )
        + "]"
    )


def authorization(row):
    fields = ("chainId", "address", "nonce", "yParity", "r", "s")
    return "⟨" + ",".join(str(natural(row[key])) for key in fields) + "⟩"


def set_code_source(request, observed, solar, executable, timeout, directory):
    version = request["fork"]
    if version not in {"prague", "osaka"}:
        raise Unsupported("set-code checking covers Prague through Osaka")
    fixture = directory / "world.json"
    fixture.write_text(
        json.dumps(
            {
                "version": 1,
                "address": natural(request["tx"]["to"]),
                "block": {
                    "gas_limit": request["block_gas_limit"],
                    "base_fee": natural(request["base_fee"]),
                    "coinbase": natural(request.get("beneficiary", 0)),
                },
            }
        )
    )
    fixture = world.read(fixture, solar, "exact")
    cfg = world.configuration(solar, version, fixture, timeout, executable)
    tx = request["tx"]
    fields = (
        "to",
        "chainId",
        "nonce",
        "gas",
        "maxFeePerGas",
        "maxPriorityFeePerGas",
        "value",
    )
    args = ",".join(str(natural(tx[key])) for key in fields)
    accounts = "[" + ",".join(map(account, request["accounts"])) + "]"
    access = access_list(tx)
    authorities = []
    bindings = []
    for i, (auth, signer) in enumerate(
        zip(tx["authorizationList"], observed["authorities"], strict=True)
    ):
        resolved = "none" if signer is None else f"some {natural(signer)}"
        authorities.append(
            f"def auth{i} : Authorization := {authorization(auth)}\n"
            f"theorem recovered{i} : authority auth{i} = {resolved} := by decide +kernel\n"
            f"#print axioms recovered{i}\n"
        )
        bindings.append(f"(auth{i},{resolved})")
    authorizations = "[" + ",".join(f"auth{i}" for i in range(len(authorities))) + "]"
    reductions = "".join(f",recovered{i}" for i in range(len(authorities)))
    expected = "none"
    if observed["admitted"]:
        selected = (
            "["
            + ",".join(
                "none" if row is None else f"some ({row[0]},{row[1]})"
                for row in observed["accounts"]
            )
            + "]"
        )
        expected = (
            f"(some ⟨{str(observed['success']).lower()},{observed['output']},"
            f"{observed['spent']},{observed['refund']},{observed['floor_gas']},"
            f"{observed['gas_used']},{observed['execution_gas']},"
            f"{observed['state_gas']},{natural(observed['sender_balance'])},"
            f"{natural(observed['beneficiary_balance'])},{selected}⟩)"
        )
    return f"""import {SET_CODE}
open SolarTV EvmRules Execution EVM.Transaction.SetCode
set_option maxRecDepth 16384
set_option maxHeartbeats 12000000
set_option exponentiation.threshold 1024
{cfg}
def startAccounts : List Account := {accounts}
def initial : Journal := ⟨startAccounts,startAccounts,[],[],[],0⟩
{"".join(authorities)}
def tx : Envelope := ⟨{natural(request["sender"])},{args},{bytes_of(tx["input"])},{access},{authorizations}⟩
theorem recovery :
    tx.authorizations.map (fun auth => (auth,authority auth)) = [{",".join(bindings)}] := by
  simp only [tx,List.map_cons,List.map_nil{reductions}]
def inspect : List Address := {list(map(natural, request["inspect"]))}
def selected (state : Journal) : List (Option (Nat × List Byte)) :=
  inspect.map fun signer =>
    (state.accounts.find? (·.address == signer)).map (fun account => (account.nonce,account.code))
structure Observation where
  success : Bool
  data : List Byte
  spent : Nat
  refund : Nat
  floor : Nat
  gasUsed : Nat
  executionGas : Nat
  stateGas : Nat
  senderBalance : Word
  beneficiaryBalance : Word
  accounts : List (Option (Nat × List Byte))
  deriving DecidableEq
def observation : Except String (Option Observation) :=
  match prepare tvWorldConfig.fork 1 {request["block_gas_limit"]} {natural(request["base_fee"])}
    tvWorldConfig.block.beneficiary initial tx with
  | .error _ => .ok none
  | .ok ready => do
    let (result,gas) ← executeSettled 512 tvWorldConfig tx ready
    return some ⟨result.stop == .success,result.data,gas.spent,gas.refund,gas.floor,gas.receipt,
      gas.execution,gas.stateSpent,
      (account result.world tx.signer).balance,
      (account result.world tvWorldConfig.block.beneficiary).balance,selected result.world⟩
theorem matches_replay : observation.toOption = some {expected} := by
  unfold observation prepare
  rw [recovery]
  decide +kernel
#print axioms matches_replay
"""


def amsterdam_inputs(request, destination, solar, executable, timeout, directory):
    fixture = directory / "world.json"
    block = (
        {
            "gas_limit": request["block_gas_limit"],
            "base_fee": natural(request["base_fee"]),
            "blob_base_fee": natural(request.get("blob_base_fee", 1)),
            "coinbase": natural(request.get("beneficiary", 0)),
        }
        if request.get("headers") is None
        else {"hashes": request["headers"].get("recent_hashes", {})}
    )
    fixture.write_text(
        json.dumps(
            {
                "version": 1,
                "address": natural(destination),
                "block": block,
            }
        )
    )
    fixture = world.read(fixture, solar, "exact")
    cfg = world.configuration(
        solar, "amsterdam", fixture, timeout, executable, allow_precompile_entry=True
    )
    accounts = "[" + ",".join(map(account, request["accounts"])) + "]"
    return f"""set_option maxRecDepth 16384
set_option maxHeartbeats 12000000
{cfg}
def startAccounts : List Account := {accounts}
def inspect : List Address := {list(map(natural, request["inspect"]))}
structure AccountObservation where
  nonce : Nat
  balance : Word
  code : List Byte
  storage : Slots
  deriving DecidableEq
def selected (accounts : List Account) : List (Option AccountObservation) :=
  inspect.map fun address => (accounts.find? (·.address == address)).map fun account =>
    ⟨account.nonce,account.balance,account.code,normalizedSlots account.storage⟩
"""


def message_envelope(row, *, signer=None):
    tx = row["tx"]
    envelope = row.get("envelope", "dynamic_fee")
    kind, fee, priority = {
        "legacy": (".legacy", "gasPrice", "gasPrice"),
        "access_list": (".accessList", "gasPrice", "gasPrice"),
        "dynamic_fee": (".dynamicFee", "maxFeePerGas", "maxPriorityFeePerGas"),
        "blob": (".blob", "maxFeePerGas", "maxPriorityFeePerGas"),
        "set_code": (".setCode", "maxFeePerGas", "maxPriorityFeePerGas"),
    }[envelope]
    if envelope == "legacy" and tx.get("accessList"):
        raise Unsupported("legacy envelopes cannot carry an access list")
    args = ",".join(
        str(natural(tx[key])) for key in ("nonce", "gas", fee, priority, "value")
    )
    target = optional_number(tx.get("to"))
    chain = optional_number(tx.get("chainId"))
    access = "[]" if envelope == "legacy" else access_list(tx)
    blobs = list(map(natural, tx["blobVersionedHashes"])) if envelope == "blob" else []
    max_blob = natural(tx["maxFeePerBlobGas"]) if envelope == "blob" else 0
    auths = (
        "[" + ",".join(map(authorization, tx["authorizationList"])) + "]"
        if envelope == "set_code"
        else "[]"
    )
    signer = natural(row["sender"]) if signer is None else signer
    return f"⟨{signer},{target},{chain},{args},{bytes_of(tx['input'])},{access},{kind},{blobs},{max_blob},{auths}⟩"


def optional_number(value):
    return "none" if value is None else f"some {natural(value)}"


def commitment(value, width):
    data = bytes_of(value)
    if len(data) != width:
        raise Unsupported("incorrect block commitment width")
    return "0x" + bytes(data).hex()


def header_value(row):
    fields = [
        "parentHash",
        "sha3Uncles",
        "miner",
        "stateRoot",
        "transactionsRoot",
        "receiptsRoot",
    ]
    values = [str(natural(row[key])) for key in fields]
    values.append(commitment(row["logsBloom"], 256))
    values.extend(
        str(natural(row[key]))
        for key in ("difficulty", "number", "gasLimit", "gasUsed", "timestamp")
    )
    values.append(str(bytes_of(row["extraData"])))
    values.extend(
        str(natural(row[key]))
        for key in (
            "mixHash",
            "nonce",
            "baseFeePerGas",
            "withdrawalsRoot",
            "blobGasUsed",
            "excessBlobGas",
            "parentBeaconBlockRoot",
            "requestsHash",
        )
    )
    extension = (
        f"some ({natural(row['blockAccessListHash'])},{natural(row['slotNumber'])})"
        if row.get("blockAccessListHash") is not None
        else "none"
    )
    return f"⟨{','.join(values)},{extension}⟩"


def amsterdam_header_source(request, observed):
    return f"""import {AMSTERDAM_HEADER}
open SolarTV EvmRules EVM.Transaction.AmsterdamHeader
set_option maxRecDepth 16384
set_option maxHeartbeats 12000000
set_option Elab.async false
def parent : Header := {header_value(request["parent"])}
def child : Header := {header_value(request["header"])}
theorem parentHash : Keccak.hash parent.rlp = {natural(observed["parent_hash"])} := by
  decide +kernel
theorem nextBaseFee : parent.baseFeeForChild = {natural(observed["base_fee"])} := by decide +kernel
theorem nextExcess : parent.excessForChild 256 = some {natural(observed["excess_blob_gas"])} := by
  decide +kernel
theorem nextBlobFee : blobBaseFee 256 {natural(observed["excess_blob_gas"])} =
    some {natural(observed["blob_base_fee"])} := by decide +kernel
theorem matches_replay : (check 256 parent child).toOption = some {str(observed["valid"]).lower()} := by
  unfold check
  rw [nextExcess]
  simp only [Header.fieldsValid, parentHash, nextBaseFee]
  decide +kernel
#print axioms parentHash
#print axioms nextBaseFee
#print axioms nextExcess
#print axioms nextBlobFee
#print axioms matches_replay
"""


def receipt_values(row):
    stop = {
        "success": ".success",
        "revert": ".reverted",
        "out-of-gas": ".outOfGas",
        "exception": ".exception",
    }[row["stop"]]
    gas = ",".join(
        str(row[key])
        for key in (
            "spent",
            "refund",
            "floor_gas",
            "gas_used",
            "execution_gas",
            "state_gas",
        )
    )
    return f"{stop},{row['output']},{gas}"


def replay_accounts(rows):
    return (
        "["
        + ",".join(
            "none"
            if row is None
            else f"some ⟨{row[0]},{natural(row[1])},{row[2]},{slots(row[3])}⟩"
            for row in rows
        )
        + "]"
    )


def replay_logs(rows):
    return (
        "["
        + ",".join(
            f"⟨{natural(address)},{list(map(natural, topics))},{data}⟩"
            for address, topics, data in rows
        )
        + "]"
    )


def amsterdam_message_source(request, observed, solar, executable, timeout, directory):
    target = request["tx"].get("to")
    inputs = amsterdam_inputs(
        request,
        target if target is not None else request["sender"],
        solar,
        executable,
        timeout,
        directory,
    )
    expected = "none"
    if observed["admitted"]:
        expected = (
            f"(some ⟨{receipt_values(observed)},"
            f"{natural(observed['sender_balance'])},{natural(observed['beneficiary_balance'])},"
            f"{replay_accounts(observed['accounts'])},{replay_logs(observed['logs'])},"
            f"{optional_number(observed.get('created_address'))}⟩)"
        )
    return f"""import {AMSTERDAM_MESSAGE}
open SolarTV EvmRules Execution EVM.State EVM.Transaction.AmsterdamMessage
{inputs}
def tx : Envelope := {message_envelope(request)}
structure Observation where
  stop : Stop
  data : List Byte
  spent : Nat
  refund : Nat
  floor : Nat
  gasUsed : Nat
  executionGas : Nat
  stateGas : Nat
  senderBalance : Word
  beneficiaryBalance : Word
  accounts : List (Option AccountObservation)
  logs : List World.Log
  createdAddress : Option Address
  deriving DecidableEq
def observation : Except String (Option Observation) := do
  match ← EVM.Transaction.AmsterdamMessage.execute 512 tvWorldConfig startAccounts tx with
  | none => return none
  | some (result,gas) => return some ⟨result.stop,result.data,gas.spent,gas.refund,
      gas.floor,gas.receipt,gas.execution,gas.stateSpent,
      (account result.world tx.signer).balance,
      (account result.world tvWorldConfig.block.beneficiary).balance,
      selected result.world.accounts,result.world.logs,tx.createdAddress result.stop⟩
theorem matches_replay : observation.toOption = some {expected} := by decide +kernel
#print axioms matches_replay
"""


def amsterdam_block_source(request, observed, solar, executable, timeout, directory):
    wire = request.get("wire_transactions")
    messages = request["transactions"] if wire is None else observed["wire_fields"]
    destination = messages[0]["tx"].get("to") if messages else 0
    inputs = amsterdam_inputs(
        request,
        destination if destination is not None else messages[0].get("sender") or 0,
        solar,
        executable,
        timeout,
        directory,
    )
    authenticate = ""
    root = "let transactionsRoot : Option Word := none"
    root_match = "true"
    if wire is None:
        envelopes = "[" + ",".join(map(message_envelope, messages)) + "]"
        transaction_source = (
            f"def transactions : List AmsterdamMessage.Envelope := {envelopes}"
        )
    else:
        definitions = "\n".join(
            f"def wire{i} : SignedEnvelope.Signed := "
            f"⟨{message_envelope(row, signer=0)},{str(row['parity']).lower()},{natural(row['r'])},{natural(row['s'])}⟩"
            for i, row in enumerate(messages)
        )
        envelopes = ",".join(f"wire{i}" for i in range(len(messages)))
        transaction_source = f"""{definitions}
def signedTransactions : List SignedEnvelope.Signed := [{envelopes}]
def wireTransactions : List (List Byte) := {list(map(bytes_of, wire))}
def authenticatedTransactions (hash : TrieRoots.Digest) : Option (List AmsterdamMessage.Envelope) :=
  signedTransactions.mapM (·.authenticate hash)
theorem wire_bytes_match : signedTransactions.map SignedEnvelope.Signed.encoded = wireTransactions := by
  decide +kernel
#print axioms wire_bytes_match"""
        authenticate = (
            "let some transactions := authenticatedTransactions hash | return none"
        )
        root = "let transactionsRoot := some (← TrieRoots.orderedRoot wireTransactions hash)"
        if request.get("headers") is not None:
            root_match = "transactionsRoot == some childHeader.transactionsRoot"
    withdrawals = [
        "⟨"
        + ",".join(
            str(natural(row[key]))
            for key in ("index", "validatorIndex", "address", "amount")
        )
        + "⟩"
        for row in request.get("withdrawals", [])
    ]
    expected = "none"
    fields = (
        ("state_root", 32),
        ("receipts_root", 32),
        ("logs_bloom", 256),
        ("withdrawals_root", 32),
    )
    headers = request.get("headers")
    if headers is None:
        header = natural(request["header_gas_used"])
        header_fields = []
        for name, width in fields:
            value = request.get("header_" + name)
            header_fields.append(
                "none" if value is None else f"some {commitment(value, width)}"
            )
        header_blob_gas = optional_number(request.get("header_blob_gas_used"))
        header_source = f"def header : AmsterdamBlock.Header := ⟨{header},{','.join(header_fields)},{header_blob_gas}⟩"
        execute = "AmsterdamBlock.execute 512 tvWorldConfig startAccounts transactions withdrawals"
    else:
        header_source = f"""def parentHeader : AmsterdamHeader.Header := {header_value(headers["parent"])}
def childHeader : AmsterdamHeader.Header := {header_value(headers["header"])}
def header : AmsterdamBlock.Header := .ofExecutionHeader childHeader"""
        execute = "AmsterdamBlock.executeFromHeader 512 tvWorldConfig parentHeader childHeader startAccounts transactions withdrawals hash"
    requests_match = "true"
    if request.get("system_calls", False):
        execute += " (systemCalls := true)"
        requests_match = "result.requestsHash == some childHeader.requestsHash"
    execute += " (sha := sha)"
    access_source = """let accessHash : Option Word := none
  let accessItems : Option Nat := none
  let accessRlp : Option (List Byte) := none"""
    access_match = "true"
    if request.get("check_access_list", False):
        access_source = """let access := BlockAccess.build result.phases
  if !BlockAccess.fits access childHeader.gasLimit then return none
  let encoded := BlockAccess.encoded access
  let accessHash := some (hash encoded)
  let accessItems := some (BlockAccess.itemCount access)
  let accessRlp := some encoded"""
        access_match = "accessHash == (childHeader.amsterdam.map Prod.fst)"
    if observed["admitted"]:
        receipts = ",".join(
            f"⟨{receipt_values(row)},{row['cumulative_gas']},{replay_logs(row['logs'])},"
            f"{optional_number(row.get('created_address'))},{row['envelope_type']}⟩"
            for row in observed["receipts"]
        )
        roots = ",".join(commitment(observed[name], width) for name, width in fields)
        tx_root = optional_number(observed.get("transactions_root"))
        requests_hash = optional_number(observed.get("requests_hash"))
        access_hash = optional_number(observed.get("block_access_list_hash"))
        access_items = optional_number(observed.get("block_access_list_items"))
        access_rlp = (
            f"some {bytes_of(observed['block_access_list_rlp'])}"
            if "block_access_list_rlp" in observed
            else "none"
        )
        expected = (
            f"(some ⟨{observed['execution_gas']},{observed['state_gas']},"
            f"{observed['cumulative_gas']},{observed['header_gas_used']},"
            f"{observed['blob_gas_used']},{str(observed['header_matches']).lower()},[{receipts}],"
            f"{replay_accounts(observed['accounts'])},⟨{roots}⟩,{tx_root},{requests_hash},"
            f"{access_hash},{access_items},{access_rlp}⟩)"
        )
    return f"""import {AMSTERDAM_BLOCK}
import Lean.Data.Json
open SolarTV EvmRules Execution EVM.State EVM.Transaction
{inputs}
set_option Elab.async false
{transaction_source}
def withdrawals : List Withdrawals.Withdrawal := [{",".join(withdrawals)}]
{header_source}
structure ReceiptObservation where
  stop : Stop
  data : List Byte
  spent : Nat
  refund : Nat
  floor : Nat
  gasUsed : Nat
  executionGas : Nat
  stateGas : Nat
  cumulativeGas : Nat
  logs : List World.Log
  createdAddress : Option Address
  envelopeType : Byte
  deriving DecidableEq
def observeReceipt (receipt : AmsterdamBlock.Receipt) : ReceiptObservation :=
  let gas := receipt.gas
  ⟨receipt.stop,receipt.data,gas.spent,gas.refund,gas.floor,gas.receipt,
    gas.execution,gas.stateSpent,receipt.cumulativeGas,receipt.logs,receipt.createdAddress,
    receipt.envelopeType⟩
structure BlockObservation where
  executionGas : Nat
  stateGas : Nat
  cumulativeGas : Nat
  headerGas : Nat
  blobGas : Nat
  headerMatches : Bool
  receipts : List ReceiptObservation
  accounts : List (Option AccountObservation)
  commitments : AmsterdamBlock.Commitments
  transactionsRoot : Option Word
  requestsHash : Option Word
  accessHash : Option Word
  accessItems : Option Nat
  accessRlp : Option (List Byte)
  deriving DecidableEq
def blockObservation (hash : TrieRoots.Digest) (sha : List Byte → List Byte) :
    Except String (Option BlockObservation) := do
  {authenticate}
  let some result ← {execute}
    | return none
  {access_source}
  let roots ← AmsterdamBlock.commitments result hash
  {root}
  return some ⟨result.gas.execution,result.gas.state,result.gas.receipts,result.gas.header,
    result.blobGasUsed,decide (header.matches result.gas.header result.blobGasUsed roots) &&
      ({root_match}) && ({requests_match}) && ({access_match}),
    result.receipts.map observeReceipt,
    selected result.accounts,roots,transactionsRoot,result.requestsHash,accessHash,accessItems,accessRlp⟩
def blockExpected : Option BlockObservation := {expected}
"""


def block_replay_theorem(observed, hash_tables=()):
    digest = "Keccak.hash"
    rewrites = ""
    for name, function in hash_tables:
        rewrites += f"  rewrite [← TrieRoots.lookupHash_eq {function} known{name} known{name}_bound]\n"
        if name == "Keccak":
            digest = "(TrieRoots.lookupHash Keccak.hash knownKeccak)"
    signers = []
    if "wire_fields" in observed:
        fields = observed["wire_fields"]
        for i, row in enumerate(fields):
            signers.append(
                f"theorem signer{i} : wire{i}.recoverSigner {digest} = "
                f"{optional_number(row['sender'])} := by decide +kernel\n"
            )
        reductions = "".join(f",signer{i}" for i in range(len(signers)))
        transactions = "none"
        if all(row["sender"] is not None for row in fields):
            decoded = ",".join(
                f"{{wire{i}.tx with signer := {natural(row['sender'])}}}"
                for i, row in enumerate(fields)
            )
            transactions = f"some [{decoded}]"
        signers.append(f"""theorem authenticated : authenticatedTransactions {digest} = {transactions} := by
  simp only [authenticatedTransactions,signedTransactions,List.mapM_cons,List.mapM_nil,
    SignedEnvelope.Signed.authenticate{reductions}] <;> rfl
""")
        rewrites += "  unfold blockObservation\n  rewrite [authenticated]\n"
    return (
        "".join(signers)
        + f"""theorem matches_replay :
    (blockObservation Keccak.hash Precompiles.SHA256.hash).toOption = some blockExpected := by
{rewrites}  decide +kernel
#print axioms matches_replay
"""
    )


def keccak_walk_certificate(theorem, data, digest, walk):
    input_name = f"{theorem}Input"
    declarations = [f"def {input_name} : List Byte := {list(data)}"]
    steps = []
    previous = "(List.replicate 25 0)"
    for index, (block, state) in enumerate(walk):
        name = f"{theorem}State{index}"
        step = f"{theorem}Step{index}"
        declarations.append(f"""def {name} : Keccak.State := {state}
theorem {step} : Keccak.absorb {previous} {block} = {name} := by decide +kernel""")
        previous = name
        steps.append(step)
    proof = f"(.done {previous})"
    for step in reversed(steps):
        proof = f"(.step {step} {proof})"
    declarations.append(f"""theorem {theorem} : Keccak.hash {input_name} = {digest} := by
  exact (Keccak.hash_of_walk {input_name} {previous} {proof}).trans (by decide +kernel)""")
    return "\n".join(declarations)


def digest_certificate(name, function, result_type, entries, walks):
    declarations = []
    rows = []
    checked = "True.intro"
    for index, (data, digest) in enumerate(entries.items()):
        theorem = f"bound{name}{index}"
        if data in walks:
            declarations.append(
                keccak_walk_certificate(theorem, data, digest, walks[data])
            )
        else:
            declarations.append(
                f"theorem {theorem} : {function} {list(data)} = {digest} := by decide +kernel"
            )
        rows.append(f"({list(data)},{digest})")
    for index in reversed(range(len(rows))):
        checked = f"⟨bound{name}{index},{checked}⟩"
    return (
        "\n".join(declarations)
        + f"""
def known{name} : TrieRoots.HashRows ({result_type}) := [{",".join(rows)}]
theorem known{name}_bound : TrieRoots.CheckedHashes {function} known{name} := {checked}
"""
    )


def block_certificate(directory, source, observed, timeout, *, trace_rejection):
    if not observed["admitted"] and not trace_rejection:
        return source + block_replay_theorem(observed)
    trace = (
        source
        + """def tracedHash (input : List Byte) : Word :=
  let digest := Keccak.hash input
  let data := Lean.toJson (input.map BitVec.toNat, digest.toNat)
  dbg_trace s!"TV_HASH {data.compress}"
  if input.length < 272 then digest else
  let (_, walk) := (Keccak.rateBlocks input).foldl (fun (state, rows) block =>
    let after := Keccak.absorb state block
    (after,rows.push (block.map BitVec.toNat, after.map BitVec.toNat)))
    (List.replicate 25 0, #[])
  let report := Lean.toJson (input.map BitVec.toNat, walk)
  dbg_trace s!"TV_KECCAK_WALK {report.compress}"
  digest
def tracedSha (input : List Byte) : List Byte :=
  let digest := Precompiles.SHA256.hash input
  let data := Lean.toJson (input.map BitVec.toNat, digest.map BitVec.toNat)
  dbg_trace s!"TV_SHA {data.compress}"
  digest
#eval (blockObservation tracedHash tracedSha).toOption.isSome
"""
    )
    result = entry_proof.lean(directory, "BlockHashes", trace, timeout)
    entry_proof.success(result, "discover block hashes")
    hashes = {}
    shas = {}
    walks = {}
    for line in (result.stdout + result.stderr).splitlines():
        _, prefix, data = line.partition("TV_HASH ")
        if prefix:
            values, digest = json.loads(data)
            hashes[bytes(values)] = natural(digest)
        _, prefix, data = line.partition("TV_SHA ")
        if prefix:
            values, digest = json.loads(data)
            shas[bytes(values)] = digest
        _, prefix, data = line.partition("TV_KECCAK_WALK ")
        if prefix:
            values, walk = json.loads(data)
            walks[bytes(values)] = walk
    if not hashes and observed["admitted"]:
        raise Unsupported("missing block hash trace")
    tables = []
    for name, function, result_type, entries in (
        ("Keccak", "Keccak.hash", "Word", hashes),
        ("Sha", "Precompiles.SHA256.hash", "List Byte", shas),
    ):
        if entries:
            source += digest_certificate(
                name, function, result_type, entries, walks if name == "Keccak" else {}
            )
            tables.append((name, function))
    return source + block_replay_theorem(observed, tables)


def charge_source(kind, cost):
    if kind == "rollback":
        return ".rollback"
    if kind not in {"execution", "state", "refill"}:
        raise Unsupported("unknown reservoir charge")
    return f".{kind} {natural(cost)}"


def reservoir_source(request, observed):
    charges = [
        charge_source(*row) for debit in request["charges"] for row in debit.items()
    ]
    meters = (
        []
        if observed is None
        else [
            "none" if row is None else f"some ⟨{','.join(map(str, row))}⟩"
            for row in observed
        ]
    )
    expected = "none" if observed is None else f"some [{','.join(meters)}]"
    return f"""import {RESERVOIR}
open SolarTV.EVM.Transaction.Reservoir
def charges : List Charge := [{",".join(charges)}]
theorem matches_replay :
    (begin {natural(request["limit"])} {natural(request["intrinsic"])}).map
      (fun meter => trace meter charges) = {expected} := by decide
#print axioms matches_replay
"""


def frame_action(kind, value):
    if kind == "enter":
        return ".enter " + " ".join(
            str(natural(value[key])) for key in ("forward", "stipend", "reserved")
        )
    if kind == "finish" and value in {"success", "revert", "halt"}:
        return f".finish .{value}"
    if kind == "refund" and type(value) is int:
        return f".refund ({value})"
    return f".charge ({charge_source(kind, value)})"


def nested_reservoir_source(request, observed):
    actions = [
        frame_action(*row) for action in request["actions"] for row in action.items()
    ]
    meters = (
        []
        if observed is None
        else [
            "none"
            if row is None
            else f"some (⟨{','.join(map(str, row[:4]))}⟩,{row[4]},{row[5]})"
            for row in observed
        ]
    )
    expected = "none" if observed is None else f"some [{','.join(meters)}]"
    return f"""import {NESTED_RESERVOIR}
open SolarTV.EVM.Transaction.Reservoir
def actions : List FrameAction := [{",".join(actions)}]
theorem matches_replay :
    (begin {natural(request["limit"])} {natural(request["intrinsic"])}).map
      (fun meter => frameTrace ⟨⟨meter,0⟩,[]⟩ actions) = {expected} := by decide
#print axioms matches_replay
"""


def check(request, solar, timeout):
    from .check import ROOT, build_model

    kind = {
        "amsterdam_transaction": "amsterdam_dynamic_fee",
        "amsterdam_block": "amsterdam_dynamic_fee_block",
    }.get(request["kind"], request["kind"])
    module = {
        "set_code": SET_CODE,
        "amsterdam_dynamic_fee": AMSTERDAM_MESSAGE,
        "amsterdam_dynamic_fee_block": AMSTERDAM_BLOCK,
        "amsterdam_header": AMSTERDAM_HEADER,
        "amsterdam_storage": AMSTERDAM_STORAGE,
        "nested_reservoir": NESTED_RESERVOIR,
    }.get(kind, RESERVOIR)
    if not ROOT.joinpath(*module.split(".")).with_suffix(".lean").is_file():
        raise Unsupported(
            "transaction checking requires the fork and transaction models"
        )
    if kind == "amsterdam_storage":
        from . import amsterdam_storage

        return amsterdam_storage.check(request, solar, timeout)
    helper = native.default(solar)
    replay = subprocess.run(
        [helper, "--transaction"],
        input=json.dumps(request),
        text=True,
        capture_output=True,
        timeout=timeout,
        check=False,
    )
    try:
        report = json.loads(replay.stdout)
    except ValueError as error:
        raise Unsupported("transaction replay helper did not return JSON") from error
    if not isinstance(report, dict):
        raise Unsupported("transaction replay helper did not return an object")
    if replay.returncode or report.get("version") != 1 or report.get("status") != "ok":
        raise Unsupported(f"transaction replay: {report.get('reason', replay.stderr)}")
    if "observation" not in report:
        raise Unsupported("transaction replay helper did not return an observation")
    observed = report["observation"]
    with tempfile.TemporaryDirectory(prefix="solar-tv-transaction-") as folder:
        directory = Path(folder)
        if kind == "set_code":
            source = set_code_source(
                request, observed, solar, helper, timeout, directory
            )
        elif kind == "amsterdam_dynamic_fee":
            source = amsterdam_message_source(
                request, observed, solar, helper, timeout, directory
            )
        elif kind == "amsterdam_dynamic_fee_block":
            source = amsterdam_block_source(
                request, observed, solar, helper, timeout, directory
            )
        elif kind == "amsterdam_header":
            source = amsterdam_header_source(request, observed)
        elif kind == "nested_reservoir":
            source = nested_reservoir_source(request, observed)
        else:
            source = reservoir_source(request, observed)
        entry_proof.success(build_model(timeout, module), module)
        if module == AMSTERDAM_BLOCK:
            source = block_certificate(
                directory,
                source,
                observed,
                timeout,
                trace_rejection=(
                    request.get("headers") is not None
                    or request.get("wire_transactions") is not None
                ),
            )
        memory = 6144 if module in {AMSTERDAM_BLOCK, AMSTERDAM_HEADER} else 2048
        output = entry_proof.success(
            entry_proof.lean(directory, "Transaction", source, timeout, memory=memory),
            "transaction certificate",
        )
        entry_proof.check_axioms(output.splitlines(), source.count("#print axioms"))
    assumptions = {
        "set_code": [
            "the fixture supplies a decoded Prague or Osaka envelope and its outer signer",
            "checks signed authorizations, message outcome, gas settlement, and the selected account observations",
        ],
        "amsterdam_dynamic_fee": [
            f"decoded Amsterdam {request.get('envelope', 'dynamic_fee')} transaction with a supplied outer signer",
            "checks admission, top-level message and state gas, fee settlement, selected accounts and logs",
            "the interpreter derives account, storage and child-frame charges from Amsterdam bytecode",
        ],
        "amsterdam_dynamic_fee_block": [
            "decoded Amsterdam legacy, access-list, dynamic-fee, blob and set-code envelopes with supplied outer signers",
            "checks execution, state and blob budgets, the complete finite post-state root, typed receipt root, logs bloom and withdrawals root",
            "messages use fresh Amsterdam transaction journals and nested two-resource frame accounting",
            "explicit initial accounts and fee parameters with consensus-layer withdrawals supplied as inputs",
        ],
        "amsterdam_header": [
            "supplied previously validated BPO5 or Amsterdam parent header",
            "checks parent RLP hash, number, time, gas bounds, base fee, blob excess and post-Merge constants",
            "blob base fee evaluation uses at most 256 series terms",
        ],
        "nested_reservoir": [
            "the fixture supplies forwarded execution gas, stipend, upfront state charge and the child exit",
            "compares all gas pools, signed ledgers, refund counters and frame depths against the pinned gas tracker",
        ],
    }.get(kind)
    header_checks = []
    if kind == "amsterdam_dynamic_fee_block":
        header_checks.append("gasUsed")
        for field, key in (
            ("stateRoot", "header_state_root"),
            ("receiptsRoot", "header_receipts_root"),
            ("logsBloom", "header_logs_bloom"),
            ("withdrawalsRoot", "header_withdrawals_root"),
            ("blobGasUsed", "header_blob_gas_used"),
        ):
            if request.get("headers") is not None or request.get(key) is not None:
                header_checks.append(field)
    if kind == "amsterdam_dynamic_fee_block" and request.get("headers") is not None:
        assumptions[-1] = (
            "supplied validated parent and consensus-layer withdrawals, with the pre-state checked against the parent root and opcode environment derived from the child header"
        )
        assumptions.append(
            "older block hashes are supplied as validated chain context, with omitted entries zero under the fixture convention"
        )
        header_checks.extend(
            (
                "parentHash",
                "number",
                "timestamp",
                "gasLimit",
                "baseFeePerGas",
                "excessBlobGas",
                "extraData",
                "difficulty",
                "nonce",
                "sha3Uncles",
            )
        )
    if (
        kind == "amsterdam_dynamic_fee_block"
        and request.get("wire_transactions") is not None
    ):
        assumptions[0] = (
            "kernel-checked EIP-2718 bytes and secp256k1 outer signature recovery from the encoded envelope"
        )
        assumptions.append(
            "checks the ordered transaction trie against Alloy and against the child header when supplied"
        )
        if request.get("headers") is not None:
            header_checks.append("transactionsRoot")
    if kind == "amsterdam_dynamic_fee_block" and request.get("system_calls", False):
        assumptions.append(
            "runs the beacon and history pre-calls, extracts deposit logs, executes the four request contracts and checks the requests hash"
        )
        header_checks.append("requestsHash")
    if kind == "amsterdam_dynamic_fee_block" and request.get(
        "check_access_list", False
    ):
        assumptions.append(
            "checks the exact RLP block access list, item-gas bound and header hash against independently recorded Rust accesses"
        )
        header_checks.append("blockAccessListHash")
    return {
        "version": 1,
        "status": "verified",
        "evidence": "kernel-and-rust-replay",
        "semantics": audit.semantics(),
        "fixture_sha256": hashlib.sha256(
            json.dumps(request, sort_keys=True).encode()
        ).hexdigest(),
        "target": request.get("fork", "amsterdam"),
        "observation": observed,
        **({"assumptions": assumptions} if assumptions else {}),
        **({"header_checks": header_checks} if header_checks else {}),
    }


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixture", type=Path)
    parser.add_argument("--timeout", type=int, default=60)
    parser.add_argument(
        "--solar",
        default=os.getenv("SOLAR")
        or str(Path(__file__).resolve().parents[2] / "target/debug/solar"),
    )
    args = parser.parse_args(argv)
    try:
        if args.fixture.stat().st_size > 128 * 1024:
            raise Unsupported("transaction fixture exceeds 128 KiB")
        result = check(json.loads(args.fixture.read_text()), args.solar, args.timeout)
    except (
        KeyError,
        TypeError,
        ValueError,
        OSError,
        Unsupported,
        subprocess.TimeoutExpired,
    ) as error:
        parser.exit(2, f"inconclusive: {error}\n")
    print(json.dumps(result))
    return 0
