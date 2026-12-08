"""Exercise discovered ABI routes in Lean and independently replay emitted bytes."""

import argparse
import json
from itertools import batched
from pathlib import Path

from check_call_budget_profiles import BORROWER, TOKEN, fixtures
from check_callback_sample import SAMPLE_PCS, callback_route, changed_slot_control
from check_gas_refinement import FORK, TIMEOUT, digest
from validator import audit, entry_proof, heap_entry, world
from validator.check import build_model
from validator.common import Unsupported

MODULE = "SolarTV.EVMIR.Transforms.AbiRefinement"
PROBE = 30_000_000
SCAN_FUEL = 512
HEADER = f"""import {MODULE}
import SolarTV.EVMIR.Transforms.PermitRefinement
import SolarTV.MIR.Transforms.EntryTrace
open SolarTV EvmRules Execution EVM.State EVM.AbiRefinement EVM.RootRefinement EVM.MeteredSample
set_option autoImplicit false
set_option quotPrecheck false
set_option maxRecDepth 65536
set_option maxHeartbeats 16000000
set_option Elab.async false
"""


def word(data, index, value):
    start = 4 + 32 * index
    return data[:start] + list(value.to_bytes(32, "big")) + data[start + 32 :]


def cases(fixture, permit, observe):
    yield "malformed", {**fixture, "calldata": fixture["calldata"][:4]}
    if permit:
        yield (
            "expired",
            {
                **fixture,
                "block": {**fixture["block"], "timestamp": "1001"},
            },
        )
    else:
        yield "zero", {**fixture, "calldata": word(fixture["calldata"], 1, 0)}
    for name, variant in fixtures(fixture, permit):
        yield name, variant
        if not permit:
            yield (
                name + "-no-code",
                {
                    **variant,
                    "accounts": [
                        account
                        for account in variant["accounts"]
                        if int(account["address"]) != BORROWER[1]
                    ],
                },
            )
            yield (
                name + "-callback-revert",
                {
                    **variant,
                    "accounts": [
                        {**account, "code": [0x5F, 0x5F, 0xFD]}
                        if int(account["address"]) == BORROWER[1]
                        else account
                        for account in variant["accounts"]
                    ],
                },
            )
            yield (
                name + "-false-repayment",
                {
                    **variant,
                    "accounts": [
                        {
                            **account,
                            "code": list(bytes.fromhex("5f3560ff1c5f5260205ff3")),
                        }
                        if int(account["address"]) == TOKEN[1]
                        else account
                        for account in variant["accounts"]
                    ],
                },
            )
        elif name == "signed-permit":
            result = observe(0, variant)
            root = variant["address"]
            (storage,) = (row[4] for row in result[4] if row[0] == root)
            nonce, allowance = storage
            for label, initial, warm_slots in (
                ("cold-overwrite", "7", []),
                ("warm-overwrite", "7", [(root, nonce[0]), (root, allowance[0])]),
                (
                    "warm-unchanged",
                    allowance[1],
                    [(root, nonce[0]), (root, allowance[0])],
                ),
            ):
                yield (
                    f"signed-{label}",
                    {
                        **variant,
                        "accounts": [
                            {**account, "storage": [(allowance[0], initial)]}
                            if account["address"] == root
                            else account
                            for account in variant["accounts"]
                        ],
                        "warm_slots": warm_slots,
                    },
                )


def setup(name, fixture, environment):
    accounts = world.accounts_expression(fixture)
    warm = ", ".join(world.warm_addresses(fixture, FORK))
    slots = ", ".join(f"({a},{k})" for a, k in fixture["warm_slots"])
    return f"""
namespace {name}
def cfg : Config := {{tvWorldConfig with block := {world.context_expression(fixture)}}}
def old : Image := ⟨cfg,Before.code,rfl,rfl⟩
def new : Image := ⟨cfg,After.code,rfl,rfl⟩
def env : World.Environment := {environment}
def accounts : List Account := {accounts}
def oldAccounts := accounts.map
  (fun account => if account.address = env.address then {{account with code := Before.image}} else account)
def newAccounts := accounts.map
  (fun account => if account.address = env.address then {{account with code := After.image}} else account)
def original : Journal := ⟨oldAccounts,oldAccounts,[{warm}],[{slots}],[],0⟩
def candidate : Journal := ⟨newAccounts,newAccounts,[{warm}],[{slots}],[],0⟩
"""


