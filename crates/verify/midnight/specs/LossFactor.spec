# ======================================================================== acct: LossFactor
# certora/specs/LossFactor.spec. onlyLiquidateChangesMarketLossFactor is the mirror aLf
# (synced only in liquidate); updatePositionSyncsLastLossFactor and the other updatePosition rules
# are ensures of harness/AcctHarness.sol (acctUpdatePosition, acctUpdateTwice, acctView).

# lossFactorChangesIffBadDebt. With bad debt, the new loss factor MAX - mulDivDown(MAX - lf, TU - bad,
# TU) is strictly above lf (AcctLemmas.mulDivDownLtGuarded, proved; its arguments were computed by
# the checked code on the path).
== statement Midnight.liquidate /_marketState.totalUnits -= UtilsLib.toUint128\(badDebt\);/
@custom:use AcctLemmas.mulDivDownLtGuarded(type(uint128).max - _lossFactor, _totalUnits - badDebt, _totalUnits)

== statement Midnight.liquidate /address payer = callback/
@custom:assert aLf[id] < ACCT_MAX128 ==> (marketState[id].lossFactor != aLf[id] <==> marketState[id].totalUnits < acctTU[id])


# withdrawDoesNotRevert, changed form. Certora: from a state where units <= the up-to-date credit,
# units <= withdrawable, the caller is authorized, the market is created, msg.value == 0,
# continuousFeeCredit + postSlashCredit <= totalUnits (its SumOfCredits) and withdrawable <=
# totalUnits, withdraw does not revert, with SafeTransferLib's transfer summarized as non-reverting
# (NONDET). Here, step by step along withdraw's only path: the authorization require is the
# precondition itself; touchMarket on a created market skips its creation branch, the only code in
# it that reverts; _updatePosition does not revert under Certora's SumOfCredits precondition and
# block.timestamp < 2^128 (AcctHarness.acctUpdatePosition's succeeds-if, from the same state); and
# each of withdraw's own reverting operations is asserted not to revert under the precondition
# (ACCT_WLIVE, over the view snapshot and the withdrawable/totalUnits mirrors, which hold the
# values at entry). The final token transfer is left out, as Certora summarizes it.
@define ACCT_WLIVE (units <= acctSnapVC && units <= acctW[id] && acctW[id] <= acctTU[id])

