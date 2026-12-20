#include specs/Math.spec
#include alt/liq-bits.inc
#include alt/liq-sumliq.spec
#targets src/Midnight.sol
# Non-vacuity of alt/liq-sumliq.spec: one rule weakened in its premise, asserted after the true
# ones (run with --only Midnight.liquidate); it must fail. A failed assert is assumed after it, so
# each variant runs alone: one file per variant.
== statement Midnight.liquidate /SafeTransferLib\.safeTransfer\(market\.collateralParams\[collateralIndex\]\.token/
# liquidateRealizesBadDebt without fixed prices.
@custom:assert lsId == id && lsUser == borrower ==> LS_P.debt <= LS_SUM(LS_P.collateral, LS_P.collateralBitmap, true)
