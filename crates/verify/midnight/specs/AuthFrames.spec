# AuthFrames.spec: the annotated points of Role, OnlyAuthorizedCanChange(UpdatedValues),
# CreatedMarkets, SettlementFeeBoundaries and Midnight: ghost mirror syncs placed after each write
# and before the next exit or external call, each with the assertions of every rule whose
# variable it syncs. One file, so the order of tags on a statement is the order written here.

# ---------------------------------------------------------------- roles

== statement Midnight.constructor /configurator = msg.sender;/
@custom:ghost roleCfg = msg.sender

== statement Midnight.setConfigurator /configurator = newConfigurator;/
@custom:assert msg.sender == configurator
@custom:ghost roleCfg = newConfigurator

== statement Midnight.setFeeSetter /feeSetter = newFeeSetter;/
@custom:assert msg.sender == configurator
@custom:ghost roleFeeSetter = newFeeSetter

== statement Midnight.setFeeClaimer /feeClaimer = newFeeClaimer;/
@custom:assert msg.sender == configurator
@custom:ghost roleFeeClaimer = newFeeClaimer

== statement Midnight.setTickSpacingSetter /tickSpacingSetter = newTickSpacingSetter;/
@custom:assert msg.sender == configurator
@custom:ghost roleTss = newTickSpacingSetter

== statement Midnight.enableLltv /isLltvEnabled\[lltv\] = true/
@custom:assert msg.sender == configurator
@custom:ghost roleLltv[lltv] = true

== statement Midnight.enableLiquidationCursor /isLiquidationCursorEnabled\[liquidationCursor\] = true/
@custom:assert msg.sender == configurator
@custom:ghost roleCursor[liquidationCursor] = true

# Post creation, only the tick spacing setter; never back to 0 (marketCannotBeDeleted).
== statement Midnight.setMarketTickSpacing /marketState\[id\]\.tickSpacing = uint8/
@custom:assert msg.sender == tickSpacingSetter && roleTs[id] > 0
@custom:assert newTickSpacing > 0
@custom:ghost roleTs[id] = uint8(newTickSpacing)

== statement Midnight.setMarketSettlementFee /if \(index == 0\) _marketState\.settlementFeeCbp0/
@custom:assert msg.sender == feeSetter && roleTs[id] > 0
@custom:ghost sfMk[id][index] = newSettlementFeeCbp

== statement Midnight.setDefaultSettlementFee /defaultSettlementFeeCbp\[loanToken\]\[index\] = /
@custom:assert msg.sender == feeSetter
@custom:ghost sfDef[loanToken][index] = uint16(newSettlementFee / CBP)

== statement Midnight.setMarketContinuousFee /_marketState\.continuousFee = /
@custom:assert msg.sender == feeSetter && roleTs[id] > 0
@custom:ghost roleCf[id] = uint32(newContinuousFee)

== statement Midnight.setDefaultContinuousFee /defaultContinuousFee\[loanToken\] = /
@custom:assert msg.sender == feeSetter
@custom:ghost roleDefCf[loanToken] = uint32(newContinuousFee)

# Market creation: every write touchMarket makes happens while the market is not created
# (roleTs[id] == 0: its tick spacing as of the frame's last consistent state), and the new fees
# are the loan token's defaults (newMarketSettlementFeesMatchDefault).
== statement Midnight.touchMarket /IdLib\.storeInCode\(market\);/
@custom:assert roleTs[id] == 0
@custom:assert marketState[id].tickSpacing > 0
@custom:assert market.collateralParams.length > 0 && market.collateralParams.length <= MAX_COLLATERALS
@custom:assert marketState[id].settlementFeeCbp0 == defaultSettlementFeeCbp[market.loanToken][0] && marketState[id].settlementFeeCbp1 == defaultSettlementFeeCbp[market.loanToken][1] && marketState[id].settlementFeeCbp2 == defaultSettlementFeeCbp[market.loanToken][2] && marketState[id].settlementFeeCbp3 == defaultSettlementFeeCbp[market.loanToken][3] && marketState[id].settlementFeeCbp4 == defaultSettlementFeeCbp[market.loanToken][4] && marketState[id].settlementFeeCbp5 == defaultSettlementFeeCbp[market.loanToken][5] && marketState[id].settlementFeeCbp6 == defaultSettlementFeeCbp[market.loanToken][6]
@custom:ghost roleTs[id] = marketState[id].tickSpacing
@custom:ghost roleCf[id] = marketState[id].continuousFee
@custom:ghost sfMk[id][0] = marketState[id].settlementFeeCbp0
@custom:ghost sfMk[id][1] = marketState[id].settlementFeeCbp1
@custom:ghost sfMk[id][2] = marketState[id].settlementFeeCbp2
@custom:ghost sfMk[id][3] = marketState[id].settlementFeeCbp3
@custom:ghost sfMk[id][4] = marketState[id].settlementFeeCbp4
@custom:ghost sfMk[id][5] = marketState[id].settlementFeeCbp5
@custom:ghost sfMk[id][6] = marketState[id].settlementFeeCbp6
@custom:ghost cmWf[id] = true
@custom:ghost mdMat[id] = market.maturity

