# The calls area's shared-tree specs alone (Ratification, EmptyOffer, OnlyExplicitPayer),
# for take and liquidate, which time out with every area's specs applied.
#include specs/Ratification.spec
#include specs/EmptyOffer.spec
#include specs/OnlyExplicitPayer.spec
#targets src/Midnight.sol
