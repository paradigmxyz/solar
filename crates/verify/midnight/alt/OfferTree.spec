# OfferTreeMembership (certora/specs/OfferTreeMembership.spec), run by
#   run-alt.sh OfferTree -- --only OfferTreeMembership.membershipSoundness
# HashLib.isLeaf's loop gets the induction that makes the proof unbounded: if
# the leaf hash is not a populated node's id, no hash the proof climbs to is
# (a node hash is keccak256 of 64 bytes, a populated internal node hashes its
# children's ids, a leaf hashes a 16-word pre-image). The invariant names the
# OfferTree harness's storage, so it lives in this tree only.
#targets harness/OfferTreeMembership.sol

@define OT_NODE(h) (tree[h].hash == h && h != bytes32(0))

== statement HashLib.isLeaf /for \(uint256 i = 0; i < proof.length; i\+\+\)/
@custom:invariant !OT_NODE(leafHash) ==> !OT_NODE(currentHash)
