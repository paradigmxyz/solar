# ---------------------------------------------------------------- LiquidationProfitability (area: liq)
# certora/specs/LiquidationProfitability.spec. Checked where liquidate has computed both amounts
# and before it writes them (no external call has run yet: the oracle and gate calls are views).
# The price is the one liquidate read for collateralIndex (liquidatedCollatPrice); Certora
# reads it from a per-oracle ghost (constant price). maxLif >= WAD is proved, not assumed
# (harness/LiqLemmas.sol, wadSquaredOverAtMostWad). old(x) is the input of liquidate.
@define LP_REACHED (!postMaturityMode || block.timestamp >= market.maturity + TIME_TO_MAX_LIF)

== statement Midnight.liquidate /_marketState\.withdrawable \+= UtilsLib\.toUint128\(repaidUnits\);/
# liquidationLifRepaidUnits: lif >= WAD, and lif == maxLif in normal mode or past TIME_TO_MAX_LIF.
@custom:assert old(seizedAssets) == 0 ==> (seizedAssets + 1) * liquidatedCollatPrice >= repaidUnits * ORACLE_PRICE_SCALE
@custom:assert old(seizedAssets) == 0 && LP_REACHED ==> (seizedAssets + 1) * liquidatedCollatPrice * WAD + ORACLE_PRICE_SCALE * WAD > repaidUnits * _maxLif * ORACLE_PRICE_SCALE
# liquidationLifSeizedAssets: the same for the seizedAssets input.
@custom:assert old(repaidUnits) == 0 ==> seizedAssets * liquidatedCollatPrice > (repaidUnits - 1) * ORACLE_PRICE_SCALE
@custom:assert old(repaidUnits) == 0 && LP_REACHED ==> seizedAssets * liquidatedCollatPrice * WAD + ORACLE_PRICE_SCALE * WAD > (repaidUnits - 1) * _maxLif * ORACLE_PRICE_SCALE
