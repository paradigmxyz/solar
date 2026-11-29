# Certora to solar-verify port

| Certora spec | Rule / invariant | Status | Where | Notes |
|---|---|---|---|---|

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
