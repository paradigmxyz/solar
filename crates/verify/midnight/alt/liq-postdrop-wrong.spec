#include specs/Math.spec
#include alt/liq-bits.inc
#include alt/liq-sumliq.spec
#include alt/liq-postdrop.spec
#targets src/Midnight.sol
# Non-vacuity of alt/liq-postdrop.spec: the claim for a price that may rise instead of drop. It must fail.
== statement Midnight.liquidate /SafeTransferLib\.safeTransfer\(market\.collateralParams\[collateralIndex\]\.token/
@custom:assert LS_HERE ==> (old(LS_P.debt) > old(LS_SUM(LS_P.collateral, LS_P.collateralBitmap, true)) ? old(LS_P.debt) - old(LS_SUM(LS_P.collateral, LS_P.collateralBitmap, true)) : 0) + (LS_P.debt > PD_SQ(LS_P.collateral, LS_P.collateralBitmap) ? LS_P.debt - PD_SQ(LS_P.collateral, LS_P.collateralBitmap) : 0) <= (old(LS_P.debt) > old(PD_SQ(LS_P.collateral, LS_P.collateralBitmap)) ? old(LS_P.debt) - old(PD_SQ(LS_P.collateral, LS_P.collateralBitmap)) : 0)
