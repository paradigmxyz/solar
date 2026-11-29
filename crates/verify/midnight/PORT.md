# Certora to solar-verify port

## Summary: merged tree, src/Midnight.sol with every area's specs

Branch verify-midnight-liqfix (verifier c39c8fa4: narrowing casts named with their in-range
equation, bvneg in bitvector views, the race's z3(int,nobv) and the main z3 stopping once a racer
has proved; specs 8bc924eb: liquidate stepping stones; see GAPS, "liquidate and supplyCollateral
in the merged tree"), `run.sh src/Midnight.sol -- --jobs 2 --timeout 60000` (583 tags on
Midnight.sol), shared 32-CPU box at load 10-18, z3 only: **45 of 45 functions verified**, 8.7 min
wall (524 s), 17 min summed function time; a second run: 45 of 45, 7.7 min wall (462 s).

| Function | Status | Wall (run 1) | Notes |
|---|---|---|---|
| withdrawCollateral | ✔ | 3.9 min | |
| liquidate | ✔ | 3.4 min | was unknown after 20 min with 5 open (the bitmap loop invariant, withdrawable == acctW + repaidUnits, lossFactor >= aLf, the loss-factor iff total-units drop, the liqFrameId total-units frame) |
| supplyCollateral | ✔ | 2.2 min | collateral == aColl + assets now 0.5-0.8 s on every z3 seed (was 11 s to over 60 s by seed) |
| take | ✔ | 2.1 min | |
| flashLoan, withdraw, isHealthy, repay, updatePosition | ✔ | 17-28 s each | |
| claimContinuousFee, touchMarket, setters, claimSettlementFee, multicall | ✔ | 8-15 s each | |
| getters, updatePositionView, the rest | ✔ | under 13 s each | |

Alt trees on the same binary and specs: alt/acct MidnightAcct.liquidate ✔ 164 s (was 244 s),
alt/liq MidnightLiq.liquidate ✔ 96 s (was 133 s), alt/liq-nodebt-liq MidnightNoDebt.liquidate ✔
70 s. Wrong variants, each alone in a copy of the tree (one fails, nothing else does): the loop
steps `i == collateralIndex + 1`, the bad debt without its floor, `clearBit(...) == 1`;
`lossFactor > aLf` before the seizing branch; `withdrawable == acctW + repaidUnits + 1`; and
supplyCollateral's `collateral == aColl + assets + 1`: each the only failed obligation of its
function (unknown, never proved).

### Before: round 4

Binary 9f6b343c (verify-midnight-gaps, round 4: early race for nonlinear goals, 3 s grounded
first try with the rest beside the race, frame strengthening in refutation), `run.sh
src/Midnight.sol -- --jobs 2 --timeout 60000` on the tree of bbd9b14b (578 tags on Midnight.sol),
shared 4-CPU box at load 1-4, z3 only (no cvc5 or bitwuzla on PATH): 26.4 min wall (1585 s), 40
min summed function time. 43 of 45 functions verified, none refuted, none unsupported.

| Function | Status | Wall | Open obligations |
|---|---|---|---|
| liquidate | unknown | 20.1 min | 5: the bitmap loop invariant (1042), withdrawable == acctW + repaidUnits (1155), lossFactor >= aLf (1158), the loss-factor iff total-units drop (1165), liqFrameId == id ==> totalUnits == liqSnapTotal - badDebt (1207) |
| supplyCollateral | unknown | 3.6 min | 1: collateral == aColl + assets (956), unknown at 60 s; it verifies in other runs (250-293 s) and its checks swing with z3's seed and the load (GAPS round 4) |
| withdrawCollateral | ✔ | 5.1 min | |
| take | ✔ | 3.4 min | |
| flashLoan, isHealthy, enableLiquidationCursor, repay, withdraw | ✔ | 30-43 s each | |
| claimContinuousFee, updatePosition, touchMarket, multicall | ✔ | 15-27 s each | |
| setters, claimSettlementFee, updatePositionView, getters | ✔ | 4-19 s each | |
| constructor | ✔ | 0.1 s | |

The same binary on the tree of 5a1d59ce (before 911c0663 gave Midnight.liquidate the liq mulDiv
lemmas), load 4-9: 46.9 min wall, 43 of 45 verified; liquidate unknown 39.7 min with 14
obligations (the lif bound and 8 rounding asserts its lemmas now close, and the 5 above at
lines 1041-1205), supplyCollateral unknown 4.4 min (the same assert), withdrawCollateral ✔
8.3 min, take ✔ 4.8 min, withdraw ✔ 34 s, updatePosition ✔ 26 s.

Round 3 (binary 607de47a, tree of 16c2e74f, load 6-10): 63 min wall, 40 of 44 verified: take no
result (> 45 min), liquidate unknown 41 min (13 open), supplyCollateral unknown 12.2 min,
withdraw unknown 11.3 min, updatePosition unknown 2.6 min, withdrawCollateral ✔ 17 min.

Round 2 (binary 7a2a3254, same command): 69.5 min wall, 41 of 45 verified; take stopped at 69
min, liquidate unknown 41.5 min, withdraw unknown 7.5 min, updatePosition 1 unknown 2.1 min,
supplyCollateral ✔ 4.9 min, withdrawCollateral ✔ 3.8 min. The load was higher this round for the
collateral functions (supplyCollateral and withdrawCollateral share the box with two porters'
take and liquidate runs); verdicts other than supplyCollateral's load-bound unknown are unchanged.

Auth specs alone on the same binary (AuthHarness, one function at a time): every function ✔,
take 475 s, liquidate 476 s, withdraw 49 s, updatePosition 23 s on 8d740b04 (see the auth section).
| take | ✔ (acct round 3, --timeout 180000) | 519 s | was unknown, stopped at 69 min; tickToPrice's contract now opaque (Math.spec), acct steps |
| liquidate | unknown | 41.5 min | liq-area asserts (LiquidationProfitability lif bounds); its acct asserts all prove in the acct tree (592 s) |
| withdraw | ✔ (acct round 3) | 77 s | was 4 unknown in 7.5 min |
| updatePosition | ✔ (acct round 3) | 48 s | was 1 unknown (lastLossFactor == MAX ==> credit == 0) |
| supplyCollateral | ✔ | 4.9 min | |
| withdrawCollateral | ✔ | 3.8 min | |
| repay | ✔ | 49 s | |
| flashLoan | ✔ | 34 s | |
| claimContinuousFee | ✔ | 29 s | |
| isHealthy | ✔ | 26 s | |
| touchMarket | ✔ | 12 s | |
| multicall | ✔ | 11 s | (did not finish in 67 min before 4d935d3e) |
| settlementFee, setters, updatePositionView, claimSettlementFee | ✔ | 2-7 s each | |
| 18 getters | ✔ | 2.3 s each | |
| setConfigurator, setTickSpacingSetter, setFeeSetter, setFeeClaimer, setIsAuthorized, constructor | ✔ | < 0.5 s each | |

Before round 2 (binary 738344c5 plus check_invs): withdraw was unsupported in this run;
AuthHarness.withdraw ran over 25 min with 16 obligations unknown, updatePosition over 30 min,
multicall did not finish, and a single Houdini side query cost 0.5 s (225 of them in withdraw).


| Certora spec | Rule / invariant | Status | Where | Notes |
|---|---|---|---|---|

## calls (Reentrancy, ReentrancyView, ExternalCalls, Reverts, OnlyExplicitPayerCanLoseTokens, Ratification, EmptyOffer, OfferTreeMembership, OfferTreeWellFormed, NoDivisionByZero, NoMultiplicationOverflow)

