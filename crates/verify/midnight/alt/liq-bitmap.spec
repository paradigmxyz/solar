#include specs/Math.spec
#include specs/CollateralBitmap.spec
#include alt/liq-bits.inc
#targets harness/CollateralBitmapHarness.sol
# CollateralBitmap.spec's two strong invariants alone (with the mulDiv contracts and the bit
# summaries of alt/liq-bits.inc), so they can be timed without the other areas' asserts on the
# same functions. CollateralBitmapLemmas and LiqSpec's bit lemmas are proved with clearBit concrete
# (shared tree and alt/liq-sum.spec); their statements mean the same here, by the exact contracts.
