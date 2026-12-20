# EmptyOffer (certora/specs/EmptyOffer.spec, confs/EmptyOffer.conf).

# The all-zero offer (Utils.emptyOffer()): every field zero, empty arrays.
@define EMPTYOFFER_IS_EMPTY(o) o.market.chainId == 0 && o.market.midnight == address(0) \
  && o.market.loanToken == address(0) && o.market.collateralParams.length == 0 \
  && o.market.maturity == 0 && o.market.rcfThreshold == 0 \
  && o.market.enterGate == address(0) && o.market.liquidatorGate == address(0) \
  && !o.buy && o.maker == address(0) && o.start == 0 && o.expiry == 0 && o.tick == 0 \
  && o.group == bytes32(0) && o.callback == address(0) && o.callbackData.length == 0 \
  && o.receiverIfMakerIsSeller == address(0) && o.ratifier == address(0) && !o.reduceOnly \
  && o.maxUnits == 0 && o.maxAssets == 0 && o.continuousFeeCap == 0

== function Midnight.take
# emptyOfferCantBeTaken: take never returns normally on the empty offer, for
# any other argument and any block.timestamp (Certora assumes timestamp > 0).
@custom:ensures !(EMPTYOFFER_IS_EMPTY(offer))