def observed_source(budgets, entry):
    return f"""
def observed (gas : Nat) : Option (Lean.Json × Lean.Json) :=
  (check .{entry} old new env original candidate gas {PROBE} {SCAN_FUEL}).map fun pair =>
    ((Lean.Json.parse (describe cfg .exact (.ok (BudgetedPath.settle original pair.old.result)))).toOption.getD .null,
     (Lean.Json.parse (describe cfg .exact (.ok (BudgetedPath.settle candidate pair.new.result)))).toOption.getD .null)
#eval IO.println (Lean.toJson (({budgets} : List Nat).map observed)).compress
"""


def body(index, fixture, budgets, entry, profile=None):
    profile_source = ""
    if profile:
        profile_source = f"""
def profile := {profile} .{entry} old new env original candidate {PROBE} {SCAN_FUEL}
#eval IO.println (Lean.toJson (profile.map fun pair =>
  [pair.old.minimum,pair.old.debit,pair.new.minimum,pair.new.debit])).compress
"""
    return (
        setup(f"Case{index}", fixture, world.environment_expression(fixture))
        + observed_source(budgets, entry)
        + profile_source
        + f"end Case{index}\n"
    )


def terminal_budget(observe, side, state, spent, terminal):
    """Find the first budget reproducing the funded terminal observation."""
    low, high = spent, state["gas"]
    while low < high:
        mid = (low + high) // 2
        if observe(side, {**state, "gas": mid})[:2] == terminal[:2]:
            high = mid
        else:
            low = mid + 1
    return low


def callback_revert_cuts(images, manifest, state, replay):
    cuts = []
    for side, image in zip(("before", "after"), images, strict=True):
        pc = manifest[side]["calls"][1]["pc"]
        live = heap_entry.observe(image, state, FORK, replay, 30, pc=pc)
        _, _, value, offset, size, _, output = map(int, live["stack"][:7])
        entry_proof.require(
            value == output == 0 and offset + size <= len(live["memory"]),
            "the warm callback should only charge the account access fee",
        )
        base = state["gas"] - live["gas"] + 100
        for supplied in (0, 3, 4, 5):
            gas = base + supplied
            reached = heap_entry.observe(
                image, {**state, "gas": gas}, FORK, replay, 30, pc=pc + 1
            )
            entry_proof.require(
                int(reached["stack"][0]) == 0
                and reached["returndata"] == []
                and reached["gas"] == max(0, supplied - 4),
                "reverting callback flag, return data or gas differs",
            )
            cuts.append({"side": side, "entry": gas, "supplied": supplied, "pc": pc})
    return cuts


def false_repayment_cuts(images, manifest, state, replay):
    cuts = []
    for side, image in zip(("before", "after"), images, strict=True):
        for index, selector, returned in (
            (0, "a9059cbb", 1),
            (2, "23b872dd", 0),
        ):
            pc = manifest[side]["calls"][index]["pc"]
            live = heap_entry.observe(image, state, FORK, replay, 30, pc=pc)
            funded = heap_entry.observe(image, state, FORK, replay, 30, pc=pc + 1)
            offset = int(live["stack"][3])
            entry_proof.require(
                bytes(live["memory"][offset : offset + 4]).hex() == selector
                and int(funded["stack"][0]) == 1
                and funded["returndata"] == list(returned.to_bytes(32, "big")),
                "expected transfer success followed by false transferFrom",
            )
            debit = 24
            fee = live["gas"] - funded["gas"] - debit
            entry_proof.require(fee >= 0, "expected a funded 24-gas token reply")
            base = state["gas"] - live["gas"] + fee
            for supplied in (0, 23, 24, 25):
                gas = base + supplied
                reached = heap_entry.observe(
                    image, {**state, "gas": gas}, FORK, replay, 30, pc=pc + 1
                )
                paid = supplied >= debit
                entry_proof.require(
                    int(reached["stack"][0]) == int(paid)
                    and reached["returndata"] == (funded["returndata"] if paid else [])
                    and reached["gas"] == max(0, supplied - debit),
                    "token reply differs at the child admission threshold",
                )
                cuts.append(
                    {"side": side, "entry": gas, "supplied": supplied, "pc": pc}
                )
    return cuts