Specs: specs/Ratification.spec, specs/EmptyOffer.spec, specs/OnlyExplicitPayer.spec (shared tree); alt/Reverts.spec,
alt/ExternalCalls.spec, alt/Reentrancy.spec, alt/NoDivisionByZero.spec, alt/NoMultiplicationOverflow.spec,
alt/OfferTree.spec, alt/Wrong.spec (own trees, run with run-alt.sh NAME -- --only C.fn: Certora gives these confs
their own summaries and ghost knobs, which must not reach the shared tree). Knobs are the opaque functions of
harness/CallsKnobs.sol: every proof holds for all their values, and unlike contract ghosts they keep their
value across external calls. Harnesses: harness/OfferTree.sol (Certora's, imports rebased),
harness/OfferTreeMembership.sol, harness/CallsMidnight.sol, harness/CallsMidnightMath.sol, harness/CallsBitLemmas.sol, harness/CallsNmoLemmas.sol.

Times are solar-verify wall times on the shared 4-CPU box (six agents running), --timeout 30000-60000 per
obligation, one function per run, binary of 23:48. Certora: optimistic_loop with loop_iter 2 (Reverts,
ExternalCalls, payer, Ratification, EmptyOffer, NoMultiplicationOverflow), 3 (NoDivisionByZero), 4 (OfferTree),
5 (Reentrancy); smt_timeout 7200 for ReentrancyView, Ratification, NoDivisionByZero. solar-verify's loops are
unbounded and multicall is kept (its delegatecall is a reentrant external call).

Re-run on 7a2a3254 (after a8823b60's fix of c.f() on an interface-typed value resolving to a same-named
library function): no Midnight call site is affected (in src/ only periphery SafeApproveLib's safeApprove and
forceApproveMax share a name with an interface function), and every proved rule with external calls was re-run and
holds: ExternalCalls (all entry points, 0.2-160 s), Reentrancy/ReentrancyView (0.1-25 s), NoMultiplicationOverflow,
NoDivisionByZero (3-54 s), CallsShared (take 32 s, liquidate 47 s, repay 1 s) and Reverts (1-5 s each; take 108 s at
--timeout 120000, unknown at 60000). Two needed help: liquidateCalls (loop invariants, below) and Reverts take (timeout).

Non-vacuity (alt/Wrong*.spec; each must fail): counting "withdraw calls the loan token twice" fails with a counterexample, the take (+3) and flashLoan (+1 per token) variants are unknown; the Reverts oracle variants (no debt guard, zero oracle in place of the reverting one) are unknown; withdraw "pulls nothing => survives a reverting transferFrom" and
"no CALL at all" fail (the second with a counterexample); repay "never sends" and "payer is msg.sender" fail with
counterexamples; flashLoan "transfer revert stops it for any tokens length" fails (empty tokens); claimContinuousFee
"pulls" fails; supplyCollateral's activation assert without its guard is unknown (weak). Ratification: wrong
invariant (nobody authorizes address 0) fails on setIsAuthorized with a counterexample.

| Certora spec | Rule / invariant | Status | Where | Notes |
|---|---|---|---|---|
| Ratification | addressZeroCantAuthorize | ✔ | specs/Ratification.spec (contract invariant) | setIsAuthorized, the only writer of isAuthorized, 0.04 s; checked at every exit and before every external call of every function in shared-tree runs (repay 109 s with all areas' specs). Certora assumes msg.sender != 0; solar-verify's model has it. |
| Ratification | takeRequiresMakerConsent | ✔ | specs/Ratification.spec (take ensures) | old(isAuthorized[maker][ratifier]); take 51 s and liquidate 62 s in alt/CallsShared.spec (this area's shared specs alone: take times out at 1200 s with every area's specs applied); wrong variants on take (maxUnits == 0, swapped authorization, payer == msg.sender) are not proved (unknown at 30 s, alt/WrongTake.spec). |
| Ratification | takeRequiresNonZeroMaker | ✔ | specs/Ratification.spec (take ensures) | From the invariant (proved, not required). |
| EmptyOffer | emptyOfferCantBeTaken | ✔ | specs/EmptyOffer.spec (take ensures) | No normal return when every field of the offer is zero; without Certora's block.timestamp > 0. |
| OfferTreeWellFormed | zeroIsEmpty | ✔ | harness/OfferTree.sol (contract invariant) | Every function (newLeaf 2.6 s, newInternalNode 2.4 s, the rest 2-11 s). |
| OfferTreeWellFormed | wellFormed | ✔ changed form | harness/OfferTree.sol (forall id :: wf(id)), alt/OfferTree.spec | wf is isWellFormed as one expression, proved equal. Unbounded (Certora: loop_iter 4). Every function preserves it; newLeaf (alt/OfferTree.spec) needs HashLib.hashMarket's two calls to agree: since 14f02c10 solar-verify links calls of a deterministic pure function of memory values (hashMarket's new array and its assembly hash of the array's words included), so no trusted contract is needed (newLeaf 21 obligations, a few seconds). Wrong variant (an extra assert on the new leaf's maker) is not proved. |
| OfferTreeMembership | membershipSoundness | ✔ changed form | harness/OfferTreeMembership.sol, alt/OfferTree.spec | Over HashLib.hashOffer's 15-word pre-image (hashOffer is keccak256 of it, so this implies Certora's rule). Unbounded (Certora: loop_iter 4): HashLib.isLeaf's loop invariant !node(leafHash) ==> !node(currentHash) over OfferTree's storage, with the wellFormed invariant instantiated at the new hash and its children by asserts at the end of the loop body. 64 s. Wrong variant (an extra assert tree[leafId].left != 0) is not proved (unknown at 60 s). |
| OnlyExplicitPayerCanLoseTokens | takeOnlyExplicitPayer | ✔ | specs/OnlyExplicitPayer.spec | Allowlist asserted at both safeTransferFrom statements of take: msg.sender when !buy and no buyer callback, the buyer callback (past the require on its CALLBACK_SUCCESS), the maker when buy and no buyer callback. |
| OnlyExplicitPayerCanLoseTokens | otherEntryPointsOnlyPullFromCaller | ✔ | specs/OnlyExplicitPayer.spec | repay (109 s, shared tree) and liquidate (62 s, alt/CallsShared.spec) assert the pull is from msg.sender or the callback past the require on its answer; supplyCollateral pulls from msg.sender and flashLoan from callback after the require on its answer (syntactic). Each callback interface is called at one statement of its own function (Certora's "callbacks only called by their function"). |
| Reverts | oracleRevertCausesLiquidateRevert | ✔ changed form | alt/Reverts.spec, harness/CallsMidnightReverts.sol | Reverting oracle = assumption after each price() that the oracle is not CallsKnobs.revertingOracle(); claim at a knob index K (Certora's revertingCollateralIndex, a rule parameter), for any of the 128 bits (Certora: loop_iter 2). Bits are CallsBitLemmas.bitOf (Certora's getBit, opaque); the loop step uses clearBitKeeps (proved, 11.6 s) and bitOfZero by @custom:use; mulDiv opaque (Math.spec) with MulDivLemmas' zero and argument-below-denominator lemmas. liquidate 326 s (all its Reverts obligations). |
| Reverts | oracleRevertCausesCollatActivationRevert | ✔ | alt/Reverts.spec, harness/CallsMidnightReverts.sol (supplyCollateral assert) | supplyCollateral 111 s. |
| Reverts | oracleRevertCausesWithdrawCollateralRevert | ✔ | alt/Reverts.spec, harness/CallsMidnightReverts.sol | With debt, past the health check bit K's oracle is not the reverting one, and K != collateralIndex keeps its bit (revBitmap0 snapshot). withdrawCollateral 111 s. |
| Reverts | oracleRevertCausesIsHealthyRevert | ✔ | alt/Reverts.spec, harness/CallsMidnightReverts.sol (isHealthy ensures) | isHealthy 17 s. |
| Reverts | oracleRevertPreventsTakeWhenSellerHasDebt | ✔ changed form | alt/Reverts.spec, harness/CallsMidnightReverts.sol (take assert at return) | Certora's callbacks are pure; here they reenter, so the claim is about the seller's bitmap at the final health check. !wasLocked is Certora's !liquidationLocked before take. take 171 s. |
| Reverts | oracleZeroCausesLiquidateWithRepaidRevert | ✔ | alt/Reverts.spec, harness/CallsMidnightReverts.sol (liquidate ensures) | liquidate 326 s. |
| Reverts | oracleZeroCausesIsHealthyReturnFalse | ✔ | alt/Reverts.spec, harness/CallsMidnightReverts.sol (isHealthy ensures) | Without Certora's bitmap != 0. isHealthy 17 s. |
| Reverts | oracleZeroPreventsWithdrawCollateralWhenBorrowerHasDebt | ✔ | alt/Reverts.spec, harness/CallsMidnightReverts.sol | Without Certora's bitmap != 0. withdrawCollateral 111 s. |
| Reverts | oracleZeroPreventsTakeWhenSellerHasDebt | ✔ changed form | alt/Reverts.spec, harness/CallsMidnightReverts.sol | As oracleRevertPreventsTakeWhenSellerHasDebt. take 171 s. |
| Reverts | enterGateBlocksCreditIncrease | ✔ changed form | alt/Reverts.spec, harness/CallsMidnightReverts.sol (take assert before callbacks) | Gate refusal = IEnterGate interface ensures under the knob. Per frame: the buyer's and seller's credit (the only positions take writes) did not grow when take's writes are done, before its callbacks (Certora: after take, callbacks pure). take 171 s. |
| Reverts | enterGateBlocksDebtIncrease | ✔ changed form | alt/Reverts.spec, harness/CallsMidnightReverts.sol | As above, for debt. |
| Reverts | liquidatorGateBlocksLiquidation | ✔ | alt/Reverts.spec, harness/CallsMidnightReverts.sol (liquidate ensures) | liquidate 326 s. |
| Reverts | transferFromRevertPropagation | ✔ | alt/Reverts.spec, harness/CallsMidnightReverts.sol | Reverting transferFrom = assumption at SafeTransferLib.safeTransferFrom's call. take 171 s, repay 113 s, supplyCollateral 111 s, liquidate 326 s. |
| Reverts | transferFromRevertPropagationFlashLoan | ✔ | alt/Reverts.spec, harness/CallsMidnightReverts.sol | flashLoan 267 s (loop invariants i == 0 \|\| !knob on both loops). |
| Reverts | transferRevertPropagation | ✔ | alt/Reverts.spec, harness/CallsMidnightReverts.sol | withdraw 112 s, withdrawCollateral 111 s, claimSettlementFee 2 s, claimContinuousFee 112 s, liquidate 326 s. |
| Reverts | transferRevertPropagationFlashLoan | ✔ | alt/Reverts.spec, harness/CallsMidnightReverts.sol | flashLoan 267 s. |
| Reverts | callbackRevertOrBadReturnCausesRepayRevert | ✔ | alt/Reverts.spec, harness/CallsMidnightReverts.sol | Bad answer = callback interface ensures under the knob (CALLBACK_SUCCESS is now one constant in code and specs); a reverting callback reverts the caller by the language (no try). repay 113 s. |
| Reverts | callbackRevertOrBadReturnCausesLiquidateRevert | ✔ | alt/Reverts.spec, harness/CallsMidnightReverts.sol | Bad answer = callback interface ensures under the knob (CALLBACK_SUCCESS is now one constant in code and specs); a reverting callback reverts the caller by the language (no try). liquidate 326 s. |
| Reverts | callbackRevertOrBadReturnCausesFlashLoanRevert | ✔ | alt/Reverts.spec, harness/CallsMidnightReverts.sol | Bad answer = callback interface ensures under the knob (CALLBACK_SUCCESS is now one constant in code and specs); a reverting callback reverts the caller by the language (no try). flashLoan 267 s; for any tokens length (Certora: nonempty). |
| Reverts | callbackRevertOrBadReturnCausesTakeRevert | ✔ | alt/Reverts.spec, harness/CallsMidnightReverts.sol | Bad answer = callback interface ensures under the knob (CALLBACK_SUCCESS is now one constant in code and specs); a reverting callback reverts the caller by the language (no try). take 171 s; unconditional: the ratifier is always called. |
| ExternalCalls | withdrawCalls | ✔ | alt/ExternalCalls.spec | Per-frame counts with frame ghosts (ecCalls at each statement calling SafeTransferLib.safeTransfer/From, one CALL each to token, and at callback statements; ecStatic at view calls), Certora's asserts relative to the frame's entry; ecG proves no CALL outside the counted statements. withdraw 5.2 s. |
| ExternalCalls | takeCalls | ✔ | alt/ExternalCalls.spec | Certora's distinctness requires; loan token +2, each nonzero callback +1, no call to 0 or elsewhere, ratifier view-called, views only to ratifier, enter gate, oracles. take 8.9 s. |
| ExternalCalls | repayCalls | ✔ | alt/ExternalCalls.spec | repay 2.1 s. |
| ExternalCalls | supplyCollateralCalls | ✔ | alt/ExternalCalls.spec | View call to the oracle iff the supply activates the collateral. supplyCollateral 10 s. |
| ExternalCalls | withdrawCollateralCalls | ✔ | alt/ExternalCalls.spec | withdrawCollateral 5.6 s. |
| ExternalCalls | liquidateCalls | ✔ | alt/ExternalCalls.spec | liquidate 45 s (7a2a3254), with hand loop invariants on the price loop (ecCalls, ecDelegate unchanged; changed view calls only to the gate or an oracle); without them unknown at 60 s on 7a2a3254 (49 s before). |
| ExternalCalls | flashLoanCalls | ✔ | alt/ExternalCalls.spec | Each token twice, the callback once, nothing else, for any number of tokens (Certora: loop_iter 2), with Certora's distinctness requires and hand loop invariants on both loops. flashLoan 153 s. |
| ExternalCalls | claimSettlementFeeCalls | ✔ | alt/ExternalCalls.spec | 0.2 s. |
| ExternalCalls | claimContinuousFeeCalls | ✔ | alt/ExternalCalls.spec | 3.4 s. touchMarket's loop gets ecCalls == old(ecCalls) invariants (its havoc would otherwise reach the frame ghosts). |
| ExternalCalls | isHealthyCalls | ✔ | alt/ExternalCalls.spec | No CALL counted; every view call is to one of the market's oracles. 14 s. |
| ExternalCalls | noExternalCall | ✔ | alt/ExternalCalls.spec | The 13 setters (0.14-0.55 s), updatePosition (4.3 s), touchMarket (0.45 s): no CALL, no view call, no delegatecall counted, and ecG unchanged. View functions make no CALL by the type system. |
| ExternalCalls | multicallCalls | ✔ | alt/ExternalCalls.spec | One delegatecall per batched call, no CALL or view call counted in its own frame; loop invariant ecDelegate == old + i. 3.8 s. |
| ExternalCalls | noOtherCall | ✔ | alt/ExternalCalls.spec | With solar-verify's built-in frame counters (3160064f), which count every CALL, STATICCALL, DELEGATECALL, value-carrying CALL and CALLCODE the frame executes, assembly included: every entry point keeps __valuecalls and __callcodes unchanged, every one but multicall keeps __delegatecalls unchanged, and multicall delegatecalls only address(this), once per call (loop invariant). All 26 functions verify at --timeout 60000 (multicall 12 s, flashLoan 274 s, the rest under 25 s); liquidate's run fails only its older liquidateCalls static-call ensures (see GAPS.md round 3). Also withdraw's __calls[loanToken] == old + 1 and nothing else, from the built-in counter alone. Wrong variants (alt/WrongExternalCalls.spec): withdraw's no-CALL and value-call variants fail; multicall's +1 and no-delegatecall variants stay unknown. |
| Reentrancy | reentrancySafe | ✔ changed form | alt/Reentrancy.spec | Every storage write statement of the entry points that CALL, and of touchMarket and _updatePosition (Certora excludes both), asserts no CALL ran before it in the frame (ecG). tExchange excluded as by Certora. Write statements listed by hand (each assignment to a state variable in those functions). claimSettlementFee 0.1 s, claimContinuousFee 2 s, withdraw 9 s, repay 0.6 s, supplyCollateral 15 s, withdrawCollateral 54 s, liquidate 66 s, take 64 s (flashLoan writes nothing). |
| ReentrancyView | reentrancyViewSafe | ✔ changed form | alt/Reentrancy.spec | rvStore/rvStatic track a store and a view call after one at the listed view-call statements (ratifier, enter gate whenever set, oracles, liquidator gate); every write asserts !rvStatic; flags start after touchMarket (excluded as by Certora). After take's callbacks rvStatic is restored (only CALLs ran; their callees' frames are not Midnight's). Same runs as reentrancySafe. |
| NoDivisionByZero | noDivisionByZero | ✔ | alt/NoDivisionByZero.spec | requires d != 0 on UtilsLib.mulDivDown/mulDivUp (opaque, Math.spec's exact contract), proved at every call site of every function but liquidate (Certora's rule filters it out too): take 116 s, withdraw 33 s, updatePosition 36 s, touchMarket 26 s, claimContinuousFee 32 s, updatePositionView 10 s, isHealthy 13 s, withdrawCollateral 42 s, supplyCollateral 26 s, repay 9 s; the other functions call no mulDiv. Unbounded (Certora: loop_iter 3). |
| NoDivisionByZero | noDivisionByZeroLiquidate | ✔ | alt/NoDivisionByZero.spec | liquidate 38 s (7a2a3254), for any number of collaterals (Certora: loop_iter 3). As Certora: liquidated collateral activated (CallsBitLemmas.bitOf, Certora's getBit) with a nonzero price; created-market facts assumed at entry (GAPS "created market facts"); maxLif >= WAD proved, not assumed. The price loop keeps liquidatedCollatPrice > 0 or the bit still set (clearBit opaque, clearBitKeeps and bitOfZero by @custom:use, proved in the same run, 10 s), so the price divisor is nonzero past the loop. Wrong variant (assert false at that mulDivDown, alt/WrongNDBZ.spec) comes back unknown at 30 s, not refuted. |
| NoMultiplicationOverflow | noMultiplicationOverflow | ✔ | alt/NoMultiplicationOverflow.spec | 7a2a3254: touchMarket 3 s, updatePosition 2 s, withdraw 3 s, repay 1 s, supplyCollateral 7 s, withdrawCollateral 4 s, claimContinuousFee 2 s, take 11 s, liquidate 252 s, settlementFee 0.4 s, CallsNmoLemmas.mulLe 0.1 s. Take and liquidate flag each site past their loops separately (nmoTake*, nmoLiq*, asserted one by one; their conjunction is Certora's flag): the earlier single flag was reset by updatePositionView, which take reaches through _updatePosition after its asset sites, so that form could not have caught them. Products bounded by CallsNmoLemmas.mulLe (a <= c && b <= d ==> a * b <= c * d, proved) from later checks on the path; settlementFee <= 65535 * CBP proved; tickToPrice <= WAD trusted (proved in the TickLib run by specs/Math.spec's contract; Certora's boundedTickPrice); take assumes maturity <= uint64 and liquidate maxLif <= 2 * WAD per collateral (both Certora's summaryToId requires; the second is CreatedMarkets' createdMarketsHaveMaxLifAtMostTwoWad at creation, GAPS "created market facts"). Wrong variants (alt/WrongNMO.spec) fail: withdraw's flag right after its mulDivUp, take's buyer flag before the toUint128 checks, liquidate's seized flag before toUint128(repaidUnits), each with a counterexample. Certora's model (mulDiv summaries that do not revert when d != 0, exact when the numerator fits; a flag at each call site whose numerator overflows; collateral * price sites revert); flag asserted false at the end of functions without CALLs and before the first CALL otherwise. As Certora, maturities fit in uint64 and created markets have lltv <= WAD, cursor < WAD (GAPS). |
| NoMultiplicationOverflow | noMultiplicationOverflowIsHealthy | ✔ changed form | alt/NoMultiplicationOverflow.spec | 41 s. requires lltv <= WAD for the market (Certora: id == toId(market)). |
| NoMultiplicationOverflow | noMultiplicationOverflowUpdatePositionView | ✔ changed form | alt/NoMultiplicationOverflow.spec | 0.75 s; maturity <= type(uint64).max assumed as Certora. |

## math

Specs: specs/Math.spec (UtilsLib.mulDivDown/mulDivUp, TickLib.wExp, EcrecoverAuthorizer), harnesses
harness/MulDivLemmas.sol, MulDivRules.sol, ExactMathRules.sol, TickToPriceRules.sol. No
`@custom:assume` or `@custom:trusted` anywhere in this area; the Certora "require ..., see rule X"
steps are proved lemmas applied with `@custom:use`.

### Math libraries (for other areas)

- `UtilsLib.mulDivDown(x, y, d)` / `mulDivUp` are `@custom:opaque` with an exact contract
  (proved against the code in the run of src/libraries/UtilsLib.sol): `result == mulDivDown(x, y, d)`
  (the opaque application), returns iff `d != 0 && x * y <= type(uint256).max` (mulDivUp:
  `x * y + (d - 1) <= type(uint256).max`; ensures + succeeds-if). In specs the application is
  uninterpreted: reason about it with the lemmas below.
- harness/MulDivLemmas.sol, library `MulDivLemmas`, all `@custom:broadcast` and proved:
  - `mulDivDownDef`, `mulDivUpDef` (group `MulDivDef`): the definitions, `floor(x * y / d)` and
    `floor((x * y + d - 1) / d)`, where the call returns. Using these makes mulDiv transparent.
  - the 42 axioms of Certora's MulDivAxioms.spec plus `axiomMathMulDivDownRoundsDownMultiply` and
    `...MultiplySymm` (SumOfCreditsAxiomatic), under Certora's names (group `MulDivAxioms`), over
    UtilsLib's own functions. Each requires `d != 0` and the numerator of every application it names
    to fit in uint256 (always true of an application a returning call produced); the guards
    `a >= 0` etc. are implied by uint256. Lemmas over two applications trigger on both.
  - `axiomMathMulDivCeilLeOfMulGe(a, b, d, bound)` is not a broadcast lemma (`bound` is in no
    application, so nothing can trigger it): apply it with `@custom:use MulDivLemmas.axiomMathMulDivCeilLeOfMulGe(a, b, d, bound)`.
  - Use: `import {MulDivLemmas} from "./MulDivLemmas.sol";` in a harness, then
    `@custom:broadcast-use MulDivLemmas.MulDivAxioms` (or single lemmas, or `MulDivLemmas.MulDivDef`)
    on the contract or function. A broadcast lemma is proved in every run that uses it.
- Other Certora specs state ghost mulDiv axioms inline; each is one of the lemmas above:
  CollateralBitmap, NetCredit, OnlyAuthorizedCanChangeUpdatedValues, Reverts, SplitPreservesAccounting
  (ZeroA/ZeroB, Identity, ArgumentLesserThanDenominator*, ResidualBound), LiquidationBoundedByLIF and
  LiquidationProfitability (RoundsDown, TightBound, RoundsUp, UpTightBound, UpUpperBound: `U * d < a * b + d`),
  SplitDoesNotPunishMakerOrFavorTaker (AddDownDown + AddDownDownTight, AddUpUp + AddUpUpTight),
  ContinuousFeeReverts (no overflow for a, b < 2^128: UtilsLib's exact contract).
- `TickLib.wExp(x)` has an exact contract: requires `|x| <= 1e20` (tickToPrice passes `|x| <= 1.69e19`),
  ensures the result is Certora's formula (`expR * 2^q`, or `1e36 / wExp(-x)` for x < 0; macros
  `MATH_W` etc. in specs/Math.spec) and `result <= 2^206`.
- `TickLib.tickToPrice(tick)` has an exact contract (proved in the run of src/libraries/TickLib.sol):
  returns only for `tick <= 6744`, `result == TickPriceSpec.priceOf(tick)` (harness/TickPriceSpec.sol: opaque,
  unbounded, body `MATH_PRICEOFW(MATH_W(MATH_TARG(tick)))`; reveal it where the formula is needed, as
  TickToPriceRules.tickToPriceOf/tickToPriceIn do; acct round 3, so take's queries no longer carry the
  formula), `tick == 0 ==> result == 0`, `tick == 6744 ==> result == 1e18`, `result % 1e11 == 0` and
  `result <= 1e18` (Certora's tickToPriceAtMostWad, which TakeAmountsLibInvertibility assumes), and
  succeeds-if `tick <= 6744`; wExp has `@custom:decreases x < 0 ? 1 : 0` and succeeds-if `|x| <= 1e20`.
- `TickToPriceRules.tickToPriceMonoB(t1, t2)` (broadcast): `t1 <= t2 <= 6744 ==> TickLib.tickToPrice(t1) <= TickLib.tickToPrice(t2)`
  over the spec application, for other areas' tickToPrice reasoning.
- UtilsLib.min and zeroFloorSub get their contracts in specs/LiquidationProfitability.spec (liq area).

### Rules

| Certora spec | Rule / invariant | Status | Where | Notes |
|---|---|---|---|---|
| MulDiv | mulDivZero | ✔ proved | harness/MulDivRules.sol `mulDivZero` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivMonotoneA | ✔ proved | harness/MulDivRules.sol `mulDivMonotoneA` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivMonotoneB | ✔ proved | harness/MulDivRules.sol `mulDivMonotoneB` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivMonotoneD | ✔ proved | harness/MulDivRules.sol `mulDivMonotoneD` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivLipschitzA | ✔ proved | harness/MulDivRules.sol `mulDivLipschitzA` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivLipschitzB | ✔ proved | harness/MulDivRules.sol `mulDivLipschitzB` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivAddDownDown | ✔ proved | harness/MulDivRules.sol `mulDivAddDownDown` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivAddDownDownTight | ✔ proved | harness/MulDivRules.sol `mulDivAddDownDownTight` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivAddUpUp | ✔ proved | harness/MulDivRules.sol `mulDivAddUpUp` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivAddUpUpTight | ✔ proved | harness/MulDivRules.sol `mulDivAddUpUpTight` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivAddDownUp | ✔ proved | harness/MulDivRules.sol `mulDivAddDownUp` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivAddUpDown | ✔ proved | harness/MulDivRules.sol `mulDivAddUpDown` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivCommutative | ✔ proved | harness/MulDivRules.sol `mulDivCommutative` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivDownUpComposition | ✔ proved | harness/MulDivRules.sol `mulDivDownUpComposition` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivInverseDownUp | ✔ proved | harness/MulDivRules.sol `mulDivInverseDownUp` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivInverseUpDown | ✔ proved | harness/MulDivRules.sol `mulDivInverseUpDown` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivArgumentLesserThanDenominator | ✔ proved | harness/MulDivRules.sol `mulDivArgumentLesserThanDenominator` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivIdentity | ✔ proved | harness/MulDivRules.sol `mulDivIdentity` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivDownRoundsDown | ✔ proved | harness/MulDivRules.sol `mulDivDownRoundsDown` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivDownTightBound | ✔ proved | harness/MulDivRules.sol `mulDivDownTightBound` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivUpRoundsUp | ✔ proved | harness/MulDivRules.sol `mulDivUpRoundsUp` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivUpGeqMulDivDown | ✔ proved | harness/MulDivRules.sol `mulDivUpGeqMulDivDown` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivUpTightBound | ✔ proved | harness/MulDivRules.sol `mulDivUpTightBound` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivUpUpperBound | ✔ proved | harness/MulDivRules.sol `mulDivUpUpperBound` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivCeilLeOfMulGe | ✔ proved | harness/MulDivRules.sol `mulDivCeilLeOfMulGe` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mulDivResidualBound | ✔ proved | harness/MulDivRules.sol `mulDivResidualBound` | code calls through UtilsLib's contract; a reverting call ends the path, as in the Certora rule |
| MulDiv | mathMulDivZero | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivZero` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivMonotoneA | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivMonotoneA` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivMonotoneB | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivMonotoneB` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivMonotoneD | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivMonotoneD` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivMonotoneBD | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivMonotoneBD` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivLipschitzA | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivLipschitzA` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivLipschitzB | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivLipschitzB` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivAddDownDown | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivAddDownDown` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivAddDownDownTight | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivAddDownDownTight` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivAddUpUp | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivAddUpUp` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivAddUpUpTight | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivAddUpUpTight` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivAddDownUp | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivAddDownUp` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivAddUpDown | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivAddUpDown` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivCommutative | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivCommutative` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivDownUpComposition | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivDownUpComposition` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivInverseDownUp | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivInverseDownUp` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivInverseUpDown | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivInverseUpDown` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivArgumentLesserThanDenominator | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivArgumentLesserThanDenominator` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivIdentity | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivIdentity` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivDownRoundsDown | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivDownRoundsDown` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivDownTightBound | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivDownTightBound` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivUpRoundsUp | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivUpRoundsUp` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivUpGeqMulDivDown | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivUpGeqMulDivDown` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivUpTightBound | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivUpTightBound` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivUpUpperBound | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivUpUpperBound` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivCeilLeOfMulGe | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivCeilLeOfMulGe` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mathMulDivResidualBound | ✔ proved (int256 domain) | harness/MulDivRules.sol `mathMulDivResidualBound` | ensures over int256 arguments (Certora: mathint); mathMulDivDown/Up are Certora's definitions in unbounded spec arithmetic |
| MulDiv | mulDivEqMathMulDiv | ✔ proved | harness/MulDivRules.sol `mulDivEqMathMulDiv` | code calls through UtilsLib's contract |
| MulDiv | mulDivDownReverts | ✔ proved | harness/MulDivRules.sol `mulDivDownReverts` | returns iff the condition fails: ensures (returns only then) + succeeds-if (returns then); through UtilsLib's contract, itself proved against the code |
| MulDiv | mulDivUpReverts | ✔ proved | harness/MulDivRules.sol `mulDivUpReverts` | returns iff the condition fails: ensures (returns only then) + succeeds-if (returns then); through UtilsLib's contract, itself proved against the code |
| MulDivAxioms | all 42 `axiomMath*` definitions | ✔ proved | harness/MulDivLemmas.sol (same names) | Certora assumes them as ghost axioms; here broadcast lemmas over UtilsLib's functions, requiring d != 0 and fitting numerators |
| SumOfCreditsAxiomatic | axiomMathMulDivDownRoundsDownMultiply, ...MultiplySymm | ✔ proved | harness/MulDivLemmas.sol | `multiply(x, y)` read as `x * y` |
| ExactMath | lifTimesLltvIsLessThanOrEqualToOne | ✔ proved | harness/ExactMathRules.sol | runs maxLif's code; requires as in Certora |
| ExactMath | maxLifIsAtLeastWad | ✔ proved | harness/ExactMathRules.sol | |
| ExactMath | mulDivLifLLTV | ✔ proved | harness/ExactMathRules.sol | |
| ExactMath | maxRepaidImprecisionFactorIsAtMostOneThousand | ✔ proved | harness/ExactMathRules.sol | pure arithmetic; requires as in Certora |
| TickToPrice | wExpCasting | ✔ proved | harness/TickToPriceRules.sol | |
| TickToPrice | cvlMaxInputIsMaxInput | ✔ proved | harness/TickToPriceRules.sol | |
| TickToPrice | maxOutputIsWExpOfMaxInput | ✔ proved | harness/TickToPriceRules.sol | through wExp's exact contract, itself proved against the code |
| TickToPrice | wExpOutputBound | ✔ proved (stronger) | harness/TickToPriceRules.sol | Certora requires wExp(input) <= wExp(maxInput); here proved by wMono (wExp non-decreasing on [-maxInput, maxInput], by induction on wStep in an unbounded loop) |
| TickToPrice | wExpIsMonotonicOnNegativeRange | ✔ proved | harness/TickToPriceRules.sol | |
| TickToPrice | expRIsMonotonicWithinSegment | ✔ proved | harness/TickToPriceRules.sol | via expRCore (case split on the sign of r) |
| TickToPrice | qIncreasesByZeroOrOne | ✔ proved | harness/TickToPriceRules.sol | |
| TickToPrice | wExpIsMonotonicOnPositiveRangeWhenQStays | ✔ proved (stronger) | harness/TickToPriceRules.sol | Certora requires expR(x) <= expR(x + 1); here proved (expRIsMonotonicWithinSegment) |
| TickToPrice | wExpIsMonotonicOnPositiveRangeWhenQJumps | ✔ proved | harness/TickToPriceRules.sol | |
| TickToPrice | cvlMaxTickIsMaxTick | ✔ proved | harness/TickToPriceRules.sol | |
| TickToPrice | tickToPriceIsZeroAtZero | ✔ proved | harness/TickToPriceRules.sol | |
| TickToPrice | tickToPriceIsOneAtMaxTick | ✔ proved | harness/TickToPriceRules.sol | |
| TickToPrice | tickToPriceUsesPriceRoundingStep | ✔ proved | harness/TickToPriceRules.sol | |
| TickToPrice | tickToPriceAtMostWad | ✔ proved | harness/TickToPriceRules.sol | |
| TickToPriceIsMonotonic | tickToPriceIsMonotonic | ✔ proved (stronger) | harness/TickToPriceRules.sol | Certora summarizes wExp by a ghost with a monotonicity axiom (and requires wExp(maxInput) == maxOutput); here tickToPrice's code runs with wExp's proved contract, and monotonicity comes from wMono (proved) and divHalfDownAntitone/priceOfWAntitone (rounding half down is monotone) |
| PriceToTick | priceToTickIsMonotonic | ✔ proved (stronger) | harness/PriceToTickRules.sol | priceToTick's code runs with its binary search proved for any number of iterations (loop invariants over tickToPrice(t) in specs/Math.spec; Certora unrolls 14 times); tickToPrice through its proved contract. Certora's two ghost axioms (monotone, 1e18 at MAX_TICK) are the proved broadcast lemma tickToPriceMonoB and a call tickToPrice(6744), both over tickToPrice's spec application, which every returning call equals (pure-call linking). Needs verifier 3cd0b21c (linking through custom errors, function-level decreases on wExp). Wrong variant (strict) has a counterexample |
| PriceToTick | priceToTickReturnsATickWithGreaterThanOrEqualPrice | ✔ proved (stronger) | harness/PriceToTickRules.sol | as above; wrong variant (p > price) has a counterexample |
| PriceToTick | priceToTickReturnsLowestMultipleOfSpacing | ✔ proved (stronger) | harness/PriceToTickRules.sol | as above; Certora's assert_uint256(tick - spacing) is asserted (tick >= spacing) |
| PriceToTick | priceToTickRoundTrip | ✔ proved (stronger) | harness/PriceToTickRules.sol | as above; wrong variant (recovered < tick) has a counterexample |
| TakeAmountsLibInvertibility | buyerAssetsReachable | ✔ proved (changed form) | harness/TakeAmountsRules.sol | runs TakeAmountsLib.buyerAssetsToUnits, reads the same settlement fee through the same view call (now tied to the library's own call, verifier c120ec91) and tickToPrice through its contract, then replays take's price and asset computation (Midnight.take lines 347-353) on the returned units: buyerAssets == target. Changed form: the replay is a copy of take's lines, not take's code (Certora runs take, assumes the fee match with DISPATCHER and mulDiv as ghost axioms). 47 s at --timeout 120000. Wrong variant (target + 1) not proved |
| TakeAmountsLibInvertibility | sellerAssetsReachable | ✔ proved (changed form) | harness/TakeAmountsRules.sol | as above, sellerAssets == target; 4 min in the full-file run at --timeout 60000 |
| EcrecoverAuthorizer | effects | ✔ proved (changed form) | specs/Math.spec, EcrecoverAuthorizer.setIsAuthorized | nonce[authorizer] == old + 1 and every other nonce unchanged, asserted just before the call to Midnight.setIsAuthorized, where this frame's effects are complete: that call may reenter (Certora links Midnight's code, which does not) |
| EcrecoverAuthorizer | requiredConditions | ✔ proved (changed form) | specs/Math.spec | ensures block.timestamp <= deadline and authorization.nonce == old(nonce[authorizer]) (so a second call with the same nonce reverts once the nonce moved); the nonce moves to old + 1 by the call to Midnight (see effects) |

Non-vacuity: for every file, deliberately wrong variants (reversed or strict inequalities, off-by-one
constants, a dropped fit requirement, a strict deadline, nonce + 2) were run and none was proved:
counterexamples for MulDivLemmas (5), MulDivRules (5), ExactMathRules (4), TickToPrice maxOutput and
negative-range strict, tickToPriceIsMonotonic strict; unknown (not proved) for tickToPriceAtMostWad strict, expRCore strict, wMono
reversed and the three EcrecoverAuthorizer variants.

Timings (this machine, solar-verify of 23:48 on Nov 28, --jobs 1, --timeout 60000, wall per run.sh
invocation including apply_specs): UtilsLib.mulDivDown/Up 3 s each; MulDivLemmas 46 lemmas 11 s;
MulDivRules 59 functions 47 s; ExactMathRules 4 s; TickLib.wExp contract 122 s; TickLib.tickToPrice contract 98 s; TickToPriceRules
40 functions 5.5 min (slowest: tickToPriceOf 48 s, wPosStepJumps 23 s with its hints,
tickToPriceAtMostWad 22 s); EcrecoverAuthorizer.setIsAuthorized 8 s. Re-run after merging origin/verify-midnight at 7634e50d
(all green): whole src/libraries/TickLib.sol run 473 s (wExp 153 s, tickToPrice 183 s, priceToTick
126 s, --timeout 120000), TickToPriceRules 362 s, MulDivRules 41 s, MulDivLemmas 30 s. Certora confs: MulDiv loop_iter 2,
-timeout 3600; ExactMath smt_timeout 7200 x 10 seeds; TickToPrice smt_timeout 3600 x 3 seeds;
EcrecoverAuthorizer loop_iter 2, optimistic hashing, smt_timeout 7200 x 5 seeds.
## Health and liquidation (area: liq)

**Round 4 (binary 8d740b04): 24 of 24 Certora rules ✔** (Healthiness 6/6, Liquidate 1/1, LiquidationProfitability 2/2, LiquidationBoundedByLIF 2/2, RealizableBadDebt 3/3, RealizableBadDebtLiquidate 2/2, NoDebtWithoutCollateral(+NativeECF) 3/3, CollateralBitmap 3/3, MaxRepaidHealthy 1/1, PostDropRealizableBadDebt 1/1). The six bitmap-sum rules rest on harness/LiqSeize.sol (one liquidation's or supply's effect on LiqSpec.sum, and the mulDiv chains Certora gives as hints, each proved in isolation) and run in their own trees, --jobs 1 --timeout 120000 on the shared box at load 4-6:

| Run | Result | Wall |
|---|---|---|
| alt/liq-seize.spec, harness/LiqSeize.sol (16 lemmas) | 16/16 ✔ | 8 s |
| alt/liq-sumliq.spec, Midnight.liquidate (stayHealthyLiquidateSameBorrower, liquidateRealizesBadDebt, liquidateAtCapRestoresHealth) | ✔ 154 obligations | 23 s |
| alt/liq-postdrop.spec, Midnight.liquidate (postDropRbdLiquidateNonIncrease) | ✔ 202 obligations | 54 s |
| alt/liq-stay.spec (stayHealthyOrLocked, realizableBadDebtCannotIncrease): take, repay, supplyCollateral, withdrawCollateral | all ✔ | 70 s, 2 s, 1.5 s, 1.2 s |
| alt/liq-nodebt-liq.spec, MidnightNoDebt.liquidate | ✔ 171 obligations | 2 min 30 s |
| alt/liq-nodebt.spec, MidnightNoDebt.take | ✔ 43 obligations | 3 min |

Re-run on the rebuilt binary at 9f6b343c (14:24 build), same flags: LiqSeize 16/16; sumliq liquidate ✔ 22 s; postdrop liquidate ✔ 22 s; stay repay 1 s, supplyCollateral 1.3 s, withdrawCollateral 1 s, take 53 s; MidnightNoDebt.liquidate ✔ 1 min 45 s; MidnightNoDebt.take ✔ at --timeout 300000 (6 min 9 s). At 120000, two runs of take each left the non-seller ND_INV step at the lock restore unknown (it proved at 120000 on the 13:13 build).
| wrong variants (one per file: alt/liq-sumliq-wrong{1,2,3}, liq-postdrop-wrong, liq-stay-wrong-{repay,supply,withdraw,take}, liq-nodebt-liq-wrong; harness/LiqSeizeWrong.sol) | all fail: counterexamples but for take's and NoDebt liquidate's (unknown) | 3 s - 5 min each |

Round 3 (binary 7a2a3254): 17 of 24 ✔. Harness runs, --jobs 1 --timeout 60000 on the shared box:

| Run | Result | Wall |
|---|---|---|
| alt/liq-lock.spec, harness/LiqLock.sol MidnightLock (4 lock rules) | 45/45 ✔ | 2 min 48 s |
| alt/liq-bitmap.spec, CollateralBitmapHarness / CollateralCountHarness | 45/45 ✔ each | 66 s / 95 s |
| alt/liq-sum.spec, LiqSpec.sol (21 lemmas) + MidnightSum.isHealthy, realizableBadDebtOf, healthyHasNoRealizableBadDebt, isHealthyNoBitmap, isHealthyEquivalent | all ✔ | about 1.5 min + 46 s + 83 s + 2 s + 1 s + 2 s |
| alt/liq.spec, harness/Liq.sol MidnightLiq.liquidate (earlier rounds) | ✔ | 280-350 s |
| alt/liq-nodebt.spec, MidnightNoDebt | all but take, liquidate | see the row |

Re-run on the rebuilt shared binary (origin/verify-midnight dcef60fa merged, binary of 10:39): every ✔ above holds. MidnightLock
44/45 in one 3 min 20 s pass: supplyCollateral's three checks, reflexivity included, failed with an internal solver
error ("push canceled", see GAPS), and verified alone in 6 s. CollateralBitmapHarness 35 s, CollateralCountHarness 46 s,
LiqSpec's 20 lemmas 107 s, MidnightSum.isHealthy 43 s, realizableBadDebtOf 75 s, healthyHasNoRealizableBadDebt 3 s,
isHealthyNoBitmap 2 s, isHealthyEquivalent 7 s. MidnightNoDebt at --timeout 120000: take 6 min with 1 unknown (the
invariant right after the last callback, which the call's havoc then re-assumes), liquidate 30 min with 7 unknowns
(the last-collateral steps and, with 1 << k in place of 2 ** k, the loop invariant, so the shared spec keeps 2 ** k).
The NoDebt wrong variant (no lock exception) fails only as unknown in take (9 min), not with a counterexample.
Re-run on the 8d740b04 binary (11:49 build): MidnightLock 45/45 in 2 min 55 s; CollateralBitmapHarness 35 s;
CollateralCountHarness 68 s; LiqSpec 102 s; MidnightSum.isHealthy 50 s, realizableBadDebtOf 93 s, the three rules
2-3 s each; MidnightNoDebt.take unchanged (6 min 21 s, the same assert after the last callback unknown at 120 s).
LiquidationProfitability / LiquidationBoundedByLIF in the merged tree: their lemmas reached only the liq harnesses, so
src/Midnight.sol's liquidate left them unknown (found by the gaps agent). LiquidationProfitability.spec now
spec-imports harness/LiqLemmas.sol on Midnight and broadcast-uses LiqLemmas.LiqMulDiv from the start of liquidate's
seizing branch (at the assert statement it is too late: apply_specs puts LiquidationBoundedByLIF's asserts first
there, and they then fail with a counterexample). alt/liq-lif.spec (both specs on src/Midnight.sol, no harness)
verifies Midnight.liquidate, 55 obligations, in 3 min 35 s (8d740b04 binary).

Round 3's open items (the six bitmap-sum rules, NoDebtWithoutCollateral in take and liquidate) are closed or narrowed in round 4 above.


Certora confs: loop_iter 2 to 5 with optimistic_loop and optimistic_hashing, mulDiv and maxLif
summarized by ghosts with axioms assumed (MulDivAxioms.spec), the oracle price constant per
oracle, multicall removed, callbacks non-reentrant (HAVOC_ECF) except Healthiness (havoc with
assumed health). Here: loops unbounded, mulDiv is UtilsLib's own code (opaque with an exact
contract, specs/Math.spec) and each axiom used is a proved broadcast lemma
(harness/MulDivLemmas.sol, harness/LiqLemmas.sol), maxLif is the real function, multicall and
reentrancy kept. Target: harness/Liq.sol (MidnightLiq: Midnight plus the lemmas; MidnightNoDebt:
plus the NoDebtWithoutCollateral invariant). Timed in the alt tree alt/liq.spec (Math.spec plus
this area's specs; `run-alt.sh liq harness/Liq.sol -- --timeout 60000 --jobs 1`), official binary at
35c0f52c, shared 4-CPU box at load 7 to 11: **MidnightLiq.liquidate ✔, 102 obligations, 350 s** (re-run on the 04:45 build at 6cb0f4a0: ✔ 100 obligations, 280 s)
(Certora: Liquidate.conf loop_iter 2, -timeout 3600; LiquidationProfitability.conf 100 z3 seeds,
smt_timeout 60; LiquidationBoundedByLIF.conf 100 seeds, smt_timeout 150). UtilsLib.min and
zeroFloorSub get arithmetic contracts (LiquidationProfitability.spec, each proved in under 1 s):
their inlined assembly made a copy of liquidate's amount computation take 12 min with 5 unknowns,
against 22 s with the contracts. LiqLemmas.wadSquaredOverAtMostWad and scaleUpAtLeast: ✔ 0.4 s.
Non-vacuity: alt/liq-wrong.spec (liquidationLif without the one-unit slack, the LIF bound with WAD
for maxLif, the frame without the liquidated position's exception, totalUnits unchanged) fails all
five, as unknown at 60 s (no model found in time; none proved, 27 min); the two LiqLemmas variants
weakened by one fail with counterexamples. In that run one true conjunct (debt > 0 and unlocked
for the liquidated position) also came back unknown under load; it proved in the 350 s run.

"Frame form": an assert at the function's first non-view external call, where all of its own
storage writes are done (Midnight writes before calling out), comparing against ghost snapshots
taken right after touchMarket (see Liquidate.spec for why not old()), over ghost indices nothing
writes (so for every position, without a quantifier). It states the function's own effect at any reentrancy depth; Certora instead models the
callbacks as non-reentrant.

| Certora spec | Rule / invariant | Status | Where | Notes |
|---|---|---|---|---|
| LiquidationProfitability | liquidationLifRepaidUnits | ✔ ported, changed form | specs/LiquidationProfitability.spec | Asserts in liquidate once both amounts are computed. Price: the one liquidate read for collateralIndex (Certora: a per-oracle ghost); maxLif >= WAD proved (LiqLemmas.wadSquaredOverAtMostWad), not assumed. |
| LiquidationProfitability | liquidationLifSeizedAssets | ✔ ported, changed form | same | As above. |
| LiquidationBoundedByLIF | liquidationProfitBoundedInputRepaidUnits | ✔ ported, changed form | specs/LiquidationBoundedByLIF.spec | Same point and price; no data.length == 0 restriction (Certora's, for performance). |
| LiquidationBoundedByLIF | liquidationProfitBoundedSeizedAssets | ✔ ported, changed form | same | Certora needs nonZeroCollateralsAreActivated because its price is the oracle's even for a non-activated collateral; with the price liquidate read (0 then) the bound needs no invariant. |
| LiquidationBoundedByLIF | nonZeroCollateralsAreActivated (requireInvariant) | not needed | - | Proved in CollateralBitmap.spec; nothing here rests on it. |
| Liquidate | liquidateOnlyAffectsBalancesWhenLiquidatable | ✔ ported, frame form; weakened in one conjunct | specs/Liquidate.spec | Credit unchanged; debt, collateral and bitmap change only for (id, borrower[, collateralIndex]), debt and collateral only down; debt > 0 and unlocked after touchMarket. 'Liquidatable' is 'matured, or debt > maxDebt' with maxDebt liquidate's own loop over the bitmap; Certora's '!isHealthy' (the same loop in isHealthy) needs a spec-level sum over the bitmap (GAPS). |
| Healthiness | notLiquidatableWhenLocked | ✔ ported | specs/Liquidate.spec | liquidate returns only if the borrower was unlocked (after touchMarket, which writes no lock). |
| Healthiness | stayHealthyLiquidateOtherBorrower | ✔ ported, frame form | specs/Liquidate.spec | Another position's debt, bitmap, collateral and lock are unchanged by liquidate, so with fixed prices its health is unchanged (health is a function of exactly these). |
| Healthiness | stayHealthyLiquidateSameBorrower | ✔ ported, frame form, any number of collaterals | alt/liq-sumliq.spec, harness/LiqSeize.sol | At liquidate's collateral transfer, for (lsId, lsUser) (ghosts nothing writes) the liquidated position, prices fixed: old(debt) <= old(S(false)) ==> debt <= S(false), S the maxDebt sum over the bitmap (LiqSpec.sum; a locked borrower reverts, notLiquidatableWhenLocked). The seized collateral's term drops by at most the repaid units (LiqSeize.downDrop: Certora's AddDownUp, MonotoneA, MonotoneBD, InverseUpDown hints, proved), the sum by that term's change (LiqSeize.seizeSum: collPoint, bitPoint, the zero term of an emptied collateral); the liquidate loop keeps the price it read for collateralIndex tied to the fixed price and its collateral * price fit. Created-market facts assumed at entry (lltv <= WAD, cursor < WAD; GAPS). liquidate 23 s (154 obligations, with the two rules below), binary 8d740b04. Wrong variant (no 'healthy before', alt/liq-sumliq-wrong1.spec) fails with a counterexample. |
| Healthiness | stayHealthyOrLocked | ✔ ported, frame form; changed form in supplyCollateral | alt/liq-stay.spec, harness/LiqSeize.sol | For (stId, stUser, stK) (ghosts nothing writes), prices fixed, health = locked or debt == 0 or debt <= S(false) with the function's market's parameters. Asserted at each function's first non-view external call: every other position's debt, bitmap, collateral and lock unchanged; repay lowers onBehalf's debt only (2 s); supplyCollateral keeps onBehalf's debt and lock and does not lower S (LiqSeize.supplySum: setBitPoint, collPoint, termMono), where the supplied collateral's term is computable or its bit was just set (Certora's isHealthyNoBitmap reverts otherwise, pruning the path) (1.5 s); withdrawCollateral leaves onBehalf healthy (isHealthy's sum contract, alt/liq-sum.spec) (1.2 s); take lowers the buyer's debt only and locks the seller before the first callback, and at its exit the seller is locked or healthy, and a seller unlocked on entry (wasLocked == its lock on entry, proved) ends unlocked and healthy (70 s). The other entry points write no debt, collateral, bitmap or lock (syntactic; OnlyAuthorizedCanChange's mirrors prove debt and collateral, MidnightLock the locks); multicall reenters entry points that each keep it. Binary 8d740b04. Wrong variants (alt/liq-stay-wrong-*.spec: repay keeps the debt, supplyCollateral without the fit hypothesis, withdrawCollateral without fixed prices, take's seller locked on entry) fail, the first three with counterexamples, take's as unknown. |
| Healthiness | liquidationLockedPreserved | ✔ ported (induction as Certora, any reentrancy depth) | harness/LiqLock.sol MidnightLock, alt/liq-lock.spec | @custom:call-stable: every entry point keeps the lock of (LiqSpec.trackedId(), LiqSpec.trackedUser()) (uninterpreted constants, so every position) from entry to exit, assuming each reentering call does (checked reflexive and transitive). 45/45 functions in 2 min 48 s (liquidate 25 s, take 23 s, withdrawCollateral 16 s, isHealthy 12 s, the rest < 7 s), binary 7a2a3254. Non-vacuity: harness/LiqLockWrong.sol leakLock (an entry point that leaves a lock set) fails with a counterexample; leakAndRestore (take's pattern) verifies. |
| Healthiness | notLiquidationLocked | ✔ ported | MidnightLock | Weak invariant: a lock clear on entry is clear on exit, which the call-stable equality gives for every function (transient storage is clear at each transaction start). Same run. |
| MaxRepaidHealthy | liquidateAtCapRestoresHealth | ✔ ported, changed form (stronger), any number of collaterals | alt/liq-sumliq.spec, harness/LiqSeize.sol | Normal mode, repaid units given (> 0), lltv < WAD (Certora's maxRepaidFor reverts for lltv == WAD): any repaidUnits >= the maxRepaid liquidate computes leaves the borrower healthy (debt <= S(false)) at the transfer. liquidate's maxRepaid uses the debt after realizing bad debt, Certora's maxRepaidFor the debt before, which is at least as large, so Certora's case is covered. LiqSeize.capDrop: Certora's L1-L4 and the two rounding facts, proved. Same run (23 s). Wrong variant (half the cap, alt/liq-sumliq-wrong3.spec) fails with a counterexample; the premise is reachable (wrong4 fails with a counterexample). |
| NoDebtWithoutCollateral | lockedOrNoDebtWithoutCollateral | ✔ ported, any number of collaterals, reentrancy and multicall kept | harness/Liq.sol MidnightNoDebt, specs/NoDebtWithoutCollateral.spec, alt/liq-nodebt.spec, alt/liq-nodebt-liq.spec | Contract invariant for (ndId, ndUser), Midnight ghosts nothing writes (so every position), checked on entry, exit and before every external call. Round 3 (7a2a3254): ✔ multicall, claimContinuousFee, withdraw, repay, supplyCollateral, withdrawCollateral, setConsumed, setIsAuthorized, flashLoan, touchMarket, updatePosition, isHealthy and the setters/getters (alt/liq-nodebt.spec). Round 4 (8d740b04): take ✔ (3 min, 43 obligations) once the invariant is asserted on each side of the seller callback (before it and at the end of its block, rather than after the merge) and the non-seller position's debt and bitmap are tied to ghosts taken before the lock restore; liquidate ✔ (alt/liq-nodebt-liq.spec, 2 min 30 s, 171 obligations) from liquidateRealizesBadDebt: at the transfer debt <= S(true), and S(true) is 0 for an empty bitmap (LiqSpec.zeroSum). That spec assumes LiqSpec.fixedPrices() in liquidate, which restricts no execution: fixedPrices and priceOf are uninterpreted and appear only in the loop's price assumes, where nothing changes state between the price() reads, so the reads answer as a function of the oracle (the verifier's model of view calls) and an interpretation with fixedPrices() true exists; and it assumes the rule's ghost position equal to (ndId, ndUser), both ghosts nothing writes. Wrong variants: no lock exception (harness/LiqNoDebtWrong.sol) unknown in take (round 3, 9 min); every liquidation clears the debt (alt/liq-nodebt-liq-wrong.spec) unknown (5.5 min), not proved. |
| NoDebtWithoutCollateral(NativeECF) | liquidationLockClearedAtBoundary | ✔ ported | MidnightLock | As notLiquidationLocked, per (id, user). Same run. |
| NoDebtWithoutCollateral(NativeECF) | liquidationLockNeutral | ✔ ported | MidnightLock | Exactly the call-stable relation, over every function (Certora: lock-only conf with HAVOC_ECF callbacks). Same run. |
| RealizableBadDebt | realizableBadDebtCannotIncrease | ✔ ported, frame form; changed form in supplyCollateral; composed for withdrawCollateral and take's seller | alt/liq-stay.spec, harness/LiqSeize.sol | Realizable bad debt = debt - S(true) floored at 0 (S the bad-debt loop's sum; realizableBadDebtOf's contract). Same runs as stayHealthyOrLocked: repay and take's buyer only lower the debt; supplyCollateral does not lower S(true) where the supplied collateral's term is computable or its bit was just set; withdrawCollateral, and take's seller unlocked on entry (Certora's !liquidationLocked), end healthy, hence without realizable bad debt by healthyHasNoRealizableBadDebt (proved, below); every other position and entry point as for stayHealthyOrLocked. |
| RealizableBadDebt | liquidateRealizesTotalUnits | ✔ ported, changed form | specs/Liquidate.spec | totalUnits drops by exactly liquidate's badDebt (Certora's realizableBadDebt wrapper is a verbatim copy of that loop), and badDebt <= debt. Certora's 'badDebt <= totalUnits' follows under its precondition debt <= totalUnits. |
| RealizableBadDebt | healthyHasNoRealizableBadDebt | ✔ ported, any number of collaterals | harness/LiqSum.sol MidnightSum, harness/LiqSpec.sol, alt/liq-sum.spec | LiqSpec.sum(ps, c, b, 128, up): the terms of the set bits of b, index order, opaque and unbounded. isHealthy gets the contract "with fixed prices, healthy iff debt == 0 or debt <= sum(down)" from its loop (each step: msbIsSet, bitPoint; exit: zeroSum), realizableBadDebtOf (Certora's wrapper, the bad-debt loop) "returns debt - sum(up) floored at 0, and sum(down) <= sum(up)" (termLeIf per step: Certora's four mulDiv hints, proved). Prices: price() answers tied to LiqSpec.priceOf(oracle) only under the uninterpreted LiqSpec.fixedPrices() (Certora's per-oracle price ghost). Requires every lltv <= WAD and cursor < WAD (Certora's; proved of created markets by CreatedMarkets.spec); lltv * maxLif <= WAD^2 proved (lltvTimesMaxLif). Times: isHealthy 33 s, realizableBadDebtOf 67 s, the rule 0.8 s, LiqSpec's 17 lemmas 80 s. Wrong variants (harness/LiqSumWrong.sol: prices not fixed; debt <= maxDebt + 1) fail with counterexamples. |
| RealizableBadDebtLiquidate | liquidateRealizesBadDebt | ✔ ported, frame form, any number of collaterals | alt/liq-sumliq.spec, harness/LiqSeize.sol | At the transfer, prices fixed: debt <= S(true), so the realizable bad debt left is 0. The loop keeps badDebt == originalDebt - S(true) over the processed bits floored at 0; the seized term drops by at most the repaid units (LiqSeize.upDrop: AddUpUp, MonotoneA, MonotoneD, InverseUpDown). Same run (23 s). Wrong variant (prices not fixed, alt/liq-sumliq-wrong2.spec) fails with a counterexample. |
| RealizableBadDebtLiquidate | liquidateDoesNotIncreaseOtherRealizableBadDebt | ✔ ported, frame form | specs/Liquidate.spec | Another position's debt, bitmap and collateral are unchanged by liquidate; its realizable bad debt is a function of these and the fixed prices. |
| PostDropRealizableBadDebt | postDropRbdLiquidateNonIncrease | ✔ ported, frame form, any number of collaterals | alt/liq-postdrop.spec, harness/LiqSeize.sol | The liquidated collateral's oracle drops to pdQ <= its fixed price (a ghost, so every such price; every collateral on that oracle drops, as Certora's summaryPrice[oracle]); LiqSeize.sumQ is S(true) at the dropped prices. At the transfer: rbd before (fixed prices) + rbd after (dropped) <= rbd before (dropped). The loop keeps sumQ <= S(true) over the processed bits (LiqSeize.termPriceMono at the price read); the seized term at the dropped price drops by at most the repaid units (LiqSeize.upDropQ). Certora bounds seizedAssets by its maxLif value; here liquidate's own amounts. liquidate 54 s (202 obligations), binary 8d740b04. Wrong variant (a price that may rise, alt/liq-postdrop-wrong.spec) fails with a counterexample. |
## auth: Role, OnlyAuthorizedCanChange(UpdatedValues), CreatedMarkets, NotCreatedMarket, SettlementFeeBoundaries, MarketNotReadBeforeCreated, Midnight

Specs: specs/{Role,OnlyAuthorizedCanChange,OnlyAuthorizedCanChangeUpdatedValues,CreatedMarkets,NotCreatedMarket,SettlementFeeBoundaries,Midnight,AuthFrames}.spec, harness/AuthHarness.sol.
"per frame": a rule parametric over every entry point is a ghost mirror (contract invariant
variable == mirror) synced only at annotated points that assert the rule's condition; it holds for
each function's own frame at any reentrancy depth, multicall kept (Certora deletes multicall and
lets no callback reenter).

Status (Nov 29, binary 8d740b04): 88 of 89 rules ✔, MarketNotReadBeforeCreated not ported. Auth specs
alone (header, Math.spec and the eight auth files; AuthHarness = Midnight plus the wrappers),
`--jobs 1 --timeout 60000` on the shared box at load 4-6, all 49 functions of AuthHarness ✔, one at a
time (tree e76d52a5): take 475 s (567 obligations), liquidate 476 s, withdrawCollateral 354 s,
supplyCollateral 248 s, flashLoan 63 s, isHealthy 51 s, authUpdateKeepsView 51 s, withdraw 49 s,
authHealthyUncreated 47 s, repay 46 s, claimContinuousFee 37 s, touchMarket 31 s, updatePosition
23 s, multicall 17 s, every setter, getter and the other wrappers 1-25 s. On 7a2a3254 the same set
took: take 705 s (`--timeout 120000`; 1575 s before Math.spec's opaque tickToPrice), liquidate
378 s, withdrawCollateral 440 s; at `--timeout 60000` on 8d740b04 take left the debt sum at the
sync unknown until the step after the writes was added. take needed stepping stones (AuthFrames.spec): timeToMaturity <=
100 y at settlementFee, zero units move no assets, per-party pendingFee <= credit / credit == 0 ==>
pendingFee == 0 / credit == 0 || debt == 0 after both _updatePosition calls and again at the sync,
the debt sum before the writes, and the buyer's fee lemma (Guarded form) after its writes, where
toUint128 bounds its credit increase; before them take left 10 obligations unknown (2904 s).
Every @custom:use argument is in range on every concrete path: take's, withdraw's and liquidate's
are computed by checked code before the use; updatePositionView's _credit - postSlashCredit is
checked when _credit > 0 and 0 otherwise. Wrong variants (one per rule family, see the rows) all
fail, but every one only comes back unknown, not with a counterexample (quantified invariants).

| Certora spec | Rule / invariant | Status | Where | Notes |
|---|---|---|---|---|
| Role | configuratorCanChangeConfigurator | ✔ | Role.spec setConfigurator | succeeds-if (<=) + ensures (=>, old configurator); non-vacuity: succeeds-if true and configurator != new both fail |
| Role | configuratorCanChangeFeeSetter | ✔ | Role.spec setFeeSetter | as above |
| Role | configuratorCanChangeFeeClaimer | ✔ | Role.spec setFeeClaimer | as above |
| Role | configuratorCanChangeTickSpacingSetter | ✔ | Role.spec setTickSpacingSetter | as above |
| Role | configuratorCanEnableLltv | ✔ | Role.spec enableLltv |  |
| Role | onlyConfiguratorCanChangeConfigurator | ✔ | Role.spec invariant configurator == roleCfg; AuthFrames syncs in setConfigurator and the constructor | mirror: every write is synced at an asserted point before the next exit/external call, at any reentrancy depth, multicall kept; non-vacuity: dropped sync and wrong constructor sync fail |
| Role | onlyConfiguratorCanChangeFeeSetter | ✔ | Role.spec mirror roleFeeSetter | non-vacuity: assert msg.sender != configurator fails |
| Role | onlyConfiguratorCanChangeFeeClaimer | ✔ | Role.spec mirror roleFeeClaimer |  |
| Role | onlyConfiguratorCanChangeTickSpacingSetter | ✔ | Role.spec mirror roleTss |  |
| Role | onlyConfiguratorCanEnableLltv | ✔ | Role.spec mirror roleLltv | mirror only set to true, so a change is false->true; non-vacuity: sync to false fails |
| Role | configuratorCanEnableLiquidationCursor | ✔ | Role.spec enableLiquidationCursor |  |
| Role | onlyConfiguratorCanEnableLiquidationCursor | ✔ | Role.spec mirror roleCursor |  |
| Role | liquidationCursorsOnlyGrow | ✔ | Role.spec mirror roleCursor | mirror only set to true |
| Role | liquidationCursorsBelowOne | ✔ | Role.spec invariant | non-vacuity: < WAD - 1 fails |
| Role | feeSetterCanSetMarketSettlementFee | ✔ | Role.spec setMarketSettlementFee | needed the array-literal fix (verify-midnight-gaps binary, 14 s) |
| Role | feeSetterCanSetDefaultSettlementFee | ✔ | Role.spec setDefaultSettlementFee | 12 s with the verify-midnight-gaps binary |
| Role | feeSetterCanSetMarketContinuousFee | ✔ | Role.spec setMarketContinuousFee | non-vacuity: succeeds-if without created fails |
| Role | feeSetterCanSetDefaultContinuousFee | ✔ | Role.spec setDefaultContinuousFee |  |
| Role | onlyFeeSetterCanChangeMarketContinuousFeePostCreation | ✔ | Role.spec mirror roleCf; syncs in setMarketContinuousFee and touchMarket (asserts roleTs[id] == 0) |  |
| Role | onlyFeeSetterCanChangeDefaultContinuousFee | ✔ | Role.spec mirror roleDefCf |  |
| Role | tickSpacingSetterCanSetMarketTickSpacing | ✔ | Role.spec setMarketTickSpacing |  |
| Role | onlyTickSpacingSetterCanChangeMarketTickSpacingPostCreation | ✔ | Role.spec mirror roleTs |  |
| Role | onlyFeeClaimerCanClaimSettlementFee | ✔ (changed) | Role.spec claimSettlementFee | msg.sender == old(feeClaimer): the token may reenter and change feeClaimer after the check (Certora's tokens cannot) |
| Role | onlyFeeClaimerCanClaimContinuousFee | ✔ (changed) | Role.spec claimContinuousFee | msg.sender == old(feeClaimer) (the token may reenter afterwards); claimContinuousFee 112 s |
| Role | feeClaimerCanClaimSettlementFee | ✔ (weakened) | Role.spec + AuthFrames claimSettlementFee | => and the claimable effect (asserted at the transfer) proved; <= not provable: the token call may revert; token balance effects not ported (token state is outside Midnight, Certora summarizes transfers in CVL); non-vacuity: amount < claimable fails |
| Role | feeClaimerCanClaimContinuousFee | ✔ (weakened) | AuthFrames claimContinuousFee | => and effects asserted at the transfer against values captured after touchMarket; <= not provable (the token call may revert); token balances not ported |
| OnlyAuthorizedCanChange | onlyAuthorizedCanChangeCreditAndDebtExceptLiquidateAndUpdatePosition | ✔ | OnlyAuthorizedCanChange.spec mirrors aCredit/aDebt; AuthFrames syncs in take, withdraw, repay, liquidate, _updatePosition | per frame, reentrancy kept (Certora: no reentrancy); maker consent is isAuthorized[maker][ratifier] plus the isRatified require; non-vacuity: dropping repay's aDebt sync fails in repay, dropping withdraw's aCredit sync fails in withdraw (both unknown) |
| OnlyAuthorizedCanChange | onlyAuthorizedCanChangeCollateralExceptLiquidate | ✔ | mirror aColl; syncs in supplyCollateral, withdrawCollateral, liquidate | non-vacuity: dropping supplyCollateral's aColl sync fails (unknown) |
| OnlyAuthorizedCanChange | onlyAuthorizedCanChangeConsumedExceptTake | ✔ | mirror aConsumed | non-vacuity: assert onBehalf == msg.sender fails |
| OnlyAuthorizedCanChange | onlyAuthorizedCanChangeIsAuthorized | ✔ | mirror aAuth; assert before the write (pre-state authorization, as Certora) | non-vacuity: sync of the wrong key fails |
| OnlyAuthorizedCanChange | unauthorizedTakeFails | ✔ | OnlyAuthorizedCanChange.spec take ensures | old(isAuthorized), as Certora reads it before the call |
| OnlyAuthorizedCanChange | setIsAuthorizedIsolation | ✔ | OnlyAuthorizedCanChange.spec setIsAuthorized | non-vacuity: dropping the authorized key from the frame condition fails |
| OnlyAuthorizedCanChangeUpdatedValues | onlyAuthorizedCanChangeUpdatedValuesExceptLiquidate | ✔ (changed) | mirrors aPending/aLastLf/aLastAcc + aLf; AuthHarness.authUpdateKeepsView | split: writes to the view's inputs only at asserted points or in _updatePosition, which keeps the view (harness); Certora's requires are proved invariants; authUpdateKeepsView ✔ (41 s) with stepping stones and one @custom:assume block.timestamp < 2^128 (_updatePosition stores uint128(block.timestamp); the code's own comment assumes it); non-vacuity: p1 == p0 + 1 fails (unknown) |
| CreatedMarkets | createdMarketsHaveNonEmptyCollaterals | ✔ (changed: at creation) | AuthFrames touchMarket creation point | asserted in touchMarket (95 s) per visited entry; the invariant over all later states rests on cmWf (mirror-style, open in the functions below), keccak id injectivity and Role's never-disabled flags |
| CreatedMarkets | createdMarketsHaveSortedCollaterals | ✔ (changed: at creation) | CreatedMarkets.spec loop asserts | asserted in touchMarket (95 s) per visited entry; the invariant over all later states rests on cmWf (mirror-style, open in the functions below), keccak id injectivity and Role's never-disabled flags |
| CreatedMarkets | createdMarketsHaveNonZeroCollaterals | ✔ (changed: at creation) | CreatedMarkets.spec | asserted in touchMarket (95 s) per visited entry; the invariant over all later states rests on cmWf (mirror-style, open in the functions below), keccak id injectivity and Role's never-disabled flags |
| CreatedMarkets | createdMarketsHaveEnabledLltv | ✔ (changed: at creation) | CreatedMarkets.spec | asserted in touchMarket (95 s) per visited entry; the invariant over all later states rests on cmWf (mirror-style, open in the functions below), keccak id injectivity and Role's never-disabled flags |
| CreatedMarkets | createdMarketsHaveEnabledLiquidationCursor | ✔ (changed: at creation) | CreatedMarkets.spec | asserted in touchMarket (95 s) per visited entry; the invariant over all later states rests on cmWf (mirror-style, open in the functions below), keccak id injectivity and Role's never-disabled flags |
| CreatedMarkets | createdMarketsHaveMaxLifAtMostTwoWad | ✔ (changed: at creation) | CreatedMarkets.spec | asserted in touchMarket (95 s) per visited entry; the invariant over all later states rests on cmWf (mirror-style, open in the functions below), keccak id injectivity and Role's never-disabled flags |
| CreatedMarkets | createdMarketsRespectMaxLifBound | ✔ (changed: at creation) | CreatedMarkets.spec | asserted in touchMarket (95 s) per visited entry; the invariant over all later states rests on cmWf (mirror-style, open in the functions below), keccak id injectivity and Role's never-disabled flags |
| CreatedMarkets | marketCannotBeDeleted | ✔ | roleTs mirror + nonzero-write asserts | non-vacuity: newTickSpacing > 1 fails |
| CreatedMarkets | marketIsCreatedAfterTouchMarket | ✔ | CreatedMarkets.spec touchMarket return | touchMarket 95 s |
| CreatedMarkets | marketIsCreatedAfterTake | ✔ (per frame) | assert after touchMarket | with marketCannotBeDeleted |
| CreatedMarkets | marketIsCreatedAfterWithdraw | ✔ (per frame) |  |  |
| CreatedMarkets | marketIsCreatedAfterRepay | ✔ (per frame) |  | repay 118 s; staying created after the final transfer rests on marketCannotBeDeleted |
| CreatedMarkets | marketIsCreatedAfterSupplyCollateral | ✔ (per frame) |  |  |
| CreatedMarkets | marketIsCreatedAfterWithdrawCollateral | ✔ (per frame) |  |  |
| CreatedMarkets | marketIsCreatedAfterLiquidate | ✔ (per frame) |  |  |
| CreatedMarkets | marketIsCreatedAfterClaimContinuousFee | ✔ (per frame) |  | claimContinuousFee 112 s; as above |
| CreatedMarkets | marketIsCreatedAfterUpdatePosition | ✔ (per frame) |  |  |
| CreatedMarkets | onlyTouchMarketCreatesMarket | ✔ (per frame) | roleTs mirror: the only write from 0 is touchMarket's (asserts roleTs[id] == 0); setMarketTickSpacing asserts roleTs[id] > 0 |  |
| NotCreatedMarket | marketTotalUnitsIsEmptyIfNotCreated | ✔ | NotCreatedMarket.spec invariant |  |
| NotCreatedMarket | marketWithdrawableIsEmptyIfNotCreated | ✔ | NotCreatedMarket.spec invariant |  |
| NotCreatedMarket | marketSettlementFeesAreEmptyIfNotCreated | ✔ | NotCreatedMarket.spec invariant |  |
| NotCreatedMarket | marketContinuousFeeIsEmptyIfNotCreated | ✔ | NotCreatedMarket.spec invariant | non-vacuity: without the NC premise it fails in touchMarket (unknown, 131 s) |
| NotCreatedMarket | marketContinuousFeeCreditIsEmptyIfNotCreated | ✔ | NotCreatedMarket.spec invariant |  |
| NotCreatedMarket | marketLossFactorIsEmptyIfNotCreated | ✔ | NotCreatedMarket.spec invariant |  |
| NotCreatedMarket | marketCreditIsEmptyIfNotCreated | ✔ | NotCreatedMarket.spec invariant |  |
| NotCreatedMarket | marketDebtIsEmptyIfNotCreated | ✔ | NotCreatedMarket.spec invariant |  |
| NotCreatedMarket | marketCollateralBitmapAreEmptyIfNotCreated | ✔ | NotCreatedMarket.spec invariant |  |
| NotCreatedMarket | marketPendingFeeIsEmptyIfNotCreated | ✔ | NotCreatedMarket.spec invariant |  |
| NotCreatedMarket | marketLastContinuousFeeAccrualIsEmptyIfNotCreated | ✔ | NotCreatedMarket.spec invariant |  |
| NotCreatedMarket | marketCollateralIsEmptyIfNotCreated | ✔ | NotCreatedMarket.spec invariant |  |
| NotCreatedMarket | positionLastLossFactorIsEmptyIfNotCreated | ✔ | NotCreatedMarket.spec invariant |  |
| NotCreatedMarket | updatePositionViewIsZeroIfMarketNotCreated | ✔ | AuthHarness.authViewUncreated | AuthHarness.authViewUncreated 17 s; rests on the NotCreatedMarket invariants at entry (Certora: requireInvariant); non-vacuity: without the uncreated premise fails |
| NotCreatedMarket | marketIsHealthyIfNotCreated | ✔ | AuthHarness.authHealthyUncreated | AuthHarness.authHealthyUncreated 65 s; rests on marketDebtIsEmptyIfNotCreated at entry; non-vacuity: without the premise fails |
| SettlementFeeBoundaries | defaultSettlementFeePerIndexBound | ✔ | SettlementFeeBoundaries.spec invariant |  |
| SettlementFeeBoundaries | marketSettlementFeePerIndexBound | ✔ | SettlementFeeBoundaries.spec invariant | no preserved block needed: the default bound is an invariant too |
| SettlementFeeBoundaries | newMarketSettlementFeesMatchDefault | ✔ (per frame) | AuthFrames touchMarket creation point | asserted at touchMarket's creation point; touchMarket 95 s |
| SettlementFeeBoundaries | onlyFeeSetterCanChangeDefaultSettlementFees | ✔ (per frame) | mirror sfDef |  |
| SettlementFeeBoundaries | onlyFeeSetterCanChangeMarketSettlementFeesPostCreation | ✔ (per frame) | mirror sfMk |  |
| SettlementFeeBoundaries | settlementFeeAtBreakpoint | ✔ | AuthHarness.authSettlementFee | AuthHarness.authSettlementFee 27 s (Certora: loop_iter 3, smt_timeout 3600); re-proved on the merged tree with the 01:59 binary in 25 s, after acct moved its settlementFee succeeds-if to a wrapper; non-vacuity: 7 d against index 3 fails |
| SettlementFeeBoundaries | settlementFeeIsBoundedByBreakpointFees | ✔ | AuthHarness.authSettlementFee | same run; non-vacuity: a wrong upper breakpoint for 180-360 d fails |
| MarketNotReadBeforeCreated | marketNotReadBeforeCreated | not ported |  | needs storage-read hooks (GAPS.md); every non-getter entry point reads market fields only after touchMarket or a tickSpacing > 0 require, but this is not machine-checked |
| Midnight | takeInputOutputConsistency | ✔ (per frame) | Midnight.spec take ensures + AuthFrames take sync | claimable spread asserted before the first callback (callbacks may reenter afterwards); zero units: MulDivLemmas ZeroA uses and a step at newConsumed |
| Midnight | liquidateInputOutputConsistency | ✔ | Midnight.spec liquidate ensures |  |
| Midnight | marketLossFactorMonotonicallyIncreases | ✔ (per frame) | mirror aLf, asserted at liquidate's sync | non-vacuity: <= at liquidate's sync fails (unknown, 565 s) |
| Midnight | lastLossFactorMonotonicallyIncreases | ✔ (per frame) | mirror aLastLf, asserted at _updatePosition's sync | non-vacuity: <= at _updatePosition's sync fails in updatePosition (unknown) |
| Midnight | creditAndDebtCannotIncreaseWhenLossFactorIsMaxed | ✔ (per frame) | MD_MAXED_OK at every credit/debt sync | loss factor as of the frame's last consistent state |
| Midnight | totalUnitsEqualsSumNegativeDebtPlusWithdrawable | ✔ | ghost mdSumDebt updated at each debt sync | non-vacuity: dropping repay's mdSumDebt update fails (unknown) |
| Midnight | defaultContinuousFeeBoundedAll | ✔ | Midnight.spec invariant | non-vacuity: strict bound fails |
| Midnight | continuousFeeBounded | ✔ | Midnight.spec invariant | no preserved block needed; non-vacuity: < MAX_CONTINUOUS_FEE fails in setMarketContinuousFee (unknown) |
| Midnight | maturityBoundedById | ✔ | ghost mdMat, __time | mdMat linked to each market by one @custom:assume at touchMarket's return, as Certora's summaryToId require: toId injectivity is not provable in solar-verify (GAPS.md); non-vacuity: the bound 3153599999 fails in touchMarket (unknown). Removing the assume was tried: a Probe contract (touchMarket(m), then m.maturity <= block.timestamp + 100 y) proves in 19 s with it and is unknown without it, and the toId injectivity repro now gets a counterexample (GAPS.md), so the assume stays; take's timeToMaturity <= 3153600000 step rests on it |
| Midnight | pendingContinuousFeeBoundedByCredit | ✔ | Midnight.spec invariant | take: per-party stepping stones in AuthFrames (after both _updatePosition calls, before the writes, at the sync), the buyer's fee lemma applied after its writes |
| Midnight | noRemainingContinuousFeeWithoutCredit | ✔ | Midnight.spec invariant (rule as invariant) | take: per-party stepping stones (AuthFrames) |
| Midnight | lastLossFactorLeqMarketLossFactor | ✔ | Midnight.spec invariant |  |
| Midnight | noCreditAndDebt | ✔ | Midnight.spec invariant | take: per-party stepping stones (AuthFrames) |
| Midnight | enabledLltvIsLessThanOrEqualToOne | ✔ | Midnight.spec invariant |  |
| Midnight | enabledLiquidationCursorsIsLessThanOne | ✔ | Role.spec invariant (same as liquidationCursorsBelowOne) |  |
## acct (accounting and fees)

Specs: specs/Acct.spec (mirrors acctW/acctTU/acctCSF, view macros, view snapshots), one
specs/<Certora spec>.spec per Certora file, harness/AcctHarness.sol (MidnightAcct: wrappers over
_updatePosition and updatePositionView, with the mulDiv lemmas they use), alt/acct.spec (the acct
specs alone) and alt/AcctWrong.sol and alt/acct-wrong.spec (non-vacuity variants). The position and consumed mirrors are
the auth area's (aCredit, aDebt, aColl, aConsumed, aPending, aLastLf, aLastAcc, aLf).

Form. Certora's rules on take, withdraw, repay, liquidate and the claims compare the state before
and after the whole call, with callbacks summarized as non-reentrant (NONDET / HAVOC_ECF). Here the
effect is asserted per frame: at the end of the function's own writes, before its first
state-changing external call (every external call before that point is a view call), against
mirrors (ghost copies synced after each write site, with invariants storage == mirror) or
snapshots of the up-to-date view taken when the function starts its own accounting. No write
follows that point (no sync follows it), so this is the call's effect whenever callbacks do not
reenter, and the per-write facts hold at any reentrancy depth. Parametric "f leaves X unchanged /
never decreases X" rules are the mirror invariants (checked for every function, multicall kept)
plus an assertion at each write site. Properties of _updatePosition and updatePositionView are
ensures of external wrappers in AcctHarness.sol that run them from any state satisfying the
invariants (a contract on the internal functions would replace their bodies at every call).


Results (binary 7a2a3254, full tree: every area's specs, `run.sh src/Midnight.sol -- --only
Midnight.<fn> --jobs 1`, shared 4-CPU box at load 5-7; Certora's confs use loop_iter 1-2 with
optimistic_loop and smt_timeout 600-7200 s). Round 3 (this agent):

| Function | Status | Wall | Obligations | Notes |
|---|---|---|---|---|
| take | ✔ | 519 s | 766 | --timeout 180000 (60000 leaves 3-5 of the steps after the seller's update unknown under load); was unknown, stopped at 69 min |
| liquidate (acct tree: run-alt.sh acct) | ✔ | 592 s | 544 | --timeout 120000; the acct specs with what they rest on (math, Midnight, auth mirrors). In the full tree liquidate stays unknown on liq-area asserts (LiquidationProfitability's lif bounds, 120 s each), not on these |
| withdraw | ✔ | 77 s | 334 | was 4 unknown in 7.5 min (lead's run) |
| updatePosition | ✔ | 48 s | 234 | was 1 unknown (lastLossFactor == MAX ==> credit == 0) |
| updatePositionView | ✔ | 19 s | 84 | |
| AcctLemmas (10 lemmas) | ✔ | 4 s | 10 | each wrong variant (one unit off) fails with a counterexample |
| TickLib.tickToPrice, priceToTick | ✔ | 228 s (file) | 8, 23 | new tickToPrice contract (below); TickLib.wExp unknown on its x < 0 postcondition with or without this change (regression since 3cd0b21c, GAPS) |
| TickToPriceRules, PriceToTickRules, TakeAmountsRules (files) | ✔ | 59 s, 38 s, 7 s | 43, 4, 5 functions | with the new tickToPrice contract (were 99 s, 289 s, 178 s on 3cd0b21c) |
| MidnightAcct.acctUpdateTwice, acctSplitAccounting, acctSplitAssets, acctSettlementFee | ✔ | 12 s, 5 s, 18 s, 11 s | 122, 62, 64, 57 | |
| MidnightAcct.acctUpdatePosition, acctView | ensures ✔, succeeds-if unknown | 352 s, 349 s | 104, 94 | --timeout 300000: every ensures proves; the one non-revert obligation (all of the view's checked operations at once) does not (it proved at 90 s on 39475208) |

repay, supplyCollateral, withdrawCollateral, claimContinuousFee, claimSettlementFee, setConsumed and
the setters verified in the lead's full run on the same binary (their VCs are unchanged by round 3).

What closed take and withdraw:
- AcctLemmas (harness/AcctLemmas.sol, spec-imported by Midnight, verified on its own): guarded forms
  of MulDivLemmas' definitions and lemmas (ZeroA, ZeroB, Identity, ArgumentLesserThanDenominatorA/B,
  the definitions) whose side conditions (d != 0, numerator in uint256) are disjuncts of the ensures,
  so a `@custom:use` needs no precondition and can sit inside `d > 0 ? ... : 0` guards or before
  the call returns; and mulDivSpread (the settlement fee spread). Every argument is guarded to stay in
  uint256 on every path, because a use binds its arguments unchecked (GAPS, soundness).
- Step asserts in updatePositionView pin its intermediate values (slashed credit, slashed pending
  fee, accrued fee) to the spec terms the snapshots use, with the cast bounds; in _updatePosition the
  post-maturity facts against the mirrors before their sync. The snapshots ACCT_VC/VP/VF carry the
  view's own uint128 casts, so they are exactly what updatePositionView returns.
- take: the buyer's view facts are asserted before the seller's update, each split by whether take
  updates the position (an updated position equals its snapshot; one not updated has credit 0 and a
  zero view, by ZeroA at the snapshot point); fee amounts as plain arithmetic before the writes.
- tickToPrice's contract (specs/Math.spec) states its value as TickPriceSpec.priceOf(tick), an opaque
  unbounded spec function revealed in tickToPrice's proof and in TickToPriceRules' tickToPriceOf /
  tickToPriceIn, plus its endpoint values and rounding step as ensures. The literal formula was a
  term of megabytes in every take query: an extracted acct query took 14 s with it, 0.7 s without.
- AuthFrames' take use of DownArgumentLesserThanDenominatorB takes the guarded form: the code names
  the product fee * ttm as a fresh variable and z3 flattens the spec's a * (b * c), so the unguarded
  lemma's numerator precondition never closed.

Non-vacuity: alt/acct-wrong.spec now applies every acct spec plus the wrong variants; withdraw there
(110 s) fails exactly the first wrong variant (credit == snapshot + 1 right after the update, as
unknown: z3 gives no model under the quantified invariants); once it is assumed the later variants
follow vacuously, so each needs a run of its own. The AcctLemmas wrong variants (each ensures one unit
off, netFMono strict or without pending <= credit) fail with counterexamples. Earlier: alt/AcctWrong.sol
(5 of 5 harness variants fail, as unknown).

liquidateNetCreditNonIncreasing is stated for acctAnyUser, a ghost nothing writes (arbitrary in every
proof, so the assert holds for every user), because solar-verify applies no lemma under a quantified
goal's own binder (GAPS); the pointwise lemma AcctLemmas.netFMono is applied with a ground use.

Status: ✔ = every obligation of the functions listed proved on 7a2a3254 (take, withdraw, updatePosition,
updatePositionView and the harness in this round's full-tree runs; repay, supplyCollateral,
withdrawCollateral, claimContinuousFee, claimSettlementFee, setConsumed and the rest in the lead's full
run). "(acct tree)" = proved in liquidate's run in the acct tree. Mirror-invariant rows hold because the
invariants are checked at every exit and external call of every function (liquidate's in the acct tree).
Proved: 68 of 81 rules; open: SumOfCreditsAxiomatic (6) and Solvency (4) (GAPS), and the three
liveness rows that rest on the view's succeeds-if.

| Certora spec | Rule / invariant | Status | Where | Notes |
|---|---|---|---|---|
| BalanceEffects | updatePositionEffects | ✔ ported (wrapper) | harness/AcctHarness.sol acctUpdatePosition | ensures over the real _updatePosition from any state satisfying the invariants, created market (Midnight calls it only after touchMarket); timestamp < 2^128 kept as an implication, as Certora requires |
| BalanceEffects | onlyBadDebtDesyncsCreditFromView | ✔ changed form (per write) | acctUpdatePosition, take/withdraw steps, mirrors aCredit/aPending/aLastLf/aLastAcc/aLf | every update leaves the position in sync with the view; take and withdraw then change credit in sync (lastLossFactor == lossFactor, lastAccrual == now); lossFactor changes only in liquidate (aLf) |
| BalanceEffects | withdrawEffects | ✔ changed form (per frame) | BalanceEffects.spec @ withdraw | against the view snapshot taken before withdraw's _updatePosition; withdraw 77 s |
| BalanceEffects | takeEffects | ✔ changed form (per frame) | BalanceEffects.spec @ take | net credit - debt of buyer and seller vs snapshots; other positions vs mirrors |
| BalanceEffects | takeBuyerEffects | ✔ changed form (per frame) | BalanceEffects.spec @ take | |
| BalanceEffects | takeSellerEffects | ✔ changed form (per frame) | BalanceEffects.spec @ take | |
| BalanceEffects | repayEffects | ✔ changed form (per frame) | PostMaturityDebt.spec, BalanceEffects.spec @ repay | repay ✔ (lead's run, 49 s) |
| BalanceEffects | liquidateEffects | ✔ (acct tree) changed form (per frame) | BalanceEffects.spec @ liquidate | |
| BalanceEffects | creditAndDebtUnchangedByOtherFunctions | ✔ changed form (mirror) | aCredit/aDebt invariants | synced only in take, withdraw, repay, liquidate, _updatePosition; checked in every function |
| BalanceEffects | supplyCollateralEffects | ✔ changed form (per frame) | BalanceEffects.spec @ supplyCollateral | lead's run, 4.9 min |
| BalanceEffects | withdrawCollateralCollateralEffects | ✔ changed form (per frame) | BalanceEffects.spec @ withdrawCollateral | lead's run, 3.8 min |
| BalanceEffects | liquidateCollateralEffects | ✔ (acct tree) changed form (per frame) | BalanceEffects.spec @ liquidate | |
| BalanceEffects | collateralUnchangedByOtherFunctions | ✔ changed form (mirror) | aColl invariant | |
| WithdrawableMonotonicity | repayIncreasesWithdrawable | ✔ changed form (per frame) | WithdrawableMonotonicity.spec @ repay | |
| WithdrawableMonotonicity | liquidateIncreasesWithdrawable | ✔ (acct tree) changed form (per frame) | @ liquidate | |
| WithdrawableMonotonicity | withdrawDecreasesWithdrawableExactly | ✔ changed form (per frame) | @ withdraw | |
| WithdrawableMonotonicity | claimContinuousFeeDecreasesWithdrawableExactly | ✔ changed form (per frame) | @ claimContinuousFee | lead's run, 29 s |
| WithdrawableMonotonicity | withdrawableUnchanged | ✔ changed form (mirror) | acctW invariant | |
| WithdrawableMonotonicity | claimDecreasesClaimableSettlementFee | ✔ changed form (per frame) | @ claimSettlementFee | |
| WithdrawableMonotonicity | takeIncreasesClaimableSettlementFee | ✔ changed form (per frame) | @ take | |
| WithdrawableMonotonicity | claimableSettlementFeeUnchanged | ✔ changed form (mirror) | acctCSF invariant | |
| Consume | onlySetConsumedAndTakeChangeConsumed | ✔ changed form (mirror) | aConsumed invariant | |
| Consume | setConsumedOnlyAffectsOnBehalf | ✔ ported | Consume.spec ensures | |
| Consume | takeOnlyAffectsMakerConsumed | ✔ changed form (per frame) | Consume.spec @ take | |
| Consume | consumeNonDecreasing | ✔ changed form (per write) | Consume.spec @ take, setConsumed | |
| Consume | takeConsumedBoundedByMax | ✔ changed form (per frame) | @ take | |
| Consume | takeConsumedDelta | ✔ changed form (per frame) | @ take | |
| Consume | takeConsumedAtMaxUnchangedUnits | ✔ changed form (per frame) | @ take | |
| Consume | takeConsumedAtMaxUnchangedAssets | ✔ changed form (per frame) | @ take | |
| Consume | fullyConsumedOfferRevertsOnNonTrivialTake | ✔ changed form (per frame) | @ take | |
| NetCredit | pendingFeeZeroAfterMaturity | ✔ changed form (inductive step per write) | _updatePosition (UpdatePositionView.spec), acctUpdatePosition; NetCredit.spec @ take, withdraw | each write of pendingFee/lastAccrual keeps lastAccrual >= maturity ==> pendingFee == 0 for the function's market; other writes excluded by the aPending/aLastAcc mirrors |
| NetCredit | maturityBoundedById | ported (auth area) | Midnight.spec mdMat invariant | owned by the auth area; used here |
| NetCredit | netCreditUnaffected | ✔ changed form (per write) | acctUpdatePosition | the only position write outside take/withdraw/liquidate is _updatePosition, which keeps acctVc - acctVp; lossFactor only changes in liquidate (aLf) |
| NetCredit | withdrawDoesNotChangeOtherNetCredit | ✔ changed form (per frame) | NetCredit.spec @ withdraw | |
| NetCredit | withdrawNetCreditNonIncreasing | ✔ changed form (per frame) | NetCredit.spec @ withdraw | |
| NetCredit | takeDoesNotChangeOtherNetCredit | ✔ changed form (per frame) | ContinuousFee.spec @ take | third parties' view inputs unchanged |
| NetCredit | takeNetCreditChangeForBuyerAndSeller | ✔ changed form (per frame) | NetCredit.spec @ take | |
| NetCredit | liquidateWithoutBadDebtDoesNotChangeCredit | ✔ (acct tree) changed form (per frame) | NetCredit.spec @ liquidate | |
| NetCredit | liquidateNetCreditNonIncreasing | ✔ (acct tree) changed form (per frame) | NetCredit.spec @ liquidate | every user of the market |
| ContinuousFee | continuousFeeNotOverchargedForBuyer | ✔ changed form (split) | ContinuousFee.spec @ take | Certora's creditDelta * fee * ttm with creditDelta = buyerCreditIncrease and ttm = ACCT_TTM, each proved; the literal form stays unknown (z3 flattens the products) |
| ContinuousFee | pendingFeeDecreasesProportionallyForSeller | ✔ changed form (per frame) | ContinuousFee.spec @ take | literal form, and the split form |
| ContinuousFee | pendingFeeDecreasesProportionallyOnWithdraw | ✔ changed form (per frame) | ContinuousFee.spec @ withdraw | |
| ContinuousFee | continuousFeeCreditIncreasesByAccruedFees | ✔ changed form (per frame) | ContinuousFee.spec @ take | |
| ContinuousFee | takeDoesNotAffectThirdParties | ✔ changed form (per frame) | ContinuousFee.spec @ take | |
| ContinuousFeeReverts | continuousFeeActivationAddsNoReverts | ✔ changed form | ContinuousFeeReverts.spec @ take | each fee-dependent operation of take is asserted not to revert unless a fee-independent one on the same path does |
| SettlementFeeSpread | makerFavorableRounding | ✔ changed form (per frame) | SettlementFeeSpread.spec @ take | Certora assumes RoundsDown/RoundsUp; here the mulDiv definitions (proved) |
| SettlementFeeSpread | settlementFeeSpreadBounds | ✔ changed form (per frame) | SettlementFeeSpread.spec @ take (AcctLemmas.mulDivSpread); acctSettlementFee succeeds-if | Certora assumes its spread axioms; here proved |
| SettlementFeeSpread | settlementFeeSpreadBoundsNotCreatedMarket | ✔ changed form (per frame) | same assertion | the fee is the one take reads after touchMarket created the market |
| SplitPreservesAccounting | splitPreservesAccounting | ✔ changed form (decomposed) | SplitPreservesAccounting.spec @ take; acctSplitAccounting; acctView | take's accounting as a function of the up-to-date state; second take starts in sync (acctView); composition lemma proved |
| SplitDoesNotPunishMakerOrFavorTaker | splitDoesNotPunishMakerOrFavorTaker | ✔ changed form (decomposed) | SplitPreservesAccounting.spec @ take; acctSplitAssets | assets are mulDivDown/Up of units at prices fixed within the block; additivity lemma proved |
| SumOfCreditsAxiomatic | preciseCreditCorrect | not ported | GAPS.md | needs an exact rational ghost (or a ghost constant divisible by every factor) |
| SumOfCreditsAxiomatic | sumOfCreditsLeTotalUnits | not ported | GAPS.md | |
| SumOfCreditsAxiomatic | sumOfCreditsLeTotalUnitsPreservedByLiquidate | not ported | GAPS.md | |
| SumOfCreditsAxiomatic | sumOfCreditsLeTotalUnitsPreservedByTake | not ported | GAPS.md | |
| SumOfCreditsAxiomatic | sumPreciseCreditDivIndexIsSum | not ported | GAPS.md | |
| SumOfCreditsAxiomatic | positionCreditPlusContinuousFeeLeTotalUnits | not ported | GAPS.md | assumed by Certora's updatePositionDoesNotRevert and withdrawDoesNotRevert; kept as their precondition here |
| Solvency | pendingFeeReceiptZero | not ported | GAPS.md | |
| Solvency | tokenBalanceCorrect | not ported | GAPS.md | |
| Solvency | flashLoansPaidBack | not ported | GAPS.md | |
| Solvency | flashLoansZero | not ported | GAPS.md | |
| UpdateBeforeCredit | creditNotStoredBeforeUpdate | ✔ changed form | UpdateBeforeCredit.spec | stores outside take/withdraw/_updatePosition excluded by aCredit; take/withdraw store sites asserted (withdraw ✔) |
| UpdateBeforeCredit | creditNotLoadedBeforeUpdate | ✔ changed form | UpdateBeforeCredit.spec | load sites in take/withdraw asserted; that no other function loads credit (besides _updatePosition, hasCredit, updatePositionView, getters, which Certora excludes too) is by inspection |
| UpdatePositionView | preciseCreditCorrect | ✔ changed form | acctView | the exact-division ghost only serves the slashing bound, stated cross-multiplied |
| UpdatePositionView | noCreditWhenLastLossFactorMaxed | ✔ ported | UpdatePositionView.spec invariant | AcctLemmas.mulDivDownZeroBGuarded in updatePositionView (closes updatePosition and withdraw) |
| UpdatePositionView | updatePositionViewProperties | ✔ ported (wrapper) | acctView | |
| UpdatePositionView | updatePositionViewEqualsCreditWhenSynced | ✔ ported (wrapper) | acctView | |
| LossFactor | onlyLiquidateChangesMarketLossFactor | ✔ changed form (mirror) | aLf invariant (Midnight.spec) | |
| LossFactor | lossFactorChangesIffBadDebt | ✔ (acct tree) changed form (per frame) | LossFactor.spec @ liquidate | |
| LossFactor | updatePositionSyncsLastLossFactor | ✔ ported (wrapper) | acctUpdatePosition | |
| LossFactor | updatePositionDoesNotRevert | open: ported (wrapper), unknown | acctUpdatePosition succeeds-if | under Certora's precondition continuousFeeCredit + postSlashCredit <= totalUnits (SumOfCredits); the succeeds-if obligation is unknown at 300 s (acctUpdatePosition), its ensures all prove |
| LossFactor | updatePositionViewDoesNotRevert | open: ported (wrapper), unknown | acctView succeeds-if | unknown at 300 s |
| LossFactor | updatePositionIsIdempotent | ✔ ported (wrapper) | acctUpdateTwice | |
| LossFactor | updatePositionPreservesCreditWhenLossIndexCurrent | ✔ ported (wrapper) | acctUpdatePosition | |
| LossFactor | updatePositionPreservesContinuousFeeCreditWhenLastAccrualIsUpToDate | ✔ ported (wrapper) | acctUpdatePosition | |
| LossFactor | liquidateLossFactorDoesNotRevert | ✔ (acct tree) changed form (per operation, up to the token transfers) | LossFactor.spec @ liquidate (ACCT_LLIVE), loop invariant | any collateralIndex below the collateral count (Certora: 0); the transfers, which Certora summarizes as non-reverting, are left out (GAPS) |
| LossFactor | withdrawDoesNotRevert | open: changed form (per operation, up to the token transfer) | LossFactor.spec @ withdraw (ACCT_WLIVE); acctUpdatePosition succeeds-if for the update | the authorization require is the precondition, touchMarket on a created market skips its only reverting branch, _updatePosition by its wrapper's succeeds-if from the same state, withdraw's own operations asserted; the transfer left out (Certora: NONDET) |
| PostMaturityDebt | debtCannotIncreasePostMaturity | ✔ changed form (mirror + per write) | PostMaturityDebt.spec | |
| PostMaturityWithdrawable | withdrawableOnlyDecreasesOnWithdrawOrClaimContinuousFee | ✔ changed form (mirror + per write) | WithdrawableMonotonicity.spec, PostMaturityWithdrawable.spec | |
| PostMaturityWithdrawable | withdrawDecreaseBoundedByCredit | ✔ changed form (per frame) | PostMaturityWithdrawable.spec @ withdraw | |
| PostMaturityWithdrawable | claimContinuousFeeDecreaseBoundedByCredit | ✔ changed form (per frame) | @ claimContinuousFee | |
| PostMaturityWithdrawable | totalUnitsCannotIncreasePostMaturity | ✔ changed form (mirror + per write) | PostMaturityWithdrawable.spec | |
| SplitPreservesAccounting | (composition lemma) | ✔ lemma | AcctHarness.acctSplitAccounting | |
| SplitDoesNotPunishMakerOrFavorTaker | (assets lemma) | ✔ lemma | AcctHarness.acctSplitAssets | |

## Bitmap (gaps)

Certora conf: Bitmap.conf (loop_iter 2, optimistic_loop, optimistic_hashing, precise_bitwise_ops,
rule_sanity basic); CollateralBitmap.conf (loop_iter 2, optimistic_loop, -depth 5 -mediumTimeout 20
-timeout 3600, multicall deleted, prices PER_CALLEE_CONSTANT, mulDiv/toId/tickToPrice summarized).
solar-verify: `--timeout 60000`, wall times on the shared 4-CPU box. Non-vacuity: every rule's
deliberately wrong variant (an assert weakened by one: bit >= 127, count <= 127, msb < 127,
msb(0) == 0, ...) fails with a counterexample.

| Certora spec | Rule / invariant | Status | Where | Notes |
|---|---|---|---|---|
| Bitmap.spec | zeroBitmapEmpty | ✔ ported | harness/BitmapHarness.sol zeroBitmapEmpty | 0.03 s |
| Bitmap.spec | getBitmapOutOfRange | ✔ ported | BitmapHarness.getBitmapOutOfRange | 2.7 s |
| Bitmap.spec | setBitSetsBit | ✔ ported | BitmapHarness.setBitSetsBit | 41 s. The count relation rests on PopLemmas.addBit (proved, 115 s): countBits is the composition of its four SWAR stages (compose, 25 s), and setting a clear bit adds one to its 2-bit field, nibble, byte and the sum (l1-l4, 57/44/45/10 s), each stage keeping its fields small enough not to carry. Unbounded: no loop_iter. |
| Bitmap.spec | clearBitClearsBit | ✔ ported | BitmapHarness.clearBitClearsBit | 116 s; PopLemmas.addBit applied to the cleared bitmap. Wrong variants of both count relations (+2, -1 when clear) fail with a counterexample. |
| Bitmap.spec | countBitsAtMost128 | ✔ ported | BitmapHarness.countBitsAtMost128 | 18 s |
| Bitmap.spec | countBitsPositiveWhenBitSet | ✔ ported | BitmapHarness.countBitsPositiveWhenBitSet | 18 s |
| Bitmap.spec | msbReturnsLargestSetBit | ✔ ported | BitmapHarness.msbReturnsLargestSetBit | 22 s; msb(0) == 2^256 - 1 through the exact clz model (clz(0) = 256) |
| BitmapSummaries.spec | summaryGetBit axiom (no bit of 0) | not needed: proved | BitmapHarness.zeroBitmapEmpty | solar-verify runs UtilsLib's code instead of the summary |
| BitmapSummaries.spec | summaryCountBits axioms (count(0) = 0, <= 128, bit set ==> >= 1) | not needed: proved | zeroBitmapEmpty, countBitsAtMost128, countBitsPositiveWhenBitSet | |
| BitmapSummaries.spec | summarySetBit / summaryClearBit | not needed: proved | setBitSetsBit, clearBitClearsBit | the code runs instead of the summary |
| BitmapSummaries.spec | summaryMsb | not needed: proved | msbReturnsLargestSetBit | |
| CollateralBitmap.spec | nonZeroCollateralsAreActivated | ✔ ported (strong invariant, every function, multicall kept, no loop bound) | harness/CollateralBitmapHarness.sol, specs/CollateralBitmap.spec, alt/liq-bitmap.spec | For (cbId, cbUser, cbIdx), Midnight ghosts nothing writes, so for every position and index (the constructor check is at their deployment value; every position is zero there). Bit facts at the three bitmap writes from LiqSpec.setBitKeepsIf / clearBitKeepsIf. In the alt tree setBit and clearBit are opaque with their exact contracts and countBits has its zero case as a contract (UtilsLib.countBits verified there, 3 s): see GAPS. 45/45 in 58 s. Wrong variant (activated iff more than 1 unit, CollateralBitmapWrong) fails with a counterexample in supplyCollateral. |
| CollateralBitmap.spec | atMostMaxCollateralsBitsSet | ✔ ported (strong invariant, every function) | CollateralBitmapHarness.sol CollateralCountHarness, harness/CollateralBitmapLemmas.sol | supplyCollateral checks the count after setBit; withdrawCollateral and liquidate only clear, and CollateralBitmapLemmas.clearBitCountLe (from PopLemmas.addBit; 48 s) says clearing never raises the count. 45/45 in 46 s. Wrong variant (at most 15) fails with a counterexample in supplyCollateral. |
| CollateralBitmap.spec | isHealthyEquivalent | ✔ ported, changed form, any number of collaterals | harness/LiqSum.sol MidnightSum.isHealthyEquivalent, isHealthyNoBitmap (Certora's wrapper), alt/liq-sum.spec | Where both return, isHealthy == isHealthyNoBitmap. Requires fixed prices and a bit set exactly where the collateral is nonzero at every index (nonZeroCollateralsAreActivated, ✔ above for every position and index; Certora requires its instances at 0-2 with at most 3 collaterals). isHealthy's contract over LiqSpec.sum to min(length, 128), the wrapper's over the full bitmap to length (and length <= 128 when it returns with debt), LiqSpec.bitmapSumIsFullSum (2 s) equates them. Not ported: Certora's "isHealthyNoBitmap does not revert when isHealthy does not": the wrapper calls the oracles of inactive collaterals, which may revert here (Certora's price summary never does). isHealthy 46 s, isHealthyNoBitmap 1.2 s, the rule 1.6 s. Wrong variants (no bitmap invariant; the wrapper's sum one term short) fail with counterexamples. |

Auth results (4-CPU box shared by six agents; official binary of 23:48 unless noted, the
verify-midnight-gaps binary of 23:32 for the array-literal functions, touchMarket, repay and
claimContinuousFee). Rows marked "(per frame)" or "pending" whose proof is a contract invariant
or mirror hold in every function verified so far: the constructor, every setter and enable*,
claimSettlementFee, claimContinuousFee, setConsumed, setIsAuthorized, touchMarket, repay,
settlementFee, settlementFeeCbps, updatePositionView, isHealthy, toMarket and the getters. Still
open for all of them: take, liquidate, withdraw, supplyCollateral, withdrawCollateral and
flashLoan (time out at 900-1200 s), multicall (no result in 13 min: Houdini over the quantified
invariants) and updatePosition (pendingFee <= credit needs MulDivLemmas' UpResidualBound and
DownArgumentLesserThanDenominatorB; with them in scope the run exceeds 25 min, without them it
fails exactly those two invariants in 133 s). Every ✔ is backed by a wrong variant that fails:
setters (succeeds-if true, wrong ensures, dropped or wrong mirror sync, flipped asserts,
tightened bounds), constructor sync, isolation, settlement fee breakpoints and bounds, the two
NotCreatedMarket wrappers.
Re-run on the gaps binary 3cd0b21c (02:23, Nov 29), all green: src/libraries/TickLib.sol 62 s, TickToPriceRules
(43) 99 s, PriceToTickRules (4) 289 s, TakeAmountsRules (4) 178 s at --timeout 120000. Certora's PriceToTick conf:
loop_iter 14, -timeout 3600.

Auth reruns, shared binary at 40d344ea (plus 4d935d3e/3a1a1670 on origin), auth specs alone,
--timeout 30000, all ✔: constructor 0 s, setConfigurator 1 s, setMarketSettlementFee 5 s,
setDefaultSettlementFee 5 s, claimSettlementFee 5 s, setIsAuthorized 4 s, setConsumed 3 s,
settlementFeeCbps 3 s, authSettlementFee 4 s, authViewUncreated 3 s, authHealthyUncreated 46 s.
Contract-level runs through touchMarket are paused until the verifier regression is fixed.
