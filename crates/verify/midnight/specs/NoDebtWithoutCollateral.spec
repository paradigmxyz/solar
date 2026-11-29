# ---------------------------------------------------------------- NoDebtWithoutCollateral (area: liq)
# certora/specs/NoDebtWithoutCollateral.spec. The strong invariant is a contract invariant of
# harness/Liq.sol's MidnightNoDebt (so it is assumed and checked only in that harness): it holds
# on entry and exit of every function and before every external call (reentrancy and multicall
# kept). In liquidate, a position left with an empty bitmap had exactly one activated collateral
# and had all of it seized; the loop invariant below records what the bad-debt loop computes
# for such a bitmap.
== contract Midnight
@custom:ghost bytes32 ndId
@custom:ghost address ndUser

@define NDC_LIF maxLif(market.collateralParams[collateralIndex].lltv, market.collateralParams[collateralIndex].liquidationCursor)
@define NDC_VAL UtilsLib.mulDivUp(UtilsLib.mulDivUp(_position.collateral[collateralIndex], liquidatedCollatPrice, ORACLE_PRICE_SCALE), WAD, NDC_LIF)

== statement Midnight.liquidate /while \(_collateralBitmap != 0\)/
@custom:invariant _position.collateralBitmap == 2 ** collateralIndex ==> ((_collateralBitmap == _position.collateralBitmap && badDebt == originalDebt) || (_collateralBitmap == 0 && badDebt == (originalDebt > NDC_VAL ? originalDebt - NDC_VAL : 0)))

# Stepping stones for the loop invariant above, one fact per step of an iteration that starts from
# the single-bit bitmap: its most significant bit is collateralIndex, clearing it empties the
# bitmap, and the bad debt is what the invariant names. Each is proved where its terms are made,
# so the invariant's preservation needs no bit reasoning.
@define NDC_FIRST (_position.collateralBitmap == 2 ** collateralIndex && _collateralBitmap == _position.collateralBitmap)

== statement Midnight.liquidate /CollateralParams memory _collateralParam = market\.collateralParams\[i\];/
@custom:assert NDC_FIRST ==> i == collateralIndex

== statement Midnight.liquidate /_collateralBitmap = _collateralBitmap\.clearBit\(i\);/
@custom:assert NDC_FIRST ==> UtilsLib.clearBit(_collateralBitmap, i) == 0
@custom:assert NDC_FIRST ==> badDebt == (originalDebt > NDC_VAL ? originalDebt - NDC_VAL : 0)

