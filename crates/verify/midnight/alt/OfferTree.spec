# OfferTreeMembership (certora/specs/OfferTreeMembership.spec), run by
#   run-alt.sh OfferTree -- --only OfferTreeMembership.membershipSoundness
# HashLib.isLeaf's loop gets the induction that makes the proof unbounded: if
# the leaf hash is not a populated node's id, no hash the proof climbs to is
# (a node hash is keccak256 of 64 bytes, a populated internal node hashes its
# children's ids, a leaf hashes a 16-word pre-image). The invariant names the
# OfferTree harness's storage (a library spec inlined into a contract may), so
# this tree is for OfferTree's functions only. The asserts at the end of the loop
# body instantiate the wellFormed invariant at the new hash and its children.
#targets harness/OfferTreeMembership.sol

@define OT_LEAFZERO(i) (tree[i].leaf.marketHash == 0 && !tree[i].leaf.buy && tree[i].leaf.maker == address(0) && tree[i].leaf.start == 0 && tree[i].leaf.expiry == 0 && tree[i].leaf.tick == 0 && tree[i].leaf.group == 0 && tree[i].leaf.callback == address(0) && tree[i].leaf.callbackDataHash == 0 && tree[i].leaf.receiverIfMakerIsSeller == address(0) && tree[i].leaf.ratifier == address(0) && !tree[i].leaf.reduceOnly && tree[i].leaf.maxUnits == 0 && tree[i].leaf.maxAssets == 0 && tree[i].leaf.continuousFeeCap == 0)
@define OT_LEAFHASH(i) keccak256(abi.encode(OFFER_TYPEHASH, tree[i].leaf.marketHash, tree[i].leaf.buy, tree[i].leaf.maker, tree[i].leaf.start, tree[i].leaf.expiry, tree[i].leaf.tick, tree[i].leaf.group, tree[i].leaf.callback, tree[i].leaf.callbackDataHash, tree[i].leaf.receiverIfMakerIsSeller, tree[i].leaf.ratifier, tree[i].leaf.reduceOnly, tree[i].leaf.maxUnits, tree[i].leaf.maxAssets, tree[i].leaf.continuousFeeCap))
# OfferTree.wf, spelled out (a library spec may name the host's state, not its functions).
@define OT_WF(i) (tree[i].hash == 0 ? (tree[i].left == 0 && tree[i].right == 0 && OT_LEAFZERO(i)) : (tree[i].left == 0 && tree[i].right == 0) ? (tree[i].hash == OT_LEAFHASH(i) && i == OT_LEAFHASH(i)) : (tree[i].left != 0 && tree[i].right != 0 && tree[tree[i].left].hash != 0 && tree[tree[i].right].hash != 0 && tree[i].hash == i && tree[i].hash == keccak256(abi.encode(tree[tree[i].left].hash, tree[tree[i].right].hash))))
@define OT_NODE(h) (tree[h].hash == h && h != bytes32(0))

== statement HashLib.isLeaf /for \(uint256 i = 0; i < proof.length; i\+\+\)/
@custom:invariant !OT_NODE(leafHash) ==> !OT_NODE(currentHash)

== statement HashLib.isLeaf /^        \}$/
@custom:assert OT_WF(currentHash)
@custom:assert OT_WF(tree[currentHash].left)
@custom:assert OT_WF(tree[currentHash].right)

# hashMarket is pure, so both of newLeaf's calls (direct and inside hashOffer) give
# one value; its loop cut alone does not show that. Stated as an uninterpreted
# function of the market (trusted: determinism of a pure function).
== function HashLib.hashMarket
@custom:trusted deterministic: a pure function of market
@custom:ensures result == OfferTreeSpecs.marketHashOf(market)
