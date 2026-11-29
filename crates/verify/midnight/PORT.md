# Certora to solar-verify port

| Certora spec | Rule / invariant | Status | Where | Notes |
|---|---|---|---|---|

## calls (Reentrancy, ReentrancyView, ExternalCalls, Reverts, OnlyExplicitPayerCanLoseTokens, Ratification, EmptyOffer, OfferTreeMembership, OfferTreeWellFormed, NoDivisionByZero, NoMultiplicationOverflow)

Specs: specs/Ratification.spec, specs/EmptyOffer.spec, specs/OnlyExplicitPayer.spec (shared tree);
alt/Reverts.spec, alt/NoDivisionByZero.spec, alt/OfferTree.spec (own trees, run-alt.sh: Certora gives
these confs their own summaries and ghost knobs, which must not reach the shared tree). Knobs are the
opaque functions of harness/CallsKnobs.sol: every proof holds for all their values, and unlike contract
ghosts they keep their value across external calls. Harnesses: harness/OfferTree.sol (Certora's, imports
rebased), harness/OfferTreeMembership.sol, harness/CallsMidnight.sol, harness/CallsMidnightMath.sol.

| Certora spec | Rule / invariant | Status | Where | Notes |
|---|---|---|---|---|
| Ratification | addressZeroCantAuthorize | ported | specs/Ratification.spec (contract invariant) | Checked at every exit and before every external call of every function, multicall kept. Wrong variant (forall a :: !isAuthorized[a][0]) fails on setIsAuthorized with a counterexample. setIsAuthorized 0.04s. |
| Ratification | takeRequiresMakerConsent | ported | specs/Ratification.spec (take ensures) | old(isAuthorized[maker][ratifier]). |
| Ratification | takeRequiresNonZeroMaker | ported | specs/Ratification.spec (take ensures) | From the invariant (proved, not required). |
| EmptyOffer | emptyOfferCantBeTaken | ported | specs/EmptyOffer.spec (take ensures) | No normal return when every field of the offer is zero; without Certora's block.timestamp > 0. |
| OfferTreeWellFormed | zeroIsEmpty | ported | harness/OfferTree.sol (contract invariant) | Holds in every function but newLeaf, which solar-verify does not model yet (GAPS: hashMarket). |
| OfferTreeWellFormed | wellFormed | changed form | harness/OfferTree.sol (contract invariant forall id :: wf(id)) | wf is isWellFormed as one expression; isWellFormed is proved to return wf(id). Unbounded (Certora: loop_iter 4, optimistic). newLeaf not modelled (GAPS: hashMarket), so preservation by newLeaf is open. |
| OfferTreeMembership | membershipSoundness | changed form | harness/OfferTreeMembership.sol, alt/OfferTree.spec | Stated over HashLib.hashOffer's 15-word pre-image (hashOffer = keccak256(abi.encode(OFFER_TYPEHASH, ...)), so it implies Certora's rule) because hashMarket is not modelled. Proof by induction in HashLib.isLeaf's loop, for proofs of any length; blocked: a library loop invariant cannot name the host contract's storage (GAPS). |
| OnlyExplicitPayerCanLoseTokens | takeOnlyExplicitPayer | ported | specs/OnlyExplicitPayer.spec | Allowlist asserted at both safeTransferFrom statements of take: msg.sender when !buy and no buyer callback, the buyer callback (past the require on its CALLBACK_SUCCESS), the maker when buy and no buyer callback. |
| OnlyExplicitPayerCanLoseTokens | otherEntryPointsOnlyPullFromCaller | ported | specs/OnlyExplicitPayer.spec | repay and liquidate pull from payer = callback (past the require on its answer) or msg.sender: asserted. supplyCollateral pulls from msg.sender and flashLoan from callback after the require on its answer: the from argument is syntactically that. Certora's "callbacks only called by their function": each callback interface is called at one statement of its function (onBuy in take, onRepay in repay, onLiquidate in liquidate, onFlashLoan in flashLoan). |
| Reverts | oracleRevertCausesLiquidateRevert | changed form | alt/Reverts.spec | Reverting oracle = assumption after each price() that the oracle is not CallsKnobs.revertingOracle(). Asserted past the price loop: every activated collateral (any of the 128 bits, Certora: loop_iter 2) has a market entry whose oracle is not it. |
| Reverts | oracleRevertCausesCollatActivationRevert | ported | alt/Reverts.spec (supplyCollateral assert) | |
| Reverts | oracleRevertCausesWithdrawCollateralRevert | ported | alt/Reverts.spec (withdrawCollateral asserts) | With debt, past the health check no activated collateral uses the reverting oracle, and every activated collateral but collateralIndex is still activated. |
| Reverts | oracleRevertCausesIsHealthyRevert | ported | alt/Reverts.spec (isHealthy ensures) | |
| Reverts | oracleRevertPreventsTakeWhenSellerHasDebt | changed form | alt/Reverts.spec (take assert at return) | Certora's callbacks are pure; here they reenter anything, so the claim is about the seller's bitmap at the final health check (the post-state). Certora's !liquidationLocked(id, seller) is !wasLocked. |
| Reverts | oracleZeroCausesLiquidateWithRepaidRevert | ported | alt/Reverts.spec (liquidate ensures) | |
| Reverts | oracleZeroCausesIsHealthyReturnFalse | ported | alt/Reverts.spec (isHealthy ensures) | Without Certora's bitmap != 0. |
| Reverts | oracleZeroPreventsWithdrawCollateralWhenBorrowerHasDebt | ported | alt/Reverts.spec (withdrawCollateral assert) | Without Certora's bitmap != 0. |
| Reverts | oracleZeroPreventsTakeWhenSellerHasDebt | changed form | alt/Reverts.spec (take assert at return) | As oracleRevertPreventsTakeWhenSellerHasDebt. |
| Reverts | enterGateBlocksCreditIncrease | changed form | alt/Reverts.spec (take assert before callbacks) | Gate refusal = IEnterGate interface ensures under the knob. Certora asserts after take with pure callbacks; here callbacks reenter, so the claim is per frame: no position of the market gained credit when take's writes are done, before its callbacks. |
| Reverts | enterGateBlocksDebtIncrease | changed form | alt/Reverts.spec (take assert before callbacks) | As above, for debt. |
| Reverts | liquidatorGateBlocksLiquidation | ported | alt/Reverts.spec (liquidate ensures) | |
| Reverts | transferFromRevertPropagation | ported | alt/Reverts.spec (take, repay, supplyCollateral, liquidate ensures) | Reverting transferFrom = assumption at SafeTransferLib.safeTransferFrom's call. |
| Reverts | transferFromRevertPropagationFlashLoan | ported | alt/Reverts.spec (flashLoan ensures) | |
| Reverts | transferRevertPropagation | ported | alt/Reverts.spec (withdraw, withdrawCollateral, claimSettlementFee, claimContinuousFee, liquidate ensures) | claimSettlementFee verified 0.04s. |
| Reverts | transferRevertPropagationFlashLoan | ported | alt/Reverts.spec (flashLoan ensures) | |
| Reverts | callbackRevertOrBadReturnCausesRepayRevert | ported | alt/Reverts.spec | Bad answer = callback interface ensures under the knob; a reverting callback reverts the caller by the language's semantics (no try). |
| Reverts | callbackRevertOrBadReturnCausesLiquidateRevert | ported | alt/Reverts.spec | |
| Reverts | callbackRevertOrBadReturnCausesFlashLoanRevert | ported | alt/Reverts.spec | For any tokens length (Certora: nonempty). |
| Reverts | callbackRevertOrBadReturnCausesTakeRevert | ported | alt/Reverts.spec | Unconditional: the ratifier is always called (Certora: some callback or ratifier nonzero). |
| NoDivisionByZero | noDivisionByZero | ported | alt/NoDivisionByZero.spec | requires d != 0 on UtilsLib.mulDivDown/mulDivUp, proved at every call site of every function but liquidate. |
| NoDivisionByZero | noDivisionByZeroLiquidate | weakened | alt/NoDivisionByZero.spec | Same obligation; as Certora assumes the liquidated collateral activated with a nonzero price. The created market's per-collateral facts (lltv <= WAD, cursor < WAD, lltv * maxLif bound) are assumed at entry, as Certora's summaries do: CreatedMarkets.spec proves them at creation, the link from a later call's market to its creation is GAPS "created market facts". maxLif >= WAD is proved, not assumed. |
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
  `MATH_W` etc. in specs/Math.spec) and `result <= 2^206`. tickToPrice is inlined as before.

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
| PriceToTick | priceToTickIsMonotonic | ✘ open | | needs pure-call linking (GAPS.md, math): priceToTick's loop invariant is in src and must name tickToPrice(mid) as the code computed it; Certora also summarizes tickToPrice by a monotone ghost |
| PriceToTick | priceToTickReturnsATickWithGreaterThanOrEqualPrice | ✘ open | | as above |
| PriceToTick | priceToTickReturnsLowestMultipleOfSpacing | ✘ open | | as above |
| PriceToTick | priceToTickRoundTrip | ✘ open | | as above |
| TakeAmountsLibInvertibility | buyerAssetsReachable | ✘ open (math core proved) | harness/TakeAmountsRules.sol | split: the library's units, the same settlement fee read through the same view call, and take's forward computation replayed; the core lemmas invUpThenDown / invDownThenUp are proved. Blocked on GAPS.md, math: a view call from inlined library code is not tied to the host's identical call, and tickToPrice's two calls meet only through its expanded formula. Certora assumes the fee match (DISPATCHER) and mulDiv axioms |
| TakeAmountsLibInvertibility | sellerAssetsReachable | ✘ open (math core proved) | harness/TakeAmountsRules.sol | as above |
| EcrecoverAuthorizer | effects | ✔ proved (changed form) | specs/Math.spec, EcrecoverAuthorizer.setIsAuthorized | nonce[authorizer] == old + 1 and every other nonce unchanged, asserted just before the call to Midnight.setIsAuthorized, where this frame's effects are complete: that call may reenter (Certora links Midnight's code, which does not) |
| EcrecoverAuthorizer | requiredConditions | ✔ proved (changed form) | specs/Math.spec | ensures block.timestamp <= deadline and authorization.nonce == old(nonce[authorizer]) (so a second call with the same nonce reverts once the nonce moved); the nonce moves to old + 1 by the call to Midnight (see effects) |