def extent_check(args, output, header, fixture, observe):
    payload = 65_376
    data = bytes(fixture["calldata"])
    assert (
        len(data) == 132 and int.from_bytes(data[68:100]) == 96 and not any(data[100:])
    )
    asset, amount = (int.from_bytes(data[offset : offset + 32]) for offset in (4, 36))
    calldata = word(fixture["calldata"], 3, payload) + [13] * payload
    variant = {**fixture, "calldata": calldata}
    before, after = [observe(side, variant) for side in range(2)]
    assert before[:2] == after[:2] == ["success", []]
    assert before[3:] == after[3:]
    assert after[2] - before[2] == 14
    environment = (
        f"{{({world.environment_expression(fixture)} : World.Environment) with input := "
        f"EVM.FlashEntry.calldata {asset} {amount} (List.replicate {payload} 13)}}"
    )
    debits = [fixture["gas"] - result[2] for result in (before, after)]
    budgets = sorted(
        {fixture["gas"], *(debit + n for debit in debits for n in (-1, 0, 1))}
    )
    replays = [
        [observe(side, {**variant, "gas": gas}) for side in range(2)] for gas in budgets
    ]
    source = (
        header
        + setup("MemoryExtent", fixture, environment)
        + observed_source(budgets, "flashLoan")
        + "end MemoryExtent\n"
    )
    checked = entry_proof.lean(output, "MemoryExtent", source, TIMEOUT)
    (output / "extent.log").write_text(checked.stdout + checked.stderr)
    assert json.loads(entry_proof.success(checked, "memory extent")) == replays
    return {
        "payload_bytes": payload,
        "budgets": budgets,
        "observations": replays,
        "source_sha256": digest(source.encode()),
    }


def revert_site(image, state, replay):
    pc = 0
    while pc < len(image):
        byte = image[pc]
        if byte == 0xFD:
            try:
                return heap_entry.observe(image, state, FORK, replay, 30, pc)
            except Unsupported as error:
                if not str(error).startswith(
                    "Rust replay: bytecode probe was not reached"
                ):
                    raise
        pc += 1 + (byte - 0x5F if 0x60 <= byte <= 0x7F else 0)
    raise AssertionError("the expected revert instruction was not reached")