== statement Midnight.withdraw /pendingFeeDecrease = UtilsLib.toUint128\(_position.pendingFee.mulDivUp/
@custom:assert ACCT_WLIVE ==> units <= position[id][onBehalf].credit
@custom:assert ACCT_WLIVE ==> position[id][onBehalf].pendingFee * units + (position[id][onBehalf].credit - 1) <= ACCT_MAX256
@custom:use AcctLemmas.mulDivUpArgLeDenomBGuarded(position[id][onBehalf].pendingFee, units, position[id][onBehalf].credit)
@custom:assert ACCT_WLIVE ==> UtilsLib.mulDivUp(position[id][onBehalf].pendingFee, units, position[id][onBehalf].credit) <= position[id][onBehalf].pendingFee

== statement Midnight.withdraw /_position.pendingFee -= pendingFeeDecrease;/
@custom:assert ACCT_WLIVE ==> pendingFeeDecrease <= position[id][onBehalf].pendingFee

== statement Midnight.withdraw /_position.credit -= UtilsLib.toUint128\(units\);/
@custom:assert ACCT_WLIVE ==> units <= position[id][onBehalf].credit

== statement Midnight.withdraw /_marketState.withdrawable -= UtilsLib.toUint128\(units\);/
@custom:assert ACCT_WLIVE ==> units <= marketState[id].withdrawable

== statement Midnight.withdraw /_marketState.totalUnits -= UtilsLib.toUint128\(units\);/
@custom:assert ACCT_WLIVE ==> units <= marketState[id].totalUnits

# liquidateLossFactorDoesNotRevert, changed form (more general: any collateralIndex below the
# number of collaterals, Certora's is 0). Certora: liquidate(market, 0, 0, 0, borrower, false,
# borrower, 0, "") does not revert on a created market without liquidator gate, with at least one
# collateral, the borrower unlocked, its collateral bitmap empty, 0 < debt <= totalUnits and
# msg.value == 0, with SafeTransferLib's transfers summarized as non-reverting (NONDET). Here,
# along liquidate's path under that precondition (ACCT_LLIVE; debt and totalUnits through their
# mirrors, which hold the values at entry; the bitmap is not written before the repay block):
# touchMarket skips its creation branch; the InconsistentInput, NotBorrower and gate requires hold
# by the precondition itself; the loop runs no iteration (loop invariant below), so maxDebt == 0
# and badDebt == debt; the NotLiquidatable require and every arithmetic operation of the
# bad-debt block are asserted not to revert; the repay block is skipped (repaidUnits ==
# seizedAssets == 0), the event's collateralParams[collateralIndex] is in range, the callback is
# skipped, and the two token transfers are left out, as Certora summarizes them.
@define ACCT_LLIVE (seizedAssets == 0 && repaidUnits == 0 && !postMaturityMode && callback == address(0) && market.liquidatorGate == address(0) && collateralIndex < market.collateralParams.length && position[id][borrower].collateralBitmap == 0 && aDebt[id][borrower] > 0 && aDebt[id][borrower] <= acctTU[id] && !liquidationLocked(id, borrower))

== statement Midnight.liquidate /while \(_collateralBitmap != 0\)/
@custom:invariant _position.collateralBitmap == 0 ==> (_collateralBitmap == 0 && maxDebt == 0 && badDebt == originalDebt)

== statement Midnight.liquidate /^\s*require\($/#2
@custom:assert ACCT_LLIVE ==> originalDebt > maxDebt
@custom:assert ACCT_LLIVE ==> badDebt == originalDebt

== statement Midnight.liquidate /_position.debt -= uint128\(badDebt\);/
@custom:assert ACCT_LLIVE ==> badDebt <= position[id][borrower].debt

== statement Midnight.liquidate /_marketState.lossFactor = UtilsLib.toUint128\(/
@custom:assert ACCT_LLIVE ==> badDebt <= _totalUnits && _totalUnits > 0
@custom:use AcctLemmas.mulDivDownArgLeDenomBGuarded(type(uint128).max - _lossFactor, (badDebt <= _totalUnits ? _totalUnits - badDebt : 0), _totalUnits)
@custom:assert ACCT_LLIVE ==> UtilsLib.mulDivDown(type(uint128).max - _lossFactor, _totalUnits - badDebt, _totalUnits) <= type(uint128).max - _lossFactor

== statement Midnight.liquidate /_marketState.continuousFeeCredit = _lossFactor < type\(uint128\).max/
@custom:assert ACCT_LLIVE ==> marketState[id].lossFactor >= _lossFactor
@custom:use AcctLemmas.mulDivDownArgLeDenomBGuarded(marketState[id].continuousFeeCredit, type(uint128).max - marketState[id].lossFactor, type(uint128).max - _lossFactor)
@custom:assert ACCT_LLIVE && _lossFactor < type(uint128).max ==> UtilsLib.mulDivDown(marketState[id].continuousFeeCredit, type(uint128).max - marketState[id].lossFactor, type(uint128).max - _lossFactor) <= marketState[id].continuousFeeCredit

# Stepping stones for the two loss-factor asserts above (and NetCredit/AuthFrames'
# marketState[id].lossFactor >= aLf[id]): right before the seizing branch the loss factor and the
# total units are final (that branch writes only withdrawable and the position), so the claims are
# proved there, where the path has none of the branch's rounding, and carried to the end by the
# frame of that branch's one write to marketState[id].
== statement Midnight.liquidate /if \(repaidUnits > 0 \|\| seizedAssets > 0\)/
@custom:assert marketState[id].lossFactor >= aLf[id]
@custom:assert aLf[id] < ACCT_MAX128 ==> (marketState[id].lossFactor != aLf[id] <==> marketState[id].totalUnits < acctTU[id])

