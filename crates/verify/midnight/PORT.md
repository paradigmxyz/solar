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