def guard_route(side, image, state, result, replay):
    terminal = revert_site(image, state, replay)
    assert result[0] == "revert"
    assert result[2] == terminal["gas"]
    warm = ", ".join(world.warm_addresses(state, FORK))
    source = f"""
namespace {side}
def env : World.Environment := {world.environment_expression(state)}
def cfg : Config := {{tvWorldConfig with block := {world.context_expression(state)}}}
def accounts : List Account := ({world.accounts_expression(state)} : List Account).map
  (fun account => if account.address = env.address then {{account with code := image}} else account)
def journal : Journal := ⟨accounts,accounts,[{warm}],[],[],0⟩
def start : Frame := ⟨env,image,0,[],[],[],{state["gas"]}⟩
"""
    paths = list(map(list, batched(terminal["pcs"], 8)))
    previous = "start"
    gas = state["gas"]
    for index, path in enumerate(paths, 1):
        end = (
            heap_entry.observe(image, state, FORK, replay, 30, paths[index][0])
            if index < len(paths)
            else terminal
        )
        position = end["pc"]
        debit = gas - end["gas"]
        source += f"""
def cut{index} : Frame := ⟨env,image,{position},[{", ".join(end["stack"])}],
  {end["memory"]},{end["returndata"]},{end["gas"]}⟩
check_chunk run{index} : plan cfg code {position} {path} journal {previous} =
    some ⟨journal,cut{index},{debit}⟩
private theorem prefix{index} :
    MeteredPrefix cfg journal {previous} journal cut{index} {len(path)} {debit} :=
  (plan_sound cfg code {path} {position} journal {previous} _ rfl rfl run{index}).2.2
"""
        previous = f"cut{index}"
        gas = end["gas"]
    whole = "prefix1"
    for n in range(2, len(paths) + 1):
        whole = f"({whole}).append prefix{n}"
    offset, size, *rest = terminal["stack"]
    source += f"""
theorem metered :
    MeteredPrefix cfg journal start journal {previous} {len(terminal["pcs"])} {state["gas"] - gas} :=
  {whole}
theorem halted (gas : Nat) :
    instruction cfg journal {{{previous} with gas}} = .ok (.done ⟨.reverted,{result[1]},journal,gas,0⟩) := by
  have found : code.get? {previous}.pc = some 0xfd := by decide +kernel
  have opcode : {previous}.code[{previous}.pc]? = some 0xfd :=
    (CodeChunks.get_eq code _).symm.trans found
  change instruction cfg journal {{{previous} with gas}} =
    .ok (.done ⟨.reverted,readBytes {previous}.memory {offset} {size},journal,gas,0⟩)
  exact revertReady cfg journal {previous} {offset} {size} [{", ".join(rest)}]
    opcode (by decide +kernel) rfl (by decide +kernel) (by rfl) gas
end {side}
"""
    return source, {"debit": state["gas"] - gas, "work": len(terminal["pcs"])}


def guard_proof(args, output, header, images, state, results, guard):
    source = header
    routes = []
    for side, image, result in zip(("Before", "After"), images, results, strict=True):
        proof, route = guard_route(side, image, state, result, args.replay)
        source += proof
        routes.append(route)
    before, after = routes
    source += f"""
theorem guard_refinement (gas oldFuel newFuel : Nat) :
    equivalent Before.cfg After.cfg .refine
      (EVM.State.execute (oldFuel+1+{before["work"]}) Before.cfg Before.journal {{Before.start with gas}})
      (EVM.State.execute (newFuel+1+{after["work"]}) After.cfg After.journal {{After.start with gas}}) :=
  revertRefines Before.metered After.metered {results[0][1]} (by decide +kernel)
    Before.halted After.halted (by decide +kernel) oldFuel newFuel gas
#print axioms guard_refinement
"""
    checked = entry_proof.lean(output, "GuardRefinement", source, TIMEOUT)
    (output / "guard.log").write_text(checked.stdout + checked.stderr)
    entry_proof.check_axioms(entry_proof.success(checked, guard).splitlines(), 1)
    return {
        "case": guard,
        "proof_sha256": digest(source.encode()),
        "before": before,
        "after": after,
    }


def permit_cuts(args, image, state, call, stop, result):
    """Separate the two store quotes and recovery debit from ordinary gas."""
    finish = heap_entry.observe(image, state, FORK, args.replay, 30, pc=stop)
    stores = [pc for pc in finish["pcs"] if image[pc] == 0x55]
    nonce, allowance = stores
    pcs = (call - 1, call + 1, nonce, nonce + 1, allowance, allowance + 1)
    entry, recovered, first, wrote_nonce, second, wrote_allowance = [
        heap_entry.observe(image, state, FORK, args.replay, 30, pc=pc) for pc in pcs
    ]
    fee = entry["gas"] - recovered["gas"]
    quote1 = first["gas"] - wrote_nonce["gas"]
    quote2 = second["gas"] - wrote_allowance["gas"]
    overheads = [
        state["gas"] - entry["gas"],
        state["gas"] - first["gas"] - fee,
        state["gas"] - second["gas"] - fee - quote1,
        state["gas"] - result[2] - fee - quote1 - quote2,
    ]
    operands = [[int(v) for v in cut["stack"][:2]] for cut in (first, second)]
    return {"ordinary": overheads, "quotes": [fee, quote1, quote2], "stores": operands}


