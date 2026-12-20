# Wrong variants of the take properties (non-vacuity): take must FAIL here.
#include specs/Ratification.spec
#targets src/Midnight.sol

== function Midnight.take
# emptyOfferCantBeTaken, wrong: takes with maxUnits != 0 do return.
@custom:ensures offer.maxUnits == 0
# takeRequiresMakerConsent, wrong: authorization the other way round.
@custom:ensures old(isAuthorized[offer.ratifier][offer.maker])

== statement Midnight.take /SafeTransferLib.safeTransferFrom\(offer.market.loanToken, payer, receiver, sellerAssets\)/
# takeOnlyExplicitPayer, wrong: the payer can be the maker or a callback.
@custom:assert payer == msg.sender
