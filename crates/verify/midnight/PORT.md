# Certora to solar-verify port

| Certora spec | Rule / invariant | Status | Where | Notes |
|---|---|---|---|---|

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