def permit_summary(args, images, manifest, state, results, profile, index):
    before, after = [
        permit_cuts(args, image, state, manifest[side]["calls"][0]["pc"], stop, result)
        for image, side, stop, result in zip(
            images, ("before", "after"), (1617, 1549), results, strict=True
        )
    ]
    assert before["quotes"] == after["quotes"] and before["stores"] == after["stores"]
    fee, nonce, allowance = before["quotes"]
    first, second = (
        "⟨" + ", ".join(map(str, side["ordinary"])) + "⟩" for side in (before, after)
    )
    values = [
        item
        for side in ("before", "after")
        for item in (
            f"{side}.minimum {fee} {nonce} {allowance}",
            f"{side}.debit {fee} {nonce} {allowance}",
        )
    ]
    (nonce_key, nonce_value), (allowance_key, allowance_value) = before["stores"]
    ((address, topics, data),) = results[0][5]
    topics = [int(topic) for topic in topics]
    return (
        f"""
namespace Permit{index}
open Case{index}
def before : EVM.PermitRefinement.Overheads := {first}
def after : EVM.PermitRefinement.Overheads := {second}
theorem measured :
    [{", ".join(values)}] = {profile} := by decide +kernel
theorem ordered (fee nonce allowance : Nat) :
    after.minimum fee nonce allowance ≤ before.minimum fee nonce allowance ∧
    after.debit fee nonce allowance ≤ before.debit fee nonce allowance :=
  EVM.PermitRefinement.bounds before after (by decide +kernel) (by decide +kernel)
    (by decide +kernel) (by decide +kernel) fee nonce allowance
def commit (journal : Journal) : Journal :=
  let warmed := warmAddress journal 1
  let incremented := EVM.ERC20Layout.storeSlot cfg warmed {address} {nonce_key} {nonce_value}
  let allowed := EVM.ERC20Layout.storeSlot cfg incremented {address} {allowance_key} {allowance_value}
  EVM.ERC20Layout.log allowed {address} {topics} {data}
theorem effects :
    observe cfg .exact ⟨.success,[],finalize (commit original),0,0⟩ =
      observe cfg .exact ⟨.success,[],finalize (commit candidate),0,0⟩ :=
  EVM.PermitRefinement.settled cfg {address} {nonce_key} {nonce_value} {allowance_key} {allowance_value}
    {topics} {data} original candidate (by decide +kernel)
end Permit{index}
""",
        {"before": before, "after": after},
    )


