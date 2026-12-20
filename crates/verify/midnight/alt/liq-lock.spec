#include specs/Math.spec
#targets harness/LiqLock.sol
# Liquidation-lock neutrality (liq area) alone: MidnightLock's call-stable relation with the mulDiv
# contracts, without the other areas' asserts on the same functions (each is proved then assumed,
# so leaving them out only removes assumptions).