Non-vacuity: for every file, deliberately wrong variants (reversed or strict inequalities, off-by-one
constants, a dropped fit requirement, a strict deadline, nonce + 2) were run and none was proved:
counterexamples for MulDivLemmas (5), MulDivRules (5), ExactMathRules (4), TickToPrice maxOutput and
negative-range strict, tickToPriceIsMonotonic strict; unknown (not proved) for tickToPriceAtMostWad strict, expRCore strict, wMono
reversed and the three EcrecoverAuthorizer variants.

Timings (this machine, solar-verify of 23:48 on Nov 28, --jobs 1, --timeout 60000, wall per run.sh
invocation including apply_specs): UtilsLib.mulDivDown/Up 3 s each; MulDivLemmas 46 lemmas 11 s;
MulDivRules 59 functions 47 s; ExactMathRules 4 s; TickLib.wExp contract 122 s; TickToPriceRules
36 functions about 4.5 min (slowest: tickToPriceOf 48 s, wPosStepJumps 23 s with its hints,
tickToPriceAtMostWad 22 s); EcrecoverAuthorizer.setIsAuthorized 8 s. Certora confs: MulDiv loop_iter 2,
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
| Role | onlyConfiguratorCanChangeConfigurator | partial: invariant holds in every verified function, open in the 8 listed below | Role.spec invariant configurator == roleCfg; AuthFrames syncs in setConfigurator and the constructor | mirror: every write is synced at an asserted point before the next exit/external call, at any reentrancy depth, multicall kept; non-vacuity: dropped sync and wrong constructor sync fail |
| Role | onlyConfiguratorCanChangeFeeSetter | partial: invariant holds in every verified function, open in the 8 listed below | Role.spec mirror roleFeeSetter | non-vacuity: assert msg.sender != configurator fails |
| Role | onlyConfiguratorCanChangeFeeClaimer | partial: invariant holds in every verified function, open in the 8 listed below | Role.spec mirror roleFeeClaimer |  |
| Role | onlyConfiguratorCanChangeTickSpacingSetter | partial: invariant holds in every verified function, open in the 8 listed below | Role.spec mirror roleTss |  |
| Role | onlyConfiguratorCanEnableLltv | partial: invariant holds in every verified function, open in the 8 listed below | Role.spec mirror roleLltv | mirror only set to true, so a change is false->true; non-vacuity: sync to false fails |
| Role | configuratorCanEnableLiquidationCursor | ✔ | Role.spec enableLiquidationCursor |  |
| Role | onlyConfiguratorCanEnableLiquidationCursor | partial: invariant holds in every verified function, open in the 8 listed below | Role.spec mirror roleCursor |  |
| Role | liquidationCursorsOnlyGrow | partial: invariant holds in every verified function, open in the 8 listed below | Role.spec mirror roleCursor | mirror only set to true |
| Role | liquidationCursorsBelowOne | partial: invariant holds in every verified function, open in the 8 listed below | Role.spec invariant | non-vacuity: < WAD - 1 fails |
| Role | feeSetterCanSetMarketSettlementFee | ✔ | Role.spec setMarketSettlementFee | needed the array-literal fix (verify-midnight-gaps binary, 14 s) |
| Role | feeSetterCanSetDefaultSettlementFee | ✔ | Role.spec setDefaultSettlementFee | 12 s with the verify-midnight-gaps binary |
| Role | feeSetterCanSetMarketContinuousFee | ✔ | Role.spec setMarketContinuousFee | non-vacuity: succeeds-if without created fails |
| Role | feeSetterCanSetDefaultContinuousFee | ✔ | Role.spec setDefaultContinuousFee |  |
| Role | onlyFeeSetterCanChangeMarketContinuousFeePostCreation | pending | Role.spec mirror roleCf; syncs in setMarketContinuousFee and touchMarket (asserts roleTs[id] == 0) | setter ✔; touchMarket and its callers wait for the perf fix |
| Role | onlyFeeSetterCanChangeDefaultContinuousFee | partial: invariant holds in every verified function, open in the 8 listed below | Role.spec mirror roleDefCf |  |
| Role | tickSpacingSetterCanSetMarketTickSpacing | ✔ | Role.spec setMarketTickSpacing |  |
| Role | onlyTickSpacingSetterCanChangeMarketTickSpacingPostCreation | pending | Role.spec mirror roleTs | setter ✔; touchMarket waits for the perf fix |
| Role | onlyFeeClaimerCanClaimSettlementFee | ✔ (changed) | Role.spec claimSettlementFee | msg.sender == old(feeClaimer): the token may reenter and change feeClaimer after the check (Certora's tokens cannot) |
| Role | onlyFeeClaimerCanClaimContinuousFee | ✔ (changed) | Role.spec claimContinuousFee | msg.sender == old(feeClaimer) (the token may reenter afterwards); claimContinuousFee 112 s |
| Role | feeClaimerCanClaimSettlementFee | ✔ (weakened) | Role.spec + AuthFrames claimSettlementFee | => and the claimable effect (asserted at the transfer) proved; <= not provable: the token call may revert; token balance effects not ported (token state is outside Midnight, Certora summarizes transfers in CVL); non-vacuity: amount < claimable fails |
| Role | feeClaimerCanClaimContinuousFee | ✔ (weakened) | AuthFrames claimContinuousFee | => and effects asserted at the transfer against values captured after touchMarket; <= not provable (the token call may revert); token balances not ported |
| OnlyAuthorizedCanChange | onlyAuthorizedCanChangeCreditAndDebtExceptLiquidateAndUpdatePosition | pending | OnlyAuthorizedCanChange.spec mirrors aCredit/aDebt; AuthFrames syncs in take, withdraw, repay, liquidate, _updatePosition | per frame, reentrancy kept (Certora: no reentrancy); maker consent is isAuthorized[maker][ratifier] plus the isRatified require; repay waits for perf fix |
| OnlyAuthorizedCanChange | onlyAuthorizedCanChangeCollateralExceptLiquidate | pending | mirror aColl; syncs in supplyCollateral, withdrawCollateral, liquidate |  |
| OnlyAuthorizedCanChange | onlyAuthorizedCanChangeConsumedExceptTake | partial: invariant holds in every verified function, open in the 8 listed below | mirror aConsumed | non-vacuity: assert onBehalf == msg.sender fails |
| OnlyAuthorizedCanChange | onlyAuthorizedCanChangeIsAuthorized | partial: invariant holds in every verified function, open in the 8 listed below | mirror aAuth; assert before the write (pre-state authorization, as Certora) | non-vacuity: sync of the wrong key fails |
| OnlyAuthorizedCanChange | unauthorizedTakeFails | pending | OnlyAuthorizedCanChange.spec take ensures | old(isAuthorized), as Certora reads it before the call |
| OnlyAuthorizedCanChange | setIsAuthorizedIsolation | ✔ | OnlyAuthorizedCanChange.spec setIsAuthorized | non-vacuity: dropping the authorized key from the frame condition fails |
| OnlyAuthorizedCanChangeUpdatedValues | onlyAuthorizedCanChangeUpdatedValuesExceptLiquidate | pending (changed) | mirrors aPending/aLastLf/aLastAcc + aLf; AuthHarness.authUpdateKeepsView | split: writes to the view's inputs only at asserted points or in _updatePosition, which keeps the view (harness); Certora's requires are proved invariants |
| CreatedMarkets | createdMarketsHaveNonEmptyCollaterals | ✔ (changed: at creation) | AuthFrames touchMarket creation point | asserted in touchMarket (95 s) per visited entry; the invariant over all later states rests on cmWf (mirror-style, open in the functions below), keccak id injectivity and Role's never-disabled flags |
| CreatedMarkets | createdMarketsHaveSortedCollaterals | ✔ (changed: at creation) | CreatedMarkets.spec loop asserts | asserted in touchMarket (95 s) per visited entry; the invariant over all later states rests on cmWf (mirror-style, open in the functions below), keccak id injectivity and Role's never-disabled flags |
| CreatedMarkets | createdMarketsHaveNonZeroCollaterals | ✔ (changed: at creation) | CreatedMarkets.spec | asserted in touchMarket (95 s) per visited entry; the invariant over all later states rests on cmWf (mirror-style, open in the functions below), keccak id injectivity and Role's never-disabled flags |
| CreatedMarkets | createdMarketsHaveEnabledLltv | ✔ (changed: at creation) | CreatedMarkets.spec | asserted in touchMarket (95 s) per visited entry; the invariant over all later states rests on cmWf (mirror-style, open in the functions below), keccak id injectivity and Role's never-disabled flags |
| CreatedMarkets | createdMarketsHaveEnabledLiquidationCursor | ✔ (changed: at creation) | CreatedMarkets.spec | asserted in touchMarket (95 s) per visited entry; the invariant over all later states rests on cmWf (mirror-style, open in the functions below), keccak id injectivity and Role's never-disabled flags |
| CreatedMarkets | createdMarketsHaveMaxLifAtMostTwoWad | ✔ (changed: at creation) | CreatedMarkets.spec | asserted in touchMarket (95 s) per visited entry; the invariant over all later states rests on cmWf (mirror-style, open in the functions below), keccak id injectivity and Role's never-disabled flags |
| CreatedMarkets | createdMarketsRespectMaxLifBound | ✔ (changed: at creation) | CreatedMarkets.spec | asserted in touchMarket (95 s) per visited entry; the invariant over all later states rests on cmWf (mirror-style, open in the functions below), keccak id injectivity and Role's never-disabled flags |
| CreatedMarkets | marketCannotBeDeleted | partial: invariant holds in every verified function, open in the 8 listed below | roleTs mirror + nonzero-write asserts | non-vacuity: newTickSpacing > 1 fails |
| CreatedMarkets | marketIsCreatedAfterTouchMarket | ✔ | CreatedMarkets.spec touchMarket return | touchMarket 95 s |
| CreatedMarkets | marketIsCreatedAfterTake | pending (per frame) | assert after touchMarket | with marketCannotBeDeleted |
| CreatedMarkets | marketIsCreatedAfterWithdraw | pending (per frame) |  |  |
| CreatedMarkets | marketIsCreatedAfterRepay | ✔ (per frame) |  | repay 118 s; staying created after the final transfer rests on marketCannotBeDeleted |
| CreatedMarkets | marketIsCreatedAfterSupplyCollateral | pending (per frame) |  |  |
| CreatedMarkets | marketIsCreatedAfterWithdrawCollateral | pending (per frame) |  |  |
| CreatedMarkets | marketIsCreatedAfterLiquidate | pending (per frame) |  |  |
| CreatedMarkets | marketIsCreatedAfterClaimContinuousFee | ✔ (per frame) |  | claimContinuousFee 112 s; as above |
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
| NotCreatedMarket | updatePositionViewIsZeroIfMarketNotCreated | ✔ | AuthHarness.authViewUncreated | AuthHarness.authViewUncreated 17 s; rests on the NotCreatedMarket invariants at entry (Certora: requireInvariant); non-vacuity: without the uncreated premise fails |
| NotCreatedMarket | marketIsHealthyIfNotCreated | ✔ | AuthHarness.authHealthyUncreated | AuthHarness.authHealthyUncreated 65 s; rests on marketDebtIsEmptyIfNotCreated at entry; non-vacuity: without the premise fails |
| SettlementFeeBoundaries | defaultSettlementFeePerIndexBound | pending | SettlementFeeBoundaries.spec invariant | needs the array-literal fix for setDefaultSettlementFee |
| SettlementFeeBoundaries | marketSettlementFeePerIndexBound | pending | SettlementFeeBoundaries.spec invariant | no preserved block needed: the default bound is an invariant too |
| SettlementFeeBoundaries | newMarketSettlementFeesMatchDefault | ✔ (per frame) | AuthFrames touchMarket creation point | asserted at touchMarket's creation point; touchMarket 95 s |
| SettlementFeeBoundaries | onlyFeeSetterCanChangeDefaultSettlementFees | pending (per frame) | mirror sfDef | needs the array-literal fix |
| SettlementFeeBoundaries | onlyFeeSetterCanChangeMarketSettlementFeesPostCreation | pending (per frame) | mirror sfMk |  |
| SettlementFeeBoundaries | settlementFeeAtBreakpoint | ✔ | AuthHarness.authSettlementFee | AuthHarness.authSettlementFee 27 s (Certora: loop_iter 3, smt_timeout 3600); needs settlementFee without a contract of its own (SettlementFeeSpread.spec's succeeds-if on it turns every caller's fee arbitrary: asked acct to move it to a wrapper); non-vacuity: 7 d against index 3 fails |
| SettlementFeeBoundaries | settlementFeeIsBoundedByBreakpointFees | ✔ | AuthHarness.authSettlementFee | same run; non-vacuity: a wrong upper breakpoint for 180-360 d fails |
| MarketNotReadBeforeCreated | marketNotReadBeforeCreated | not ported |  | needs storage-read hooks (GAPS.md); every non-getter entry point reads market fields only after touchMarket or a tickSpacing > 0 require, but this is not machine-checked |
| Midnight | takeInputOutputConsistency | pending (per frame) | Midnight.spec take ensures + AuthFrames take sync | claimable spread asserted before the first callback (callbacks may reenter afterwards) |
| Midnight | liquidateInputOutputConsistency | pending | Midnight.spec liquidate ensures |  |
| Midnight | marketLossFactorMonotonicallyIncreases | pending (per frame) | mirror aLf, asserted at liquidate's sync |  |
| Midnight | lastLossFactorMonotonicallyIncreases | pending (per frame) | mirror aLastLf, asserted at _updatePosition's sync |  |
| Midnight | creditAndDebtCannotIncreaseWhenLossFactorIsMaxed | pending (per frame) | MD_MAXED_OK at every credit/debt sync | loss factor as of the frame's last consistent state |
| Midnight | totalUnitsEqualsSumNegativeDebtPlusWithdrawable | pending | ghost mdSumDebt updated at each debt sync |  |
| Midnight | defaultContinuousFeeBoundedAll | partial: invariant holds in every verified function, open in the 8 listed below | Midnight.spec invariant | non-vacuity: strict bound fails |
| Midnight | continuousFeeBounded | pending | Midnight.spec invariant | no preserved block needed |
| Midnight | maturityBoundedById | pending | ghost mdMat, __time | mdMat linked to each market by one @custom:assume at touchMarket's return, as Certora's summaryToId require: toId injectivity is not provable in solar-verify (GAPS.md) |
| Midnight | pendingContinuousFeeBoundedByCredit | pending | Midnight.spec invariant |  |
| Midnight | noRemainingContinuousFeeWithoutCredit | pending | Midnight.spec invariant (rule as invariant) |  |
| Midnight | lastLossFactorLeqMarketLossFactor | pending | Midnight.spec invariant |  |
| Midnight | noCreditAndDebt | pending | Midnight.spec invariant |  |
| Midnight | enabledLltvIsLessThanOrEqualToOne | partial: invariant holds in every verified function, open in the 8 listed below | Midnight.spec invariant |  |
| Midnight | enabledLiquidationCursorsIsLessThanOne | partial: invariant holds in every verified function, open in the 8 listed below | Role.spec invariant (same as liquidationCursorsBelowOne) |  |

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