def sample_flow(args, manifest, images, fixture):
    """Kernel-check slot positions at the actual opcode offsets."""
    source = ""
    rows = []
    for side, image in zip(("Before", "After"), images, strict=True):
        sample = SAMPLE_PCS[side]
        call = manifest[side.lower()]["calls"][1]["pc"]
        pcs = callback_route(image, sample, call)[1:]
        offsets = ", ".join(map(str, pcs))
        source += f"""
theorem carried{side} :
    ([{offsets}] : List Nat).foldlM (fun slot pc => do
      let byte ← {side}.code.get? pc
      SlotCarry.nextSlot tvWorldConfig byte.toNat slot) 0 = some 0 := by
  decide +kernel
"""
        samples = []
        for gas in (100_000, fixture["gas"]):
            state = {**fixture, "gas": gas}
            at_sample, at_call = [
                heap_entry.observe(image, state, FORK, args.replay, 30, pc=pc)
                for pc in (sample, call)
            ]
            request = int(at_call["stack"][0])
            assert request == at_sample["gas"] - 2
            samples.append({"gas": gas, "request": request, "at_call": at_call["gas"]})
        rows.append({"sample": sample, "call": call, "replay": samples})
    changed, control = changed_slot_control(
        images[0], fixture, args.replay, rows[0]["sample"], rows[0]["call"]
    )
    offsets = ", ".join(
        str(pc - rows[0]["sample"])
        for pc in callback_route(images[0], rows[0]["sample"], rows[0]["call"])[1:]
    )
    source += (
        "\nnamespace Changed\n"
        + entry_proof.image_definitions(changed)
        + f"""
theorem rejects :
    ([{offsets}] : List Nat).foldlM (fun slot pc => do
      let byte ← code.get? pc
      SlotCarry.nextSlot tvWorldConfig byte.toNat slot) 0 ≠ some 0 := by
  decide +kernel
end Changed
"""
    )
    return source, {"images": rows, "control": control}


