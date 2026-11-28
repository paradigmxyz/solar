# Certora to solar-verify port

| Certora spec | Rule / invariant | Status | Where | Notes |
|---|---|---|---|---|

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

Timings (this machine, --jobs 1, --timeout 60000, wall): UtilsLib.mulDivDown/Up 0.1 s; MulDivLemmas
46 lemmas 4 s; MulDivRules 59 functions 16 s; ExactMathRules 2 s; TickLib.wExp contract 79 s;
TickToPriceRules 28 functions about 10 min (slowest: wCode/wOf 30 s each, tickToPriceAtMostWad 38 s,
wPosStepJumps 25 s); EcrecoverAuthorizer.setIsAuthorized 61 s. Certora confs: MulDiv loop_iter 2,
-timeout 3600; ExactMath smt_timeout 7200 x 10 seeds; TickToPrice smt_timeout 3600 x 3 seeds;
EcrecoverAuthorizer loop_iter 2, optimistic hashing, smt_timeout 7200 x 5 seeds.