# The market given to touchMarket is the one that created its id (see Midnight.spec).
== statement Midnight.touchMarket /return id;/
@custom:assume mdMat[id] == market.maturity

# ---------------------------------------------------------------- fee claims

== statement Midnight.claimSettlementFee /SafeTransferLib\.safeTransfer\(token/
@custom:assert msg.sender == feeClaimer
@custom:assert claimableSettlementFee[token] == old(claimableSettlementFee[token]) - amount

== contract Midnight
@custom:ghost uint256 roleW0
@custom:ghost uint256 roleT0
@custom:ghost uint256 roleC0

== statement Midnight.claimContinuousFee /MarketState storage _marketState = marketState\[id\];/
@custom:ghost roleW0 = marketState[id].withdrawable
@custom:ghost roleT0 = marketState[id].totalUnits
@custom:ghost roleC0 = marketState[id].continuousFeeCredit

== statement Midnight.claimContinuousFee /SafeTransferLib\.safeTransfer\(market\.loanToken/
@custom:assert msg.sender == feeClaimer
@custom:assert amount <= roleW0 && amount <= roleT0 && amount <= roleC0
@custom:assert marketState[id].withdrawable == roleW0 - amount && marketState[id].totalUnits == roleT0 - amount && marketState[id].continuousFeeCredit == roleC0 - amount

# ---------------------------------------------------------------- positions

== statement Midnight.take /_updatePosition\(offer\.market, id, buyer\)/
@custom:assert OA_TAKE(buyer)

== statement Midnight.take /_updatePosition\(offer\.market, id, seller\)/
@custom:assert OA_TAKE(seller)
@custom:assert position[id][buyer].credit == 0 || position[id][buyer].debt == 0

# Stepping stones for take's invariants (each proved, then assumed by what follows): the time to
# maturity is at most 100 years (maturityBoundedById), and a zero-unit take moves no assets
# (takeInputOutputConsistency).
== statement Midnight.take /uint256 _settlementFee = settlementFee\(id, timeToMaturity\);/
@custom:assert timeToMaturity <= 3153600000

== statement Midnight.take /uint256 newConsumed;/
@custom:use MulDivLemmas.axiomMathMulDivDownZeroA(buyerPrice, WAD)
@custom:use MulDivLemmas.axiomMathMulDivUpZeroA(buyerPrice, WAD)
@custom:use MulDivLemmas.axiomMathMulDivDownZeroA(sellerPrice, WAD)
@custom:use MulDivLemmas.axiomMathMulDivUpZeroA(sellerPrice, WAD)
@custom:assert units == 0 ==> buyerAssets == 0 && sellerAssets == 0

# Right after both _updatePosition calls: the per-position invariants of buyer and seller.
== statement Midnight.take /uint256 buyerCreditIncrease = UtilsLib\.zeroFloorSub\(units, buyerPos\.debt\);/
@custom:assert position[id][buyer].pendingFee <= position[id][buyer].credit
@custom:assert position[id][seller].pendingFee <= position[id][seller].credit
@custom:assert position[id][buyer].credit == 0 ==> position[id][buyer].pendingFee == 0
@custom:assert position[id][seller].credit == 0 ==> position[id][seller].pendingFee == 0
@custom:assert position[id][buyer].credit == 0 || position[id][buyer].debt == 0
@custom:assert position[id][seller].credit == 0 || position[id][seller].debt == 0

# Before any write (the gate calls in between are view calls): the seller's pending fee decrease
# against its credit decrease, and the debt sum.
== statement Midnight.take /buyerPos\.debt -= UtilsLib\.toUint128\(units - buyerCreditIncrease\);/
@custom:assert position[id][seller].credit == 0 || position[id][seller].pendingFee - sellerPendingFeeDecrease <= position[id][seller].credit - sellerCreditDecrease
@custom:assert position[id][buyer].debt == aDebt[id][buyer] && position[id][seller].debt == aDebt[id][seller]
@custom:assert marketState[id].totalUnits == mdSumDebt[id] + marketState[id].withdrawable

# After the buyer's writes (toUint128 bounded its credit increase below 2^128): its pending fee
# grew by at most its credit increase, since continuousFee * timeToMaturity <= WAD.
== statement Midnight.take /sellerPos\.pendingFee -= sellerPendingFeeDecrease;/
@custom:assert marketState[id].continuousFee <= MAX_CONTINUOUS_FEE
@custom:assert marketState[id].continuousFee * timeToMaturity <= MAX_CONTINUOUS_FEE * timeToMaturity
@custom:assert MAX_CONTINUOUS_FEE * timeToMaturity <= WAD
@custom:use MulDivLemmas.axiomMathMulDivDownArgumentLesserThanDenominatorBGuarded(buyerCreditIncrease, marketState[id].continuousFee * timeToMaturity, WAD)
@custom:assert buyerPendingFeeIncrease <= buyerCreditIncrease

# After the debt and totalUnits writes, against the mirrors (still the values before the writes).
== statement Midnight.take /claimableSettlementFee\[offer\.market\.loanToken\] \+= buyerAssets - sellerAssets;/
@custom:assert position[id][buyer].debt == aDebt[id][buyer] - (units - buyerCreditIncrease)
@custom:assert position[id][seller].debt == aDebt[id][seller] + (units - sellerCreditDecrease)
@custom:assert marketState[id].totalUnits == mdSumDebt[id] + marketState[id].withdrawable + buyerCreditIncrease - sellerCreditDecrease

# Every write of take is behind this point and its first external call after it.
== statement Midnight.take /bool wasLocked = UtilsLib\.tExchange/
@custom:assert OA_TAKE(buyer) && OA_TAKE(seller)
@custom:assert MD_MAXED_OK(id, buyer) && MD_MAXED_OK(id, seller)
@custom:assert claimableSettlementFee[offer.market.loanToken] == old(claimableSettlementFee[offer.market.loanToken]) + buyerAssets - sellerAssets
@custom:assert position[id][buyer].pendingFee <= position[id][buyer].credit
@custom:assert position[id][seller].pendingFee <= position[id][seller].credit
@custom:assert position[id][buyer].credit == 0 ==> position[id][buyer].pendingFee == 0
@custom:assert position[id][seller].credit == 0 ==> position[id][seller].pendingFee == 0
@custom:assert position[id][buyer].credit == 0 || position[id][buyer].debt == 0
@custom:assert position[id][seller].credit == 0 || position[id][seller].debt == 0
@custom:assert marketState[id].totalUnits == mdSumDebt[id] - aDebt[id][buyer] - aDebt[id][seller] + position[id][buyer].debt + position[id][seller].debt + marketState[id].withdrawable
@custom:ghost mdSumDebt[id] = mdSumDebt[id] - aDebt[id][buyer] + position[id][buyer].debt
@custom:ghost aDebt[id][buyer] = position[id][buyer].debt
@custom:ghost aCredit[id][buyer] = position[id][buyer].credit
@custom:ghost aPending[id][buyer] = position[id][buyer].pendingFee
@custom:ghost mdSumDebt[id] = mdSumDebt[id] - aDebt[id][seller] + position[id][seller].debt
@custom:ghost aDebt[id][seller] = position[id][seller].debt
@custom:ghost aCredit[id][seller] = position[id][seller].credit
@custom:ghost aPending[id][seller] = position[id][seller].pendingFee
@custom:ghost aConsumed[offer.maker][offer.group] = consumed[offer.maker][offer.group]

== statement Midnight.withdraw /_updatePosition\(market, id, onBehalf\);/
@custom:assert OA_AUTH(onBehalf)

== statement Midnight.withdraw /SafeTransferLib\.safeTransfer\(market\.loanToken/
@custom:assert OA_AUTH(onBehalf)
@custom:assert MD_MAXED_OK(id, onBehalf)
@custom:ghost aCredit[id][onBehalf] = position[id][onBehalf].credit
@custom:ghost aPending[id][onBehalf] = position[id][onBehalf].pendingFee

== statement Midnight.repay /address payer = callback/
@custom:assert OA_AUTH(onBehalf)
@custom:assert MD_MAXED_OK(id, onBehalf)
@custom:ghost mdSumDebt[id] = mdSumDebt[id] - aDebt[id][onBehalf] + position[id][onBehalf].debt
@custom:ghost aDebt[id][onBehalf] = position[id][onBehalf].debt

== statement Midnight.supplyCollateral /SafeTransferLib\.safeTransferFrom\(collateralToken/
@custom:assert OA_AUTH(onBehalf)
@custom:ghost aColl[id][onBehalf][collateralIndex] = position[id][onBehalf].collateral[collateralIndex]

== statement Midnight.withdrawCollateral /SafeTransferLib\.safeTransfer\(collateralToken/
@custom:assert OA_AUTH(onBehalf)
@custom:ghost aColl[id][onBehalf][collateralIndex] = position[id][onBehalf].collateral[collateralIndex]

# liquidate is exempt from the authorization rules; the loss factor only grows.
== statement Midnight.liquidate /address payer = callback/
@custom:assert marketState[id].lossFactor >= aLf[id]
@custom:assert MD_MAXED_OK(id, borrower)
@custom:ghost mdSumDebt[id] = mdSumDebt[id] - aDebt[id][borrower] + position[id][borrower].debt
@custom:ghost aDebt[id][borrower] = position[id][borrower].debt
@custom:ghost aColl[id][borrower][collateralIndex] = collateralIndex < 128 ? position[id][borrower].collateral[collateralIndex] : aColl[id][borrower][collateralIndex]
@custom:ghost aLf[id] = marketState[id].lossFactor

# Reached from take and withdraw (asserted at their calls) and from updatePosition (exempt).
== statement Midnight._updatePosition /return \(newCredit, newPendingFee, accruedFee\);/
@custom:assert position[id][user].lastLossFactor >= aLastLf[id][user]
@custom:assert aLf[id] == type(uint128).max ==> position[id][user].credit <= aCredit[id][user]
@custom:ghost aCredit[id][user] = position[id][user].credit
@custom:ghost aPending[id][user] = position[id][user].pendingFee
@custom:ghost aLastLf[id][user] = position[id][user].lastLossFactor
@custom:ghost aLastAcc[id][user] = position[id][user].lastAccrual

== statement Midnight.setConsumed /emit EventsLib\.SetConsumed/
@custom:assert OA_AUTH(onBehalf)
@custom:ghost aConsumed[onBehalf][group] = consumed[onBehalf][group]

== statement Midnight.setIsAuthorized /isAuthorized\[onBehalf\]\[authorized\] = newIsAuthorized/
@custom:assert OA_AUTH(onBehalf)

== statement Midnight.setIsAuthorized /emit EventsLib\.SetIsAuthorized/
@custom:ghost aAuth[onBehalf][authorized] = newIsAuthorized

# ---------------------------------------------------------------- mulDiv lemmas
# The credit, pending-fee and loss-factor invariants (Midnight.spec) rest on mulDiv lemmas proved
# in harness/MulDivLemmas.sol, each applied once with @custom:use where the fact is needed (a
# broadcast over a contract-level function instantiates at every mulDiv term and blows up).
# Midnight spec-imports MulDivLemmas.sol, so they resolve in every run that loads src/Midnight.sol;
# harness/MulDivLemmas.sol is verified on its own (targets.txt).

== contract Midnight
@custom:spec-import ../harness/MulDivLemmas.sol

# Slashing never raises credit (needs lastLossFactor <= lossFactor), and the slashed pending fee
# stays below the slashed credit (needs pendingFee <= credit).
== statement Midnight.updatePositionView /uint128 _pendingFee = _position.pendingFee;/
@custom:use MulDivLemmas.axiomMathMulDivDownArgumentLesserThanDenominatorBGuarded(_credit, type(uint128).max - marketState[id].lossFactor, type(uint128).max - _lastLossFactor)

== statement Midnight.updatePositionView /uint256 accrualEnd = /
@custom:use MulDivLemmas.axiomMathMulDivUpResidualBoundGuarded(_pendingFee, _credit - postSlashCredit, _credit)

# take: the seller's pending fee decrease keeps it below its decreased credit (the buyer's lemma is
# applied after its writes, in the positions section above).
== statement Midnight.take /uint128 sellerPendingFeeDecrease = sellerPos\.credit > 0/
@custom:use MulDivLemmas.axiomMathMulDivUpResidualBoundGuarded(position[id][seller].pendingFee, sellerCreditDecrease, position[id][seller].credit)

# withdraw: after the credit write, against the values before it.
== statement Midnight.withdraw /_marketState\.withdrawable -= UtilsLib\.toUint128\(units\);/
@custom:use MulDivLemmas.axiomMathMulDivUpResidualBoundGuarded(position[id][onBehalf].pendingFee + pendingFeeDecrease, units, position[id][onBehalf].credit + units)

# liquidate: the loss factor only grows.
== statement Midnight.liquidate /_marketState\.totalUnits -= UtilsLib\.toUint128\(badDebt\);/
@custom:use MulDivLemmas.axiomMathMulDivDownArgumentLesserThanDenominatorB(type(uint128).max - _lossFactor, _totalUnits - badDebt, _totalUnits)
