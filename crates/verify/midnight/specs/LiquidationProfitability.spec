# ---------------------------------------------------------------- LiquidationProfitability (area: liq)
# certora/specs/LiquidationProfitability.spec. Checked where liquidate has computed both amounts
# and before it writes them (no external call has run yet: the oracle and gate calls are views).
# The price is the one liquidate read for collateralIndex (liquidatedCollatPrice); Certora
# reads it from a per-oracle ghost (constant price). maxLif >= WAD is proved, not assumed
# (harness/LiqLemmas.sol, wadSquaredOverAtMostWad). old(x) is the input of liquidate.
@define LP_REACHED (!postMaturityMode || block.timestamp >= market.maturity + TIME_TO_MAX_LIF)

== contract Midnight
@custom:spec-import ../harness/LiqLemmas.sol

# The mulDiv lemmas these asserts (and LiquidationBoundedByLIF.spec's, at the same statement) rest on,
# from the start of liquidate's seizing branch on, so every tree that loads src/Midnight.sol has them
# (before, only harness/Liq.sol's contracts named them, and the merged-tree run left these asserts
# unknown). Placed before the assert statement since apply_specs puts later files' specs first there.
== statement Midnight.liquidate /uint256 lltv = market\.collateralParams\[collateralIndex\]\.lltv;/
@custom:broadcast-use LiqLemmas.LiqMulDiv

== statement Midnight.liquidate /_marketState\.withdrawable \+= UtilsLib\.toUint128\(repaidUnits\);/
# Stepping stones (each proved, then assumed by the asserts after it): lif is between WAD and
# maxLif and equals it once reached; the rounding bounds of each mulDiv the amounts go through.
@custom:assert lif <= _maxLif && lif >= WAD
@custom:assert block.timestamp >= market.maturity + TIME_TO_MAX_LIF ==> (_maxLif - WAD) * (block.timestamp - market.maturity - TIME_TO_MAX_LIF) >= 0
@custom:assert postMaturityMode && block.timestamp >= market.maturity + TIME_TO_MAX_LIF ==> (_maxLif - WAD) * (block.timestamp - market.maturity) >= (_maxLif - WAD) * TIME_TO_MAX_LIF
@custom:assert postMaturityMode && block.timestamp >= market.maturity + TIME_TO_MAX_LIF ==> (_maxLif - WAD) * (block.timestamp - market.maturity) / TIME_TO_MAX_LIF >= _maxLif - WAD
@custom:assert LP_REACHED ==> lif == _maxLif
@custom:assert repaidUnits * lif <= repaidUnits * _maxLif
@custom:assert old(seizedAssets) == 0 ==> seizedAssets * liquidatedCollatPrice <= UtilsLib.mulDivDown(repaidUnits, lif, WAD) * ORACLE_PRICE_SCALE
@custom:assert old(seizedAssets) == 0 ==> (seizedAssets + 1) * liquidatedCollatPrice > UtilsLib.mulDivDown(repaidUnits, lif, WAD) * ORACLE_PRICE_SCALE
@custom:assert old(seizedAssets) == 0 ==> UtilsLib.mulDivDown(repaidUnits, lif, WAD) * WAD <= repaidUnits * lif
@custom:assert old(seizedAssets) == 0 ==> (UtilsLib.mulDivDown(repaidUnits, lif, WAD) + 1) * WAD > repaidUnits * lif
@custom:assert old(seizedAssets) == 0 ==> UtilsLib.mulDivDown(repaidUnits, lif, WAD) >= repaidUnits
@custom:assert old(repaidUnits) == 0 ==> UtilsLib.mulDivUp(seizedAssets, liquidatedCollatPrice, ORACLE_PRICE_SCALE) * ORACLE_PRICE_SCALE >= seizedAssets * liquidatedCollatPrice
@custom:assert old(repaidUnits) == 0 ==> UtilsLib.mulDivUp(seizedAssets, liquidatedCollatPrice, ORACLE_PRICE_SCALE) * ORACLE_PRICE_SCALE <= seizedAssets * liquidatedCollatPrice + ORACLE_PRICE_SCALE - 1
@custom:assert old(repaidUnits) == 0 ==> repaidUnits * lif >= UtilsLib.mulDivUp(seizedAssets, liquidatedCollatPrice, ORACLE_PRICE_SCALE) * WAD
@custom:assert old(repaidUnits) == 0 && repaidUnits > 0 ==> (repaidUnits - 1) * lif < UtilsLib.mulDivUp(seizedAssets, liquidatedCollatPrice, ORACLE_PRICE_SCALE) * WAD
@custom:assert old(repaidUnits) == 0 ==> repaidUnits <= UtilsLib.mulDivUp(seizedAssets, liquidatedCollatPrice, ORACLE_PRICE_SCALE)
# liquidationLifRepaidUnits: lif >= WAD, and lif == maxLif in normal mode or past TIME_TO_MAX_LIF.
@custom:assert old(seizedAssets) == 0 ==> (seizedAssets + 1) * liquidatedCollatPrice >= repaidUnits * ORACLE_PRICE_SCALE
@custom:assert old(seizedAssets) == 0 && LP_REACHED ==> (seizedAssets + 1) * liquidatedCollatPrice * WAD + ORACLE_PRICE_SCALE * WAD > repaidUnits * _maxLif * ORACLE_PRICE_SCALE
# liquidationLifSeizedAssets: the same for the seizedAssets input.
@custom:assert old(repaidUnits) == 0 ==> seizedAssets * liquidatedCollatPrice > (repaidUnits - 1) * ORACLE_PRICE_SCALE
@custom:assert old(repaidUnits) == 0 && LP_REACHED ==> seizedAssets * liquidatedCollatPrice * WAD + ORACLE_PRICE_SCALE * WAD > (repaidUnits - 1) * _maxLif * ORACLE_PRICE_SCALE

# UtilsLib.min and zeroFloorSub in arithmetic form. Their assembly (xor/mul/lt, mul/gt/sub) is
# inlined as bitvector terms, which stalls every nonlinear obligation near them; as contracts
# (each proved on its own) callers see an ite instead. Used by every area's liquidate runs.
== function UtilsLib.min
@custom:ensures z == (x < y ? x : y)

== function UtilsLib.zeroFloorSub
@custom:ensures z == (x > y ? x - y : 0)
