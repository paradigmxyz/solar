# NoMultiplicationOverflow (certora/specs/NoMultiplicationOverflow.spec,
# confs/NoMultiplicationOverflow.conf), run by
#   run-alt.sh NoMultiplicationOverflow -- --only CallsMidnight.<fn>
# Certora's claim: no mulDiv overflow is the only reason a call reverts, except
# the documented one, a collateral priced above type(uint128).max debt units.
# Same model as Certora: UtilsLib.mulDivDown/mulDivUp are summaries that do not
# revert when d != 0 (exact when the numerator fits, arbitrary otherwise), each
# call site sets the ghost nmoOverflow when its numerator does not fit, and the
# collateral * price sites revert on overflow (assumption: the path ends). The
# flag is asserted false where the frame's mulDivs are done: at the end of
# functions without external calls, and before the first non-view external call
# otherwise (Certora: at the end; external calls havoc the state, so a revert
# that saves an overflow must come before them). As Certora, maturities fit in
# uint64 and the created market's lltv <= WAD and cursor < WAD (GAPS "created
# market facts").
#targets harness/CallsMidnight.sol

@define NMO_MAX 115792089237316195423570985008687907853269984665640564039457584007913129639935
@define NMO_UP(x, y, d) ((x) * (y) + ((d) - 1) > NMO_MAX)
@define NMO_DOWN(x, y) ((x) * (y) > NMO_MAX)
@define NMO_LIF_FLAG(l, c) ((c) * (WAD - (l)) > NMO_MAX)
@define NMO_MARKET_OK(m) forall uint256 k :: k < m.collateralParams.length ==> m.collateralParams[k].lltv <= WAD && m.collateralParams[k].liquidationCursor < WAD

== contract Midnight
@custom:ghost bool nmoOverflow
# Midnight.spec / Role.spec bounds on enabled values, re-proved in this tree.
@custom:invariant forall uint256 nmoL :: isLltvEnabled[nmoL] ==> nmoL <= WAD
@custom:invariant forall uint256 nmoC :: isLiquidationCursorEnabled[nmoC] ==> nmoC < WAD

== function UtilsLib.mulDivDown
@custom:trusted Certora's summary: no revert when d != 0, exact when x * y fits
@custom:succeeds-if d != 0
@custom:ensures x * y <= NMO_MAX ==> result == x * y / d

== function UtilsLib.mulDivUp
@custom:trusted Certora's summary: no revert when d != 0, exact when x * y + d - 1 fits
@custom:succeeds-if d != 0
@custom:ensures x * y + (d - 1) <= NMO_MAX ==> result == (x * y + (d - 1)) / d

# ---------------------------------------------------------------- touchMarket
== statement Midnight.touchMarket /bytes32 id = IdLib.toId\(market\);/
@custom:ghost nmoOverflow = false
== statement Midnight.touchMarket /uint256 _maxLif = maxLif\(lltv, liquidationCursor\);/
@custom:ghost nmoOverflow = nmoOverflow || NMO_LIF_FLAG(lltv, liquidationCursor)
== statement Midnight.touchMarket /return id;/
@custom:assert !nmoOverflow

# ---------------------------------------------------------------- updatePositionView
== statement Midnight.updatePositionView /Position storage _position = position\[id\]\[user\];/
@custom:assume market.maturity <= type(uint64).max
@custom:ghost nmoOverflow = false
== statement Midnight.updatePositionView /uint256 postSlashCredit = _lastLossFactor < type\(uint128\).max/
@custom:ghost nmoOverflow = nmoOverflow || (_lastLossFactor < type(uint128).max && NMO_DOWN(_credit, type(uint128).max - marketState[id].lossFactor))
== statement Midnight.updatePositionView /uint256 postSlashPendingFee =/
@custom:ghost nmoOverflow = nmoOverflow || (_credit > 0 && NMO_UP(_pendingFee, _credit - postSlashCredit, _credit))
== statement Midnight.updatePositionView /uint128 fee = _lastAccrual < market.maturity/
@custom:ghost nmoOverflow = nmoOverflow || (_lastAccrual < market.maturity && NMO_DOWN(postSlashPendingFee, accrualEnd - _lastAccrual))
== function Midnight.updatePositionView
# noMultiplicationOverflowUpdatePositionView
@custom:ensures !nmoOverflow

