# Certora to solar-verify port

| Certora spec | Rule / invariant | Status | Where | Notes |
|---|---|---|---|---|

## calls (Reentrancy, ReentrancyView, ExternalCalls, Reverts, OnlyExplicitPayerCanLoseTokens, Ratification, EmptyOffer, OfferTreeMembership, OfferTreeWellFormed, NoDivisionByZero, NoMultiplicationOverflow)

Specs: specs/Ratification.spec, specs/EmptyOffer.spec, specs/OnlyExplicitPayer.spec (shared tree); alt/Reverts.spec,
alt/ExternalCalls.spec, alt/Reentrancy.spec, alt/NoDivisionByZero.spec, alt/NoMultiplicationOverflow.spec,
alt/OfferTree.spec, alt/Wrong.spec (own trees, run with run-alt.sh NAME -- --only C.fn: Certora gives these confs
their own summaries and ghost knobs, which must not reach the shared tree). Knobs are the opaque functions of
harness/CallsKnobs.sol: every proof holds for all their values, and unlike contract ghosts they keep their
value across external calls. Harnesses: harness/OfferTree.sol (Certora's, imports rebased),
harness/OfferTreeMembership.sol, harness/CallsMidnight.sol, harness/CallsMidnightMath.sol, harness/CallsBitLemmas.sol.

Times are solar-verify wall times on the shared 4-CPU box (six agents running), --timeout 30000-60000 per
obligation, one function per run, binary of 23:48. Certora: optimistic_loop with loop_iter 2 (Reverts,
ExternalCalls, payer, Ratification, EmptyOffer, NoMultiplicationOverflow), 3 (NoDivisionByZero), 4 (OfferTree),
5 (Reentrancy); smt_timeout 7200 for ReentrancyView, Ratification, NoDivisionByZero. solar-verify's loops are
unbounded and multicall is kept (its delegatecall is a reentrant external call).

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
| OfferTreeWellFormed | zeroIsEmpty | ✔ | harness/OfferTree.sol (contract invariant) | Every function, newLeaf included now that hashMarket is modelled (newLeaf 117 s, newInternalNode 5 s). |
| OfferTreeWellFormed | wellFormed | open (changed form) | harness/OfferTree.sol (forall id :: wf(id)) | wf is isWellFormed as one expression, proved equal. Holds in every function but newLeaf, where wf(id) for the new leaf is unknown at 60 s (keccak of the stored pre-image vs HashLib.hashOffer). |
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
| ExternalCalls | liquidateCalls | ✔ | alt/ExternalCalls.spec | liquidate 49 s. |
| ExternalCalls | flashLoanCalls | ✔ | alt/ExternalCalls.spec | Each token twice, the callback once, nothing else, for any number of tokens (Certora: loop_iter 2), with Certora's distinctness requires and hand loop invariants on both loops. flashLoan 153 s. |
| ExternalCalls | claimSettlementFeeCalls | ✔ | alt/ExternalCalls.spec | 0.2 s. |
| ExternalCalls | claimContinuousFeeCalls | ✔ | alt/ExternalCalls.spec | 3.4 s. touchMarket's loop gets ecCalls == old(ecCalls) invariants (its havoc would otherwise reach the frame ghosts). |
| ExternalCalls | isHealthyCalls | ✔ | alt/ExternalCalls.spec | No CALL counted; every view call is to one of the market's oracles. 14 s. |
| ExternalCalls | noExternalCall | ✔ | alt/ExternalCalls.spec | The 13 setters (0.14-0.55 s), updatePosition (4.3 s), touchMarket (0.45 s): no CALL, no view call, no delegatecall counted, and ecG unchanged. View functions make no CALL by the type system. |
| ExternalCalls | multicallCalls | ✔ | alt/ExternalCalls.spec | One delegatecall per batched call, no CALL or view call counted in its own frame; loop invariant ecDelegate == old + i. 3.8 s. |
| ExternalCalls | noOtherCall | changed form | alt/ExternalCalls.spec | Proved: no delegatecall outside multicall in the functions above (ecDelegate unchanged). Structural: no call with value, no callcode. |
| Reentrancy | reentrancySafe | ✔ changed form | alt/Reentrancy.spec | Every storage write statement of the entry points that CALL, and of touchMarket and _updatePosition (Certora excludes both), asserts no CALL ran before it in the frame (ecG). tExchange excluded as by Certora. Write statements listed by hand (each assignment to a state variable in those functions). claimSettlementFee 0.1 s, claimContinuousFee 2 s, withdraw 9 s, repay 0.6 s, supplyCollateral 15 s, withdrawCollateral 54 s, liquidate 66 s, take 64 s (flashLoan writes nothing). |
| ReentrancyView | reentrancyViewSafe | ✔ changed form | alt/Reentrancy.spec | rvStore/rvStatic track a store and a view call after one at the listed view-call statements (ratifier, enter gate whenever set, oracles, liquidator gate); every write asserts !rvStatic; flags start after touchMarket (excluded as by Certora). After take's callbacks rvStatic is restored (only CALLs ran; their callees' frames are not Midnight's). Same runs as reentrancySafe. |
| NoDivisionByZero | noDivisionByZero | ✔ | alt/NoDivisionByZero.spec | requires d != 0 on UtilsLib.mulDivDown/mulDivUp (opaque, Math.spec's exact contract), proved at every call site of every function but liquidate (Certora's rule filters it out too): take 116 s, withdraw 33 s, updatePosition 36 s, touchMarket 26 s, claimContinuousFee 32 s, updatePositionView 10 s, isHealthy 13 s, withdrawCollateral 42 s, supplyCollateral 26 s, repay 9 s; the other functions call no mulDiv. Unbounded (Certora: loop_iter 3). |
| NoDivisionByZero | noDivisionByZeroLiquidate | open | alt/NoDivisionByZero.spec | One mulDivDown call site still unknown at 60 s (245 s total; asserted instances of the created-market facts closed the other). As Certora: liquidated collateral activated with a nonzero price; created-market facts assumed at entry (GAPS "created market facts"); maxLif >= WAD proved, not assumed. |
| NoMultiplicationOverflow | noMultiplicationOverflow | partial | alt/NoMultiplicationOverflow.spec | ✔ touchMarket 12 s, updatePosition 11 s, withdraw 13 s, repay 7.5 s, supplyCollateral 29 s, withdrawCollateral 20 s, claimContinuousFee 18 s; take and liquidate unknown at 60 s (216 s, 322 s with the current binary). Wrong variant (flag asserted right after withdraw's mulDivUp, before toUint128(units)) fails with a counterexample (alt/WrongNMO.spec). Certora's model (mulDiv summaries that do not revert when d != 0, exact when the numerator fits; a flag at each call site whose numerator overflows; collateral * price sites revert); flag asserted false at the end of functions without CALLs and before the first CALL otherwise. As Certora, maturities fit in uint64 and created markets have lltv <= WAD, cursor < WAD (GAPS). |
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
  returns only for `tick <= 6744`, `result == MATH_PRICEOFW(MATH_W(MATH_TARG(tick)))` and
  `result <= 1e18` (Certora's tickToPriceAtMostWad, which TakeAmountsLibInvertibility assumes).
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
| PriceToTick | priceToTickIsMonotonic | ✘ open | harness/PriceToTickRules.sol (not in targets) | needs pure-call linking (GAPS.md, math). The rules' post-loop reasoning is proved once the loop invariants hold (tried: only the loop's preservation stayed unknown); Certora also summarizes tickToPrice by a monotone ghost and unrolls the loop 14 times |
| PriceToTick | priceToTickReturnsATickWithGreaterThanOrEqualPrice | ✘ open | | as above |
| PriceToTick | priceToTickReturnsLowestMultipleOfSpacing | ✘ open | | as above |
| PriceToTick | priceToTickRoundTrip | ✘ open | | as above |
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

Certora confs: loop_iter 2 to 5 with optimistic_loop and optimistic_hashing, mulDiv and maxLif
summarized by ghosts with axioms assumed (MulDivAxioms.spec), the oracle price constant per
oracle, multicall removed, callbacks non-reentrant (HAVOC_ECF) except Healthiness (havoc with
assumed health). Here: loops unbounded, mulDiv is UtilsLib's own code (opaque with an exact
contract, specs/Math.spec) and each axiom used is a proved broadcast lemma
(harness/MulDivLemmas.sol, harness/LiqLemmas.sol), maxLif is the real function, multicall and
reentrancy kept. Target: harness/Liq.sol (MidnightLiq: Midnight plus the lemmas; MidnightNoDebt:
plus the NoDebtWithoutCollateral invariant).

"Frame form": an assert at the function's first non-view external call, where all of its own
storage writes are done (Midnight writes before calling out), comparing against old(), the state
on entry. It states the function's own effect at any reentrancy depth; Certora instead models the
callbacks as non-reentrant.

| Certora spec | Rule / invariant | Status | Where | Notes |
|---|---|---|---|---|
| LiquidationProfitability | liquidationLifRepaidUnits | ported, changed form | specs/LiquidationProfitability.spec | Asserts in liquidate once both amounts are computed. Price: the one liquidate read for collateralIndex (Certora: a per-oracle ghost); maxLif >= WAD proved (LiqLemmas.wadSquaredOverAtMostWad), not assumed. |
| LiquidationProfitability | liquidationLifSeizedAssets | ported, changed form | same | As above. |
| LiquidationBoundedByLIF | liquidationProfitBoundedInputRepaidUnits | ported, changed form | specs/LiquidationBoundedByLIF.spec | Same point and price; no data.length == 0 restriction (Certora's, for performance). |
| LiquidationBoundedByLIF | liquidationProfitBoundedSeizedAssets | ported, changed form | same | Certora needs nonZeroCollateralsAreActivated because its price is the oracle's even for a non-activated collateral; with the price liquidate read (0 then) the bound needs no invariant. |
| LiquidationBoundedByLIF | nonZeroCollateralsAreActivated (requireInvariant) | not needed | - | Proved in CollateralBitmap.spec; nothing here rests on it. |
| Liquidate | liquidateOnlyAffectsBalancesWhenLiquidatable | ported, frame form; weakened in one conjunct | specs/Liquidate.spec | Credit unchanged; debt, collateral and bitmap change only for (id, borrower[, collateralIndex]), debt and collateral only down; debt > 0 and unlocked on entry. 'Liquidatable' is 'matured, or debt > maxDebt' with maxDebt liquidate's own loop over the bitmap; Certora's '!isHealthy' (the same loop in isHealthy) needs a spec-level sum over the bitmap (GAPS). |
| Healthiness | notLiquidatableWhenLocked | ported | specs/Liquidate.spec | liquidate returns only if the borrower was unlocked on entry. |
| Healthiness | stayHealthyLiquidateOtherBorrower | ported, frame form | specs/Liquidate.spec | Another position's debt, bitmap, collateral and lock are unchanged by liquidate, so with fixed prices its health is unchanged (health is a function of exactly these). |
| Healthiness | stayHealthyLiquidateSameBorrower | not ported | GAPS: bitmap sums | Health after seizing is a sum over the bitmap with one term lowered. |
| Healthiness | stayHealthyOrLocked | not ported | GAPS: bitmap sums | supplyCollateral needs the sum to be monotone in one collateral (the other functions only lower debt, re-check health, or leave the position alone). |
| Healthiness | liquidationLockedPreserved | not ported | GAPS: two-state across calls | |
| Healthiness | notLiquidationLocked | not ported | GAPS: two-state across calls | |
| MaxRepaidHealthy | liquidateAtCapRestoresHealth | not ported | GAPS: bitmap sums | |
| NoDebtWithoutCollateral | lockedOrNoDebtWithoutCollateral | ported | harness/Liq.sol (MidnightNoDebt invariant), specs/NoDebtWithoutCollateral.spec (liquidate loop invariant) | Contract invariant: holds on entry and exit of every function and before every external call (strong invariant; havoc at calls as with -havocAllByDefault). |
| NoDebtWithoutCollateral(NativeECF) | liquidationLockClearedAtBoundary | not ported | GAPS: two-state across calls | |
| NoDebtWithoutCollateral(NativeECF) | liquidationLockNeutral | not ported | GAPS: two-state across calls | liquidate's own part is in specs/Liquidate.spec (no lock write before its callbacks). |
| RealizableBadDebt | realizableBadDebtCannotIncrease | not ported | GAPS: bitmap sums | |
| RealizableBadDebt | liquidateRealizesTotalUnits | ported, changed form | specs/Liquidate.spec | totalUnits drops by exactly liquidate's badDebt (Certora's realizableBadDebt wrapper is a verbatim copy of that loop), and badDebt <= debt. Certora's 'badDebt <= totalUnits' follows under its precondition debt <= totalUnits. |
| RealizableBadDebt | healthyHasNoRealizableBadDebt | not ported | GAPS: bitmap sums | Relates isHealthy's loop to the bad-debt loop. |
| RealizableBadDebtLiquidate | liquidateRealizesBadDebt | not ported | GAPS: bitmap sums | |
| RealizableBadDebtLiquidate | liquidateDoesNotIncreaseOtherRealizableBadDebt | ported, frame form | specs/Liquidate.spec | Another position's debt, bitmap and collateral are unchanged by liquidate; its realizable bad debt is a function of these and the fixed prices. |
| PostDropRealizableBadDebt | postDropRbdLiquidateNonIncrease | not ported | GAPS: bitmap sums | |
## auth: Role, OnlyAuthorizedCanChange(UpdatedValues), CreatedMarkets, NotCreatedMarket, SettlementFeeBoundaries, MarketNotReadBeforeCreated, Midnight

Specs: specs/{Role,OnlyAuthorizedCanChange,OnlyAuthorizedCanChangeUpdatedValues,CreatedMarkets,NotCreatedMarket,SettlementFeeBoundaries,Midnight,AuthFrames}.spec, harness/AuthHarness.sol.
"per frame": a rule parametric over every entry point is a ghost mirror (contract invariant
variable == mirror) synced only at annotated points that assert the rule's condition; it holds for
each function's own frame at any reentrancy depth, multicall kept (Certora deletes multicall and
lets no callback reenter).