def run_case(args, contract, entry, guard):
    directory = args.worlds / contract
    output = args.output / contract
    output.mkdir(exist_ok=True)
    manifest = json.loads((directory / "physical-calls.json").read_text())
    world_bytes = (directory / "world.json").read_bytes()
    fixture = world.read(
        directory / "world.json", str(args.compiler), "exact", raw=world_bytes
    )
    images = []
    source = HEADER + world.configuration(
        str(args.compiler), FORK, fixture, 30, args.replay
    )
    for side in ("before", "after"):
        (artifact,) = json.loads((directory / side / "combined.json").read_text())[
            "contracts"
        ].values()
        image = bytes.fromhex(artifact["bin-runtime"])
        assert digest(image) == manifest[side]["runtime_sha256"]
        images.append(image)
        source += (
            f"namespace {side.title()}\n"
            + entry_proof.image_definitions(image)
            + f"end {side.title()}\n"
        )
    header = source

    def observe(side, state):
        return heap_entry.observe(images[side], state, FORK, args.replay, 30)

    rows = []
    expected = []
    permit_axioms = []
    for name, state in cases(fixture, entry == "permit", observe):
        high = [observe(side, state) for side in range(2)]
        cuts = [state["gas"] - report[2] for report in high]
        admission = cuts
        if high[0][0] in ("success", "revert") and high[0][:2] == high[1][:2]:
            profile_check = "checkSuccess" if high[0][0] == "success" else "checkRevert"
            admission = [
                terminal_budget(observe, i, state, cuts[i], high[i]) for i in range(2)
            ]
            profile = [
                value for pair in zip(admission, cuts, strict=True) for value in pair
            ]
        else:
            profile_check, profile = None, None
        budgets = {0, state["gas"], *(cut + n for cut in admission for n in (-1, 0, 1))}
        callback_cuts = []
        if name.endswith("-callback-revert"):
            callback_cuts = callback_revert_cuts(images, manifest, state, args.replay)
            budgets.update(cut["entry"] for cut in callback_cuts)
        repayment_cuts = []
        if name.endswith("-false-repayment"):
            repayment_cuts = false_repayment_cuts(images, manifest, state, args.replay)
            budgets.update(cut["entry"] for cut in repayment_cuts)
            entry_proof.require(
                all(result[0] == "revert" and not result[5] for result in high),
                "false repayment must revert and discard the earlier FlashLoan log",
            )
        budgets = sorted(budgets)
        replays = [
            [observe(side, {**state, "gas": gas}) for side in range(2)]
            for gas in budgets
        ]
        source += body(len(rows), state, budgets, entry, profile_check)
        row = {"name": name, "budgets": budgets, "observations": replays}
        if callback_cuts:
            row["callback_gas_cuts"] = callback_cuts
        if repayment_cuts:
            row["token_gas_cuts"] = repayment_cuts
        expected.append(replays)
        if profile is not None:
            key = (
                "success_profile"
                if profile_check == "checkSuccess"
                else "revert_profile"
            )
            row[key] = profile
            expected.append(profile)
            if entry == "permit" and profile_check == "checkSuccess":
                index = len(rows)
                summary, cuts = permit_summary(
                    args, images, manifest, state, high, profile, index
                )
                source += summary
                row["success_cuts"] = cuts
                permit_axioms += [
                    f"Permit{index}.{name}"
                    for name in ("measured", "ordered", "effects")
                ]
        rows.append(row)
        if name == guard:
            guard_state = state
            guard_results = high

    # Extra calls or different child bytecode must never pass the policy.
    if entry == "flashLoan":
        changed = {
            **fixture,
            "accounts": [
                {**account, "code": [0x5A, 0x50, 0]}
                if int(account["address"]) == BORROWER[1]
                else account
                for account in fixture["accounts"]
            ],
        }
        assert all(observe(side, changed)[0] == "success" for side in range(2))
        source += body(len(rows), changed, [fixture["gas"]], entry, "checkSuccess")
        rows.append(
            {
                "name": "outside-policy-borrower",
                "budgets": [fixture["gas"]],
                "observations": [None],
            }
        )
        expected.extend(([None], None))

    axioms = ["Pair.refinement", "SuccessfulPair.refinement", "RevertedPair.refinement"]
    if entry == "permit":
        axioms += [
            "EVM.PermitRefinement.prices",
            "EVM.PermitRefinement.settled",
            "EVM.PermitRefinement.route",
            *permit_axioms,
        ]
    if entry == "flashLoan":
        checked_flow, flow = sample_flow(args, manifest, images, fixture)
        source += checked_flow
        axioms += [
            "SlotCarry.decoded",
            "carriedBefore",
            "carriedAfter",
            "Changed.rejects",
        ]
    source += "".join(f"#print axioms {name}\n" for name in axioms)
    result = entry_proof.lean(output, "DiscoveredRoutes", source, TIMEOUT)
    (output / "routes.log").write_text(result.stdout + result.stderr)
    lines = entry_proof.success(result, contract).splitlines()
    observations, checked_axioms = lines[: -len(axioms)], lines[-len(axioms) :]
    entry_proof.check_axioms(checked_axioms, len(axioms))
    checked = list(map(json.loads, observations))
    entry_proof.require(
        checked == expected, "ABI routes differ from pinned Rust replay"
    )
    print(
        f"{contract} checked {sum(len(row['budgets']) for row in rows)} replay pairs",
        flush=True,
    )

    guard = guard_proof(args, output, header, images, guard_state, guard_results, guard)
    report = {
        "runtime_sha256": [digest(image) for image in images],
        "world_sha256": digest(world_bytes),
        "routes_sha256": digest(source.encode()),
        "soundness_axioms": checked_axioms,
        "guard": guard,
        "replays": rows,
    }
    if entry == "flashLoan":
        report["sample_flow"] = flow
        report["memory_extent"] = extent_check(args, output, header, fixture, observe)
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("worlds", "output", "compiler", "replay"):
        parser.add_argument(
            f"--{flag}", required=True, type=lambda text: Path(text).resolve()
        )
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    semantics = audit.semantics()
    entry_proof.success(build_model(TIMEOUT, "SolarTV"), "SolarTV")
    cases = {
        contract: run_case(args, contract, entry, guard)
        for contract, entry, guard in (
            ("solady-weth", "permit", "expired"),
            ("morpho-blue", "flashLoan", "zero"),
        )
    }
    assert audit.semantics() == semantics
    receipt = {
        "semantics": semantics,
        "compiler_sha256": digest(args.compiler.read_bytes()),
        "replay_sha256": digest(args.replay.read_bytes()),
        "contracts": cases,
    }
    (args.output / "abi-refinement.json").write_text(
        json.dumps(receipt, indent=2) + "\n"
    )


if __name__ == "__main__":
    main()
