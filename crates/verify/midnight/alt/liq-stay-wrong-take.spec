#include specs/Math.spec
#include alt/liq-bits.inc
#include alt/liq-sum.spec
#include alt/liq-stay.spec
#targets src/Midnight.sol
# Non-vacuity of alt/liq-stay.spec on take: a seller locked on entry (a take nested in another
# take's callback) need not end healthy. It must fail.
== statement Midnight.take /return \(buyerAssets, sellerAssets\);/
@custom:assert LiqSpec.fixedPrices() && ST_SELLER ==> ST_P.debt == 0 || ST_P.debt <= ST_SD(ST_TPS)
