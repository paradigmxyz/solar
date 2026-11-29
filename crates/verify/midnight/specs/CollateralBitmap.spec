# ---------------------------------------------------------------- CollateralBitmap (area: liq)
# certora/specs/CollateralBitmap.spec's strong invariants (harness/CollateralBitmapHarness.sol). The
# position and index they are proved for are cbId, cbUser, cbIdx: ghosts nothing writes. At each write
# of a position's bitmap: which bits the new bitmap has (LiqSpec.setBitKeepsIf / clearBitKeepsIf at
# index cbIdx, lemmas without requires whose conclusion holds where the new bitmap is setBit or
# clearBit of the old one), and that clearing a bit does not raise the count
# (CollateralBitmapLemmas.clearBitCountLe, no requires). Each costs the other harnesses one assumed
# fact. The invariants are proved in alt/liq-bitmap.spec's tree (setBit, clearBit and countBits
# summarized there by their exact or zero-case contracts, each verified in that tree).

== contract Midnight
@custom:spec-import ../harness/CollateralBitmapLemmas.sol
@custom:spec-import ../harness/LiqSpec.sol
@custom:ghost bytes32 cbId
@custom:ghost address cbUser
@custom:ghost uint256 cbIdx
@custom:ghost uint128 cbPrevBm

== statement Midnight.supplyCollateral /_position\.collateralBitmap = newCollateralBitmap;/
@custom:use LiqSpec.setBitKeepsIf(_position.collateralBitmap, newCollateralBitmap, collateralIndex, cbIdx)

== statement Midnight.withdrawCollateral /_position\.collateralBitmap = _position\.collateralBitmap\.clearBit\(collateralIndex\);/
@custom:ghost cbPrevBm = _position.collateralBitmap

== statement Midnight.withdrawCollateral /require\(isHealthy\(market, id, onBehalf\), UnhealthyBorrower\(\)\);/
@custom:use LiqSpec.clearBitKeepsIf(cbPrevBm, _position.collateralBitmap, collateralIndex, cbIdx)
@custom:use CollateralBitmapLemmas.clearBitCountLe(cbPrevBm, _position.collateralBitmap, collateralIndex)

== statement Midnight.liquidate /_position\.collateralBitmap = _position\.collateralBitmap\.clearBit\(collateralIndex\);/
@custom:ghost cbPrevBm = _position.collateralBitmap

== statement Midnight.liquidate /_marketState\.withdrawable \+= UtilsLib\.toUint128\(repaidUnits\);/
@custom:use LiqSpec.clearBitKeepsIf(cbPrevBm, _position.collateralBitmap, collateralIndex, cbIdx)
@custom:use CollateralBitmapLemmas.clearBitCountLe(cbPrevBm, _position.collateralBitmap, collateralIndex)