| Certora spec | Rule / invariant | Status | Where | Notes |
|---|---|---|---|---|
| Role | configuratorCanChangeConfigurator | ✔ | Role.spec setConfigurator | succeeds-if (<=) + ensures (=>, old configurator); non-vacuity: succeeds-if true and configurator != new both fail |
| Role | configuratorCanChangeFeeSetter | ✔ | Role.spec setFeeSetter | as above |
| Role | configuratorCanChangeFeeClaimer | ✔ | Role.spec setFeeClaimer | as above |
| Role | configuratorCanChangeTickSpacingSetter | ✔ | Role.spec setTickSpacingSetter | as above |
| Role | configuratorCanEnableLltv | ✔ | Role.spec enableLltv |  |
| Role | onlyConfiguratorCanChangeConfigurator | ✔ (per frame) | Role.spec invariant configurator == roleCfg; AuthFrames syncs in setConfigurator and the constructor | mirror: every write is synced at an asserted point before the next exit/external call, at any reentrancy depth, multicall kept; non-vacuity: dropped sync and wrong constructor sync fail |
| Role | onlyConfiguratorCanChangeFeeSetter | ✔ (per frame) | Role.spec mirror roleFeeSetter | non-vacuity: assert msg.sender != configurator fails |
| Role | onlyConfiguratorCanChangeFeeClaimer | ✔ (per frame) | Role.spec mirror roleFeeClaimer |  |
| Role | onlyConfiguratorCanChangeTickSpacingSetter | ✔ (per frame) | Role.spec mirror roleTss |  |
| Role | onlyConfiguratorCanEnableLltv | ✔ (per frame) | Role.spec mirror roleLltv | mirror only set to true, so a change is false->true; non-vacuity: sync to false fails |
| Role | configuratorCanEnableLiquidationCursor | ✔ | Role.spec enableLiquidationCursor |  |
| Role | onlyConfiguratorCanEnableLiquidationCursor | ✔ (per frame) | Role.spec mirror roleCursor |  |
| Role | liquidationCursorsOnlyGrow | ✔ (per frame) | Role.spec mirror roleCursor | mirror only set to true |
| Role | liquidationCursorsBelowOne | ✔ | Role.spec invariant | non-vacuity: < WAD - 1 fails |
| Role | feeSetterCanSetMarketSettlementFee | open | Role.spec setMarketSettlementFee | needs the array-literal fix (maxSettlementFee) in the binary |
| Role | feeSetterCanSetDefaultSettlementFee | open | Role.spec setDefaultSettlementFee | needs the array-literal fix in the binary |
| Role | feeSetterCanSetMarketContinuousFee | ✔ | Role.spec setMarketContinuousFee | non-vacuity: succeeds-if without created fails |
| Role | feeSetterCanSetDefaultContinuousFee | ✔ | Role.spec setDefaultContinuousFee |  |
| Role | onlyFeeSetterCanChangeMarketContinuousFeePostCreation | pending | Role.spec mirror roleCf; syncs in setMarketContinuousFee and touchMarket (asserts roleTs[id] == 0) | setter ✔; touchMarket and its callers wait for the perf fix |
| Role | onlyFeeSetterCanChangeDefaultContinuousFee | ✔ (per frame) | Role.spec mirror roleDefCf |  |
| Role | tickSpacingSetterCanSetMarketTickSpacing | ✔ | Role.spec setMarketTickSpacing |  |
| Role | onlyTickSpacingSetterCanChangeMarketTickSpacingPostCreation | pending | Role.spec mirror roleTs | setter ✔; touchMarket waits for the perf fix |
| Role | onlyFeeClaimerCanClaimSettlementFee | ✔ (changed) | Role.spec claimSettlementFee | msg.sender == old(feeClaimer): the token may reenter and change feeClaimer after the check (Certora's tokens cannot) |
| Role | onlyFeeClaimerCanClaimContinuousFee | pending | Role.spec claimContinuousFee | changed as above; waits for touchMarket |
| Role | feeClaimerCanClaimSettlementFee | ✔ (weakened) | Role.spec + AuthFrames claimSettlementFee | => and the claimable effect (asserted at the transfer) proved; <= not provable: the token call may revert; token balance effects not ported (token state is outside Midnight, Certora summarizes transfers in CVL); non-vacuity: amount < claimable fails |
| Role | feeClaimerCanClaimContinuousFee | pending (weakened) | AuthFrames claimContinuousFee | effects asserted at the transfer against values captured after touchMarket; <= and token balances not ported (as above) |
| OnlyAuthorizedCanChange | onlyAuthorizedCanChangeCreditAndDebtExceptLiquidateAndUpdatePosition | pending | OnlyAuthorizedCanChange.spec mirrors aCredit/aDebt; AuthFrames syncs in take, withdraw, repay, liquidate, _updatePosition | per frame, reentrancy kept (Certora: no reentrancy); maker consent is isAuthorized[maker][ratifier] plus the isRatified require; repay waits for perf fix |
| OnlyAuthorizedCanChange | onlyAuthorizedCanChangeCollateralExceptLiquidate | pending | mirror aColl; syncs in supplyCollateral, withdrawCollateral, liquidate |  |
| OnlyAuthorizedCanChange | onlyAuthorizedCanChangeConsumedExceptTake | ✔ setConsumed; take pending | mirror aConsumed | non-vacuity: assert onBehalf == msg.sender fails |
| OnlyAuthorizedCanChange | onlyAuthorizedCanChangeIsAuthorized | ✔ (per frame) | mirror aAuth; assert before the write (pre-state authorization, as Certora) | non-vacuity: sync of the wrong key fails |
| OnlyAuthorizedCanChange | unauthorizedTakeFails | pending | OnlyAuthorizedCanChange.spec take ensures | old(isAuthorized), as Certora reads it before the call |
| OnlyAuthorizedCanChange | setIsAuthorizedIsolation | ✔ | OnlyAuthorizedCanChange.spec setIsAuthorized | non-vacuity: dropping the authorized key from the frame condition fails |
| OnlyAuthorizedCanChangeUpdatedValues | onlyAuthorizedCanChangeUpdatedValuesExceptLiquidate | pending (changed) | mirrors aPending/aLastLf/aLastAcc + aLf; AuthHarness.authUpdateKeepsView | split: writes to the view's inputs only at asserted points or in _updatePosition, which keeps the view (harness); Certora's requires are proved invariants |
| CreatedMarkets | createdMarketsHaveNonEmptyCollaterals | pending (changed) | AuthFrames touchMarket creation point | asserted at creation; with cmWf invariant (created ids pass the creation point) and keccak injectivity of ids |
| CreatedMarkets | createdMarketsHaveSortedCollaterals | pending (changed) | CreatedMarkets.spec loop asserts | adjacent entries, at creation |
| CreatedMarkets | createdMarketsHaveNonZeroCollaterals | pending (changed) | CreatedMarkets.spec | per visited entry |
| CreatedMarkets | createdMarketsHaveEnabledLltv | pending (changed) | CreatedMarkets.spec | per visited entry; tiers never disabled (Role) |
| CreatedMarkets | createdMarketsHaveEnabledLiquidationCursor | pending (changed) | CreatedMarkets.spec | per visited entry; cursors never disabled (Role) |
| CreatedMarkets | createdMarketsHaveMaxLifAtMostTwoWad | pending (changed) | CreatedMarkets.spec | per visited entry |
| CreatedMarkets | createdMarketsRespectMaxLifBound | pending (changed) | CreatedMarkets.spec | per visited entry |
| CreatedMarkets | marketCannotBeDeleted | ✔ setMarketTickSpacing; touchMarket pending | roleTs mirror + nonzero-write asserts | non-vacuity: newTickSpacing > 1 fails |
| CreatedMarkets | marketIsCreatedAfterTouchMarket | pending | CreatedMarkets.spec touchMarket return |  |
| CreatedMarkets | marketIsCreatedAfterTake | pending (per frame) | assert after touchMarket | with marketCannotBeDeleted |
| CreatedMarkets | marketIsCreatedAfterWithdraw | pending (per frame) |  |  |
| CreatedMarkets | marketIsCreatedAfterRepay | pending (per frame) |  |  |
| CreatedMarkets | marketIsCreatedAfterSupplyCollateral | pending (per frame) |  |  |
| CreatedMarkets | marketIsCreatedAfterWithdrawCollateral | pending (per frame) |  |  |
| CreatedMarkets | marketIsCreatedAfterLiquidate | pending (per frame) |  |  |
| CreatedMarkets | marketIsCreatedAfterClaimContinuousFee | pending (per frame) |  |  |
| CreatedMarkets | marketIsCreatedAfterUpdatePosition | pending (per frame) |  |  |
| CreatedMarkets | onlyTouchMarketCreatesMarket | pending (per frame) | roleTs mirror: the only write from 0 is touchMarket's (asserts roleTs[id] == 0); setMarketTickSpacing asserts roleTs[id] > 0 |  |
| NotCreatedMarket | marketTotalUnitsIsEmptyIfNotCreated | pending | NotCreatedMarket.spec invariant | holds in every cheap function so far |
| NotCreatedMarket | marketWithdrawableIsEmptyIfNotCreated | pending | NotCreatedMarket.spec invariant | holds in every cheap function so far |
| NotCreatedMarket | marketSettlementFeesAreEmptyIfNotCreated | pending | NotCreatedMarket.spec invariant | holds in every cheap function so far |
| NotCreatedMarket | marketContinuousFeeIsEmptyIfNotCreated | pending | NotCreatedMarket.spec invariant | holds in every cheap function so far |
| NotCreatedMarket | marketContinuousFeeCreditIsEmptyIfNotCreated | pending | NotCreatedMarket.spec invariant | holds in every cheap function so far |
| NotCreatedMarket | marketLossFactorIsEmptyIfNotCreated | pending | NotCreatedMarket.spec invariant | holds in every cheap function so far |
| NotCreatedMarket | marketCreditIsEmptyIfNotCreated | pending | NotCreatedMarket.spec invariant | holds in every cheap function so far |
| NotCreatedMarket | marketDebtIsEmptyIfNotCreated | pending | NotCreatedMarket.spec invariant | holds in every cheap function so far |
| NotCreatedMarket | marketCollateralBitmapAreEmptyIfNotCreated | pending | NotCreatedMarket.spec invariant | holds in every cheap function so far |
| NotCreatedMarket | marketPendingFeeIsEmptyIfNotCreated | pending | NotCreatedMarket.spec invariant | holds in every cheap function so far |
| NotCreatedMarket | marketLastContinuousFeeAccrualIsEmptyIfNotCreated | pending | NotCreatedMarket.spec invariant | holds in every cheap function so far |
| NotCreatedMarket | marketCollateralIsEmptyIfNotCreated | pending | NotCreatedMarket.spec invariant | holds in every cheap function so far |
| NotCreatedMarket | positionLastLossFactorIsEmptyIfNotCreated | pending | NotCreatedMarket.spec invariant | holds in every cheap function so far |
| NotCreatedMarket | updatePositionViewIsZeroIfMarketNotCreated | pending | AuthHarness.authViewUncreated |  |
| NotCreatedMarket | marketIsHealthyIfNotCreated | pending | AuthHarness.authHealthyUncreated |  |
| SettlementFeeBoundaries | defaultSettlementFeePerIndexBound | pending | SettlementFeeBoundaries.spec invariant | needs the array-literal fix for setDefaultSettlementFee |
| SettlementFeeBoundaries | marketSettlementFeePerIndexBound | pending | SettlementFeeBoundaries.spec invariant | no preserved block needed: the default bound is an invariant too |
| SettlementFeeBoundaries | newMarketSettlementFeesMatchDefault | pending (per frame) | AuthFrames touchMarket creation point |  |
| SettlementFeeBoundaries | onlyFeeSetterCanChangeDefaultSettlementFees | pending (per frame) | mirror sfDef | needs the array-literal fix |
| SettlementFeeBoundaries | onlyFeeSetterCanChangeMarketSettlementFeesPostCreation | pending (per frame) | mirror sfMk |  |
| SettlementFeeBoundaries | settlementFeeAtBreakpoint | pending | AuthHarness.authSettlementFee |  |
| SettlementFeeBoundaries | settlementFeeIsBoundedByBreakpointFees | pending | AuthHarness.authSettlementFee | Certora loop_iter 3; here no loops are involved |
| MarketNotReadBeforeCreated | marketNotReadBeforeCreated | not ported |  | needs storage-read hooks (GAPS.md); every non-getter entry point reads market fields only after touchMarket or a tickSpacing > 0 require, but this is not machine-checked |
| Midnight | takeInputOutputConsistency | pending (per frame) | Midnight.spec take ensures + AuthFrames take sync | claimable spread asserted before the first callback (callbacks may reenter afterwards) |
| Midnight | liquidateInputOutputConsistency | pending | Midnight.spec liquidate ensures |  |
| Midnight | marketLossFactorMonotonicallyIncreases | pending (per frame) | mirror aLf, asserted at liquidate's sync |  |
| Midnight | lastLossFactorMonotonicallyIncreases | pending (per frame) | mirror aLastLf, asserted at _updatePosition's sync |  |
| Midnight | creditAndDebtCannotIncreaseWhenLossFactorIsMaxed | pending (per frame) | MD_MAXED_OK at every credit/debt sync | loss factor as of the frame's last consistent state |
| Midnight | totalUnitsEqualsSumNegativeDebtPlusWithdrawable | pending | ghost mdSumDebt updated at each debt sync |  |
| Midnight | defaultContinuousFeeBoundedAll | ✔ setters | Midnight.spec invariant | non-vacuity: strict bound fails |
| Midnight | continuousFeeBounded | pending | Midnight.spec invariant | no preserved block needed |
| Midnight | maturityBoundedById | pending | ghost mdMat, __time | mdMat linked to each market by one @custom:assume at touchMarket's return, as Certora's summaryToId require: toId injectivity is not provable in solar-verify (GAPS.md) |
| Midnight | pendingContinuousFeeBoundedByCredit | pending | Midnight.spec invariant |  |
| Midnight | noRemainingContinuousFeeWithoutCredit | pending | Midnight.spec invariant (rule as invariant) |  |
| Midnight | lastLossFactorLeqMarketLossFactor | pending | Midnight.spec invariant |  |
| Midnight | noCreditAndDebt | pending | Midnight.spec invariant |  |
| Midnight | enabledLltvIsLessThanOrEqualToOne | ✔ | Midnight.spec invariant |  |
| Midnight | enabledLiquidationCursorsIsLessThanOne | ✔ | Role.spec invariant (same as liquidationCursorsBelowOne) |  |
## acct (accounting and fees)

Specs: specs/Acct.spec (mirrors acctW/acctTU/acctCSF, view macros, view snapshots), one
specs/<Certora spec>.spec per Certora file, harness/AcctHarness.sol (MidnightAcct: wrappers over
_updatePosition and updatePositionView, with the mulDiv lemmas they use), alt/acct.spec (the acct
specs alone) and alt/AcctWrong.sol (non-vacuity variants). The position and consumed mirrors are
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


Results (gaps binary c9111c5e, full tree: every area's specs, --jobs 1, shared 4-CPU box at load
7-11; Certora's confs use loop_iter 1-2 with optimistic_loop and smt_timeout 600-7200 s):
acctUpdatePosition 74 obligations 86 s, acctView 66 obligations 27 s (timeout 90 s; unknown at 30 s
on the cross-multiplied bound), acctUpdateTwice 62 obligations 23 s, setConsumed 60 obligations
13 s, claimSettlementFee 117 obligations 14 s, acctSplitAccounting 13 s, acctSplitAssets 12 s.
Contract-level functions that run touchMarket (take, withdraw, repay, liquidate, claimContinuousFee,
supplyCollateral, withdrawCollateral) did not finish in 40-50 min each in the full tree (each
obligation carries every area's quantified invariants); with only the acct specs, claimContinuousFee
(85 obligations, 3.5 min), repay (95, 5 min) and supplyCollateral (82, 5 min) verified on the first
pass of these specs, before they moved onto the auth area's mirrors. Every function, verified or
not, spends at least --timeout on the "returns normally" check (reported to the verifier owner).
Non-vacuity: alt/AcctWrong.sol (wrong variants of acctUpdatePosition's and acctView's ensures,
in the same harness and state) is not proved (5 of 5 fail, as unknown: Z3 gives no model under the
quantified invariants), while the correct ensures are: the context is not contradictory.

| Certora spec | Rule / invariant | Status | Where | Notes |
|---|---|---|---|---|
| BalanceEffects | updatePositionEffects | ✔ ported (wrapper) | harness/AcctHarness.sol acctUpdatePosition | ensures over the real _updatePosition from any state satisfying the invariants, created market (Midnight calls it only after touchMarket); timestamp < 2^128 kept as an implication, as Certora requires; acctUpdatePosition 86 s |
| BalanceEffects | onlyBadDebtDesyncsCreditFromView | changed form, specced, not run yet | acctUpdatePosition + mirrors aCredit/aPending/aLastLf/aLastAcc/aLf | per write: every update leaves the position in sync with the view (acctVc == credit); take/withdraw then change credit with lastLossFactor == lossFactor and lastAccrual == now; lossFactor changes only in liquidate (aLf) |
| BalanceEffects | withdrawEffects | changed form (per frame), specced, not run yet | BalanceEffects.spec @ withdraw emit | against the view snapshot acctSnapVC/VF taken before withdraw's _updatePosition |
| BalanceEffects | takeEffects | changed form (per frame), specced, not run yet | BalanceEffects.spec @ take | net credit - debt of buyer/seller vs snapshots; other positions vs mirrors |
| BalanceEffects | takeBuyerEffects | changed form (per frame), specced, not run yet | BalanceEffects.spec @ take |  |
| BalanceEffects | takeSellerEffects | changed form (per frame), specced, not run yet | BalanceEffects.spec @ take |  |
| BalanceEffects | repayEffects | changed form (per frame), specced, not run yet | PostMaturityDebt.spec, BalanceEffects.spec @ repay |  |
| BalanceEffects | liquidateEffects | changed form (per frame), specced, not run yet | BalanceEffects.spec @ liquidate |  |
| BalanceEffects | creditAndDebtUnchangedByOtherFunctions | changed form (mirror), specced, not run yet | aCredit/aDebt invariants | synced only in take, withdraw, repay, liquidate, _updatePosition |
| BalanceEffects | supplyCollateralEffects | changed form (per frame), specced, not run yet | BalanceEffects.spec @ supplyCollateral |  |
| BalanceEffects | withdrawCollateralCollateralEffects | changed form (per frame), specced, not run yet | BalanceEffects.spec @ withdrawCollateral |  |
| BalanceEffects | liquidateCollateralEffects | changed form (per frame), specced, not run yet | BalanceEffects.spec @ liquidate |  |
| BalanceEffects | collateralUnchangedByOtherFunctions | changed form (mirror), specced, not run yet | aColl invariant |  |
| WithdrawableMonotonicity | repayIncreasesWithdrawable | changed form (per frame), specced, not run yet | WithdrawableMonotonicity.spec @ repay |  |
| WithdrawableMonotonicity | liquidateIncreasesWithdrawable | changed form (per frame), specced, not run yet | @ liquidate |  |
| WithdrawableMonotonicity | withdrawDecreasesWithdrawableExactly | changed form (per frame), specced, not run yet | @ withdraw |  |
| WithdrawableMonotonicity | claimContinuousFeeDecreasesWithdrawableExactly | changed form (per frame), specced, not run yet | @ claimContinuousFee |  |
| WithdrawableMonotonicity | withdrawableUnchanged | changed form (mirror), specced, not run yet | acctW invariant |  |
| WithdrawableMonotonicity | claimDecreasesClaimableSettlementFee | ✔ changed form (per frame) | @ claimSettlementFee | claimSettlementFee 14 s |
| WithdrawableMonotonicity | takeIncreasesClaimableSettlementFee | changed form (per frame), specced, not run yet | @ take |  |
| WithdrawableMonotonicity | claimableSettlementFeeUnchanged | changed form (mirror), specced, not run yet | acctCSF invariant |  |
| Consume | onlySetConsumedAndTakeChangeConsumed | changed form (mirror), specced, not run yet | aConsumed invariant |  |
| Consume | setConsumedOnlyAffectsOnBehalf | ✔ ported | Consume.spec ensures | setConsumed 13 s |
| Consume | takeOnlyAffectsMakerConsumed | changed form (per frame), specced, not run yet | Consume.spec @ take |  |
| Consume | consumeNonDecreasing | changed form (per write), specced, not run yet | Consume.spec @ take, setConsumed |  |
| Consume | takeConsumedBoundedByMax | changed form (per frame), specced, not run yet | @ take |  |
| Consume | takeConsumedDelta | changed form (per frame), specced, not run yet | @ take |  |
| Consume | takeConsumedAtMaxUnchangedUnits | changed form (per frame), specced, not run yet | @ take |  |
| Consume | takeConsumedAtMaxUnchangedAssets | changed form (per frame), specced, not run yet | @ take |  |
| Consume | fullyConsumedOfferRevertsOnNonTrivialTake | changed form (per frame), specced, not run yet | @ take |  |
| NetCredit | pendingFeeZeroAfterMaturity | changed form (inductive step per write), specced, not run yet | acctUpdatePosition; NetCredit.spec @ take, withdraw | each write of pendingFee/lastAccrual keeps lastAccrual >= maturity ==> pendingFee == 0 for the function's market (the market with that id); other writes excluded by the aPending/aLastAcc mirrors |
| NetCredit | maturityBoundedById | ported (auth area), specced, not run yet | Midnight.spec mdMat invariant | owned by the auth area (agent 3); used here |
| NetCredit | netCreditUnaffected | changed form (per write), specced, not run yet | acctUpdatePosition | the only position write outside take/withdraw/liquidate is _updatePosition, which keeps acctVc - acctVp; lossFactor only changes in liquidate (aLf) |
| NetCredit | withdrawDoesNotChangeOtherNetCredit | changed form (per frame), specced, not run yet | NetCredit.spec @ withdraw | no other position's view inputs nor any lossFactor change |
| NetCredit | withdrawNetCreditNonIncreasing | changed form (per frame), specced, not run yet | NetCredit.spec @ withdraw | stored credit - pending after (in sync with the view after the update) <= snapshot |
| NetCredit | takeDoesNotChangeOtherNetCredit | changed form (per frame), specced, not run yet | ContinuousFee.spec @ take | third parties' view inputs unchanged |
| NetCredit | takeNetCreditChangeForBuyerAndSeller | changed form (per frame), specced, not run yet | NetCredit.spec @ take |  |
| NetCredit | liquidateWithoutBadDebtDoesNotChangeCredit | changed form (per frame), specced, not run yet | NetCredit.spec @ liquidate | liquidate writes no position view input and no other market's lossFactor |
| NetCredit | liquidateNetCreditNonIncreasing | not ported yet | | needs a forall-users bound on the view under a lossFactor increase (mulDivUp Lipschitz in b); not written |
| ContinuousFee | continuousFeeNotOverchargedForBuyer | changed form (per frame), specced, not run yet | ContinuousFee.spec @ take |  |
| ContinuousFee | pendingFeeDecreasesProportionallyForSeller | changed form (per frame), specced, not run yet | ContinuousFee.spec @ take |  |
| ContinuousFee | pendingFeeDecreasesProportionallyOnWithdraw | changed form (per frame), specced, not run yet | ContinuousFee.spec @ withdraw |  |
| ContinuousFee | continuousFeeCreditIncreasesByAccruedFees | changed form (per frame), specced, not run yet | ContinuousFee.spec @ take |  |
| ContinuousFee | takeDoesNotAffectThirdParties | changed form (per frame), specced, not run yet | ContinuousFee.spec @ take |  |
| ContinuousFeeReverts | continuousFeeActivationAddsNoReverts | changed form, specced, not run yet | ContinuousFeeReverts.spec @ take | each fee-dependent operation of take is asserted not to revert unless a fee-independent one on the same path does |
| SettlementFeeSpread | makerFavorableRounding | changed form (per frame), specced, not run yet | SettlementFeeSpread.spec @ take |  |
| SettlementFeeSpread | settlementFeeSpreadBounds | changed form (per frame), specced, not run yet | SettlementFeeSpread.spec @ take; settlementFee succeeds-if |  |
| SettlementFeeSpread | settlementFeeSpreadBoundsNotCreatedMarket | changed form (per frame), specced, not run yet | same assertion | the fee is the one take reads after touchMarket created the market |
| SplitPreservesAccounting | splitPreservesAccounting | changed form (decomposed), specced, not run yet | SplitPreservesAccounting.spec @ take; acctSplitAccounting; acctView | take's accounting as a function of the up-to-date state; second take starts in sync (acctView); composition lemma proved |
| SplitDoesNotPunishMakerOrFavorTaker | splitDoesNotPunishMakerOrFavorTaker | changed form (decomposed), specced, not run yet | SplitPreservesAccounting.spec @ take; acctSplitAssets | assets are mulDivDown/Up of units at prices fixed within the block; additivity lemma proved |
| SumOfCreditsAxiomatic | preciseCreditCorrect | not ported | GAPS.md | needs an exact rational ghost (or a ghost constant divisible by every factor) |
| SumOfCreditsAxiomatic | sumOfCreditsLeTotalUnits | not ported | GAPS.md |  |
| SumOfCreditsAxiomatic | sumOfCreditsLeTotalUnitsPreservedByLiquidate | not ported | GAPS.md |  |
| SumOfCreditsAxiomatic | sumOfCreditsLeTotalUnitsPreservedByTake | not ported | GAPS.md |  |
| SumOfCreditsAxiomatic | sumPreciseCreditDivIndexIsSum | not ported | GAPS.md |  |
| SumOfCreditsAxiomatic | positionCreditPlusContinuousFeeLeTotalUnits | not ported | GAPS.md |  |
| Solvency | pendingFeeReceiptZero | not ported | GAPS.md | |
| Solvency | tokenBalanceCorrect | not ported | GAPS.md | |
| Solvency | flashLoansPaidBack | not ported | GAPS.md | |
| Solvency | flashLoansZero | not ported | GAPS.md | |
| UpdateBeforeCredit | creditNotStoredBeforeUpdate | changed form, specced, not run yet | UpdateBeforeCredit.spec | stores outside take/withdraw/_updatePosition excluded by aCredit; take/withdraw store sites asserted |
| UpdateBeforeCredit | creditNotLoadedBeforeUpdate | changed form, specced, not run yet | UpdateBeforeCredit.spec | load sites in take/withdraw asserted; that no other function loads credit (besides _updatePosition, hasCredit, updatePositionView, getters, which Certora excludes too) is by inspection |
| UpdatePositionView | preciseCreditCorrect | ✔ changed form | acctView | the exact-division ghost only serves the slashing bound, stated cross-multiplied (acctView 27 s) |
| UpdatePositionView | noCreditWhenLastLossFactorMaxed | ported, specced, not run yet | UpdatePositionView.spec invariant |  |
| UpdatePositionView | updatePositionViewProperties | ✔ ported (wrapper) | acctView | acctView 27 s |
| UpdatePositionView | updatePositionViewEqualsCreditWhenSynced | ✔ ported (wrapper) | acctView | acctView 27 s |
| LossFactor | onlyLiquidateChangesMarketLossFactor | changed form (mirror), specced, not run yet | aLf invariant (Midnight.spec) |  |
| LossFactor | lossFactorChangesIffBadDebt | changed form (per frame), specced, not run yet | LossFactor.spec @ liquidate |  |
| LossFactor | updatePositionSyncsLastLossFactor | ✔ ported (wrapper) | acctUpdatePosition | acctUpdatePosition 86 s |
| LossFactor | updatePositionDoesNotRevert | ✔ ported (wrapper) | acctUpdatePosition succeeds-if | under Certora's precondition continuousFeeCredit + postSlashCredit <= totalUnits (SumOfCredits); acctUpdatePosition 86 s |
| LossFactor | updatePositionViewDoesNotRevert | ✔ ported (wrapper) | acctView succeeds-if | acctView 27 s |
| LossFactor | updatePositionIsIdempotent | ✔ ported (wrapper) | acctUpdateTwice | acctUpdateTwice 23 s |
| LossFactor | updatePositionPreservesCreditWhenLossIndexCurrent | ✔ ported (wrapper) | acctUpdatePosition | acctUpdatePosition 86 s |
| LossFactor | updatePositionPreservesContinuousFeeCreditWhenLastAccrualIsUpToDate | ✔ ported (wrapper) | acctUpdatePosition | acctUpdatePosition 86 s |
| LossFactor | liquidateLossFactorDoesNotRevert | not ported | GAPS.md | |
| LossFactor | withdrawDoesNotRevert | not ported | GAPS.md | |
| PostMaturityDebt | debtCannotIncreasePostMaturity | changed form (mirror + per write), specced, not run yet | PostMaturityDebt.spec |  |
| PostMaturityWithdrawable | withdrawableOnlyDecreasesOnWithdrawOrClaimContinuousFee | changed form (mirror + per write), specced, not run yet | WithdrawableMonotonicity.spec, PostMaturityWithdrawable.spec |  |
| PostMaturityWithdrawable | withdrawDecreaseBoundedByCredit | changed form (per frame), specced, not run yet | PostMaturityWithdrawable.spec @ withdraw |  |
| PostMaturityWithdrawable | claimContinuousFeeDecreaseBoundedByCredit | changed form (per frame), specced, not run yet | @ claimContinuousFee |  |
| PostMaturityWithdrawable | totalUnitsCannotIncreasePostMaturity | changed form (mirror + per write), specced, not run yet | PostMaturityWithdrawable.spec |  |
| SplitPreservesAccounting | (composition lemma) | ✔ lemma | AcctHarness.acctSplitAccounting 13 s | take's functional accounting asserts in SplitPreservesAccounting.spec not run yet |
| SplitDoesNotPunishMakerOrFavorTaker | (assets lemma) | ✔ lemma | AcctHarness.acctSplitAssets 12 s | |
| Solvency | pendingFeeReceiptZero | not ported yet |  |  |
| Solvency | tokenBalanceCorrect | not ported yet |  |  |
| Solvency | flashLoansPaidBack | not ported yet |  |  |
| Solvency | flashLoansZero | not ported yet |  |  |
| UpdateBeforeCredit | creditNotStoredBeforeUpdate | changed form | UpdateBeforeCredit.spec | stores outside take/withdraw/_updatePosition excluded by aCredit; take/withdraw store sites asserted |
| UpdateBeforeCredit | creditNotLoadedBeforeUpdate | changed form | UpdateBeforeCredit.spec | load sites in take/withdraw asserted; that no other function loads credit (besides _updatePosition, hasCredit, updatePositionView, getters, which Certora excludes too) is by inspection |
| UpdatePositionView | preciseCreditCorrect | changed form | acctView | the exact-division ghost only serves the slashing bound, stated cross-multiplied |
| UpdatePositionView | noCreditWhenLastLossFactorMaxed | ported | UpdatePositionView.spec invariant |  |
| UpdatePositionView | updatePositionViewProperties | ported (wrapper) | acctView |  |
| UpdatePositionView | updatePositionViewEqualsCreditWhenSynced | ported (wrapper) | acctView |  |
| LossFactor | onlyLiquidateChangesMarketLossFactor | changed form (mirror) | aLf invariant (Midnight.spec) |  |
| LossFactor | lossFactorChangesIffBadDebt | changed form (per frame) | LossFactor.spec @ liquidate |  |
| LossFactor | updatePositionSyncsLastLossFactor | ported (wrapper) | acctUpdatePosition |  |
| LossFactor | updatePositionDoesNotRevert | ported (wrapper) | acctUpdatePosition succeeds-if | under Certora's precondition continuousFeeCredit + postSlashCredit <= totalUnits (SumOfCredits) |
| LossFactor | updatePositionViewDoesNotRevert | ported (wrapper) | acctView succeeds-if |  |
| LossFactor | updatePositionIsIdempotent | ported (wrapper) | acctUpdateTwice |  |
| LossFactor | updatePositionPreservesCreditWhenLossIndexCurrent | ported (wrapper) | acctUpdatePosition |  |
| LossFactor | updatePositionPreservesContinuousFeeCreditWhenLastAccrualIsUpToDate | ported (wrapper) | acctUpdatePosition |  |
| LossFactor | liquidateLossFactorDoesNotRevert | not ported yet |  |  |
| LossFactor | withdrawDoesNotRevert | not ported yet |  |  |
| PostMaturityDebt | debtCannotIncreasePostMaturity | changed form (mirror + per write) | PostMaturityDebt.spec |  |
| PostMaturityWithdrawable | withdrawableOnlyDecreasesOnWithdrawOrClaimContinuousFee | changed form (mirror + per write) | WithdrawableMonotonicity.spec, PostMaturityWithdrawable.spec |  |
| PostMaturityWithdrawable | withdrawDecreaseBoundedByCredit | changed form (per frame) | PostMaturityWithdrawable.spec @ withdraw |  |
| PostMaturityWithdrawable | claimContinuousFeeDecreaseBoundedByCredit | changed form (per frame) | @ claimContinuousFee |  |
| PostMaturityWithdrawable | totalUnitsCannotIncreasePostMaturity | changed form (mirror + per write) | PostMaturityWithdrawable.spec |  |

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
| Bitmap.spec | setBitSetsBit | partial: bit set and other bits kept ✔; count relation open | BitmapHarness.setBitSetsBit | countAfter == countBefore + (wasSet ? 0 : 1) over the SWAR popcount: unknown (z3 Int and bv lowering, 60 s; z3 alone on the lowered query 300 s). GAPS.md: popcount relation |
| Bitmap.spec | clearBitClearsBit | partial: bit cleared and other bits kept ✔; count relation open | BitmapHarness.clearBitClearsBit | as setBitSetsBit |
| Bitmap.spec | countBitsAtMost128 | ✔ ported | BitmapHarness.countBitsAtMost128 | 18 s |
| Bitmap.spec | countBitsPositiveWhenBitSet | ✔ ported | BitmapHarness.countBitsPositiveWhenBitSet | 18 s |
| Bitmap.spec | msbReturnsLargestSetBit | ✔ ported | BitmapHarness.msbReturnsLargestSetBit | 22 s; msb(0) == 2^256 - 1 through the exact clz model (clz(0) = 256) |
| BitmapSummaries.spec | summaryGetBit axiom (no bit of 0) | not needed: proved | BitmapHarness.zeroBitmapEmpty | solar-verify runs UtilsLib's code instead of the summary |
| BitmapSummaries.spec | summaryCountBits axioms (count(0) = 0, <= 128, bit set ==> >= 1) | not needed: proved | zeroBitmapEmpty, countBitsAtMost128, countBitsPositiveWhenBitSet | |
| BitmapSummaries.spec | summarySetBit / summaryClearBit | not needed: bit facts proved, count facts open | setBitSetsBit, clearBitClearsBit | the code runs; the count relation is the open popcount lemma |
| BitmapSummaries.spec | summaryMsb | not needed: proved | msbReturnsLargestSetBit | |
| CollateralBitmap.spec | nonZeroCollateralsAreActivated | ported as a contract invariant (run pending) | harness/CollateralBitmapHarness.sol | every Midnight function, multicall kept, checked before every external call; first run was cut by the machine restart |
| CollateralBitmap.spec | atMostMaxCollateralsBitsSet | not ported | | needs countBits(clearBit(b, i)) <= countBits(b) for withdrawCollateral and liquidate: the same open popcount lemma |
| CollateralBitmap.spec | isHealthyEquivalent | not ported | | relational loop equivalence with a bitmap-free isHealthy (MidnightWrapper); needs the bitmap-sum spec function agent 5 asked for (GAPS.md) |
