# ---------------------------------------------------------------- LiquidationBoundedByLIF (area: liq)
# certora/specs/LiquidationBoundedByLIF.spec: the liquidator's profit is bounded by maxLif.
# Same point and price as LiquidationProfitability. Certora needs data.length == 0 (for prover
# performance) and the nonZeroCollateralsAreActivated invariant (because its price is the
# oracle's even when the collateral is not activated); neither is needed here.

== statement Midnight.liquidate /_marketState\.withdrawable \+= UtilsLib\.toUint128\(repaidUnits\);/
# liquidationProfitBoundedInputRepaidUnits
@custom:assert old(seizedAssets) == 0 ==> seizedAssets * liquidatedCollatPrice * WAD <= repaidUnits * ORACLE_PRICE_SCALE * _maxLif
# liquidationProfitBoundedSeizedAssets
@custom:assert old(repaidUnits) == 0 ==> seizedAssets * liquidatedCollatPrice * WAD <= repaidUnits * ORACLE_PRICE_SCALE * _maxLif