== function Midnight.updatePosition
@custom:ensures !nmoOverflow

# ---------------------------------------------------------------- isHealthy
== statement Midnight.isHealthy /Position storage _position = position\[id\]\[borrower\];/
@custom:ghost nmoOverflow = false
== statement Midnight.isHealthy /maxDebt \+= _position.collateral\[i\]/
@custom:assume _position.collateral[i] * price <= NMO_MAX
@custom:ghost nmoOverflow = nmoOverflow || NMO_DOWN(_position.collateral[i] * price / ORACLE_PRICE_SCALE, collateralParam.lltv)
== statement Midnight.isHealthy /while \(_collateralBitmap != 0\)/
@custom:invariant !nmoOverflow
== function Midnight.isHealthy
# noMultiplicationOverflowIsHealthy (Certora: id == toId(market), whose summary gives lltv <= WAD)
@custom:requires NMO_MARKET_OK(market)
@custom:ensures !nmoOverflow

# ---------------------------------------------------------------- take
== statement Midnight.take /require\(_marketState.lossFactor < type\(uint128\).max, MarketLossFactorMaxedOut\(\)\);/
@custom:assume NMO_MARKET_OK(offer.market)
@custom:ghost nmoOverflow = false
== statement Midnight.take /uint256 buyerAssets = offer.buy/
@custom:ghost nmoOverflow = nmoOverflow || (offer.buy ? NMO_DOWN(units, buyerPrice) : NMO_UP(units, buyerPrice, WAD))
== statement Midnight.take /uint256 sellerAssets = offer.buy/
@custom:ghost nmoOverflow = nmoOverflow || (offer.buy ? NMO_DOWN(units, sellerPrice) : NMO_UP(units, sellerPrice, WAD))
== statement Midnight.take /uint128 buyerPendingFeeIncrease =/
@custom:ghost nmoOverflow = nmoOverflow || NMO_DOWN(buyerCreditIncrease, _marketState.continuousFee * timeToMaturity)
== statement Midnight.take /uint128 sellerPendingFeeDecrease = sellerPos.credit > 0/
@custom:ghost nmoOverflow = nmoOverflow || (sellerPos.credit > 0 && NMO_UP(sellerPos.pendingFee, sellerCreditDecrease, sellerPos.credit))
== statement Midnight.take /bool wasLocked = UtilsLib.tExchange\(/
@custom:assert !nmoOverflow

# ---------------------------------------------------------------- withdraw
== statement Midnight.withdraw /MarketState storage _marketState = marketState\[id\];/
@custom:ghost nmoOverflow = false
== statement Midnight.withdraw /pendingFeeDecrease = UtilsLib.toUint128/
@custom:ghost nmoOverflow = nmoOverflow || NMO_UP(_position.pendingFee, units, _position.credit)
== statement Midnight.withdraw /SafeTransferLib.safeTransfer\(market.loanToken, receiver, units\);/
@custom:assert !nmoOverflow

# ---------------------------------------------------------------- repay, supplyCollateral, withdrawCollateral, claimContinuousFee
== statement Midnight.repay /address payer = callback != address\(0\) \? callback : msg.sender;/
@custom:assert !nmoOverflow
== statement Midnight.supplyCollateral /SafeTransferLib.safeTransferFrom\(collateralToken, msg.sender, address\(this\), assets\);/
@custom:assert !nmoOverflow
== statement Midnight.withdrawCollateral /address collateralToken = market.collateralParams\[collateralIndex\].token;/
@custom:assume NMO_MARKET_OK(market)
@custom:assert !nmoOverflow
== statement Midnight.withdrawCollateral /SafeTransferLib.safeTransfer\(collateralToken, receiver, assets\);/
@custom:assert !nmoOverflow
== statement Midnight.claimContinuousFee /SafeTransferLib.safeTransfer\(market.loanToken, receiver, amount\);/
@custom:assert !nmoOverflow

# ---------------------------------------------------------------- liquidate
== statement Midnight.liquidate /MarketState storage _marketState = marketState\[id\];/
@custom:assume NMO_MARKET_OK(market)
@custom:ghost nmoOverflow = false
== statement Midnight.liquidate /maxDebt \+= _collateral.mulDivDown\(price, ORACLE_PRICE_SCALE\)/
@custom:assume _collateral * price <= NMO_MAX
@custom:ghost nmoOverflow = nmoOverflow || NMO_DOWN(_collateral * price / ORACLE_PRICE_SCALE, _collateralParam.lltv)
== statement Midnight.liquidate /badDebt = badDebt.zeroFloorSub\(/
@custom:assume _collateral * price + (ORACLE_PRICE_SCALE - 1) <= NMO_MAX
@custom:ghost nmoOverflow = nmoOverflow || NMO_LIF_FLAG(_collateralParam.lltv, _collateralParam.liquidationCursor) \
  || NMO_UP((_collateral * price + (ORACLE_PRICE_SCALE - 1)) / ORACLE_PRICE_SCALE, WAD, maxLif(_collateralParam.lltv, _collateralParam.liquidationCursor))
== statement Midnight.liquidate /_marketState.lossFactor = UtilsLib.toUint128\(/
@custom:ghost nmoOverflow = nmoOverflow || NMO_DOWN(type(uint128).max - _lossFactor, _totalUnits - badDebt)
== statement Midnight.liquidate /_marketState.continuousFeeCredit = _lossFactor < type\(uint128\).max/
@custom:ghost nmoOverflow = nmoOverflow || (_lossFactor < type(uint128).max && NMO_DOWN(_marketState.continuousFeeCredit, type(uint128).max - _marketState.lossFactor))
== statement Midnight.liquidate /uint256 _maxLif = maxLif\(lltv, market.collateralParams\[collateralIndex\].liquidationCursor\);/
@custom:ghost nmoOverflow = nmoOverflow || NMO_LIF_FLAG(lltv, market.collateralParams[collateralIndex].liquidationCursor)
== statement Midnight.liquidate /repaidUnits = seizedAssets.mulDivUp\(liquidatedCollatPrice, ORACLE_PRICE_SCALE\).mulDivUp\(WAD, lif\);/
@custom:ghost nmoOverflow = nmoOverflow || NMO_UP(seizedAssets, liquidatedCollatPrice, ORACLE_PRICE_SCALE) \
  || NMO_UP((seizedAssets * liquidatedCollatPrice + (ORACLE_PRICE_SCALE - 1)) / ORACLE_PRICE_SCALE, WAD, lif)
== statement Midnight.liquidate /seizedAssets = repaidUnits.mulDivDown\(lif, WAD\).mulDivDown\(ORACLE_PRICE_SCALE, liquidatedCollatPrice\);/
@custom:ghost nmoOverflow = nmoOverflow || NMO_DOWN(repaidUnits, lif) || NMO_DOWN(repaidUnits * lif / WAD, ORACLE_PRICE_SCALE)
== statement Midnight.liquidate /uint256 maxRepaid = \(_position.debt - maxDebt\).mulDivUp/
# Also the recovery-close-factor check's mulDivs, which its require evaluates when
# repaidUnits > maxRepaid (the require has no line of its own to target; nothing is
# written in between, and maxRepaid is the summary's exact value since it fits).
@custom:ghost nmoOverflow = nmoOverflow || NMO_UP(_position.debt - maxDebt, WAD * WAD, WAD * WAD - lif * lltv) \
  || (repaidUnits > UtilsLib.mulDivUp(_position.debt - maxDebt, WAD * WAD, WAD * WAD - lif * lltv) \
      && (NMO_DOWN(_position.collateral[collateralIndex], liquidatedCollatPrice) \
          || NMO_DOWN(_position.collateral[collateralIndex] * liquidatedCollatPrice / ORACLE_PRICE_SCALE, WAD)))
== statement Midnight.liquidate /while \(_collateralBitmap != 0\)/
@custom:invariant !nmoOverflow
@custom:invariant liquidatedCollatPrice == 0 || _position.collateral[collateralIndex] * liquidatedCollatPrice <= NMO_MAX
== statement Midnight.liquidate /SafeTransferLib.safeTransfer\(market.collateralParams\[collateralIndex\].token, receiver, seizedAssets\);/
@custom:assert !nmoOverflow
