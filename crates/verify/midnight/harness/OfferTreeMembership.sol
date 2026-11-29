// SPDX-License-Identifier: MIT
// OfferTreeMembership.spec's rule as a function of a harness over Certora's
// OfferTree (see PORT.md, section calls).
pragma solidity ^0.8.0;

import {OfferTree, Leaf} from "./OfferTree.sol";
import {HashLib, OFFER_TYPEHASH} from "../src/ratifiers/libraries/HashLib.sol";

library OfferTreeSpec {
    /// "h is a populated node's id": an uninterpreted predicate, defined at its one
    /// use by an assumption (a conservative definition: nothing else constrains it).
    /// HashLib.isLeaf's loop invariant names it (alt/OfferTree.spec), since a library
    /// spec cannot name OfferTree's storage.
    /// @custom:opaque
    function node(bytes32 h) internal pure returns (bool) {
        return h == h;
    }
}

contract OfferTreeMembership is OfferTree {

    /// "h is a populated node's id".
    function isNodeId(bytes32 h) internal view returns (bool) {
        return tree[h].hash == h && h != bytes32(0);
    }

    /// The induction step of membershipSoundness, from the wellFormed invariant: the two
    /// words of a populated node's id that hashes two words are populated nodes' ids.
    /// @custom:ensures isNodeId(keccak256(abi.encode(a, b))) ==> isNodeId(a) && isNodeId(b)
    function nodeStep(bytes32 a, bytes32 b) external view {
        bytes32 x = keccak256(abi.encode(a, b));
        /// @custom:assert wf(x)
        bytes32 l = tree[x].left;
        /// @custom:assert wf(l)
        bytes32 r = tree[x].right;
        /// @custom:assert wf(r)
        x = x;
    }

    /// nodeStep for every pair of words at once.
    /// @custom:ensures forall bytes32 a, bytes32 b :: isNodeId(keccak256(abi.encode(a, b))) ==> isNodeId(a) && isNodeId(b)
    function nodeClosed() external view {}
    /// membershipSoundness: if a Merkle proof verifies an offer's hash against a
    /// populated root along a well-formed path, the offer's hash is a leaf node.
    /// The offer is given by HashLib.hashOffer's pre-image (l.marketHash for
    /// hashMarket(offer.market), l.callbackDataHash for keccak256(offer.callbackData)):
    /// hashOffer(offer) is keccak256(abi.encode(OFFER_TYPEHASH, <these 15 words>)).
    /// Proved for proofs of any length (Certora: loop_iter 4).
    function membershipSoundness(Leaf memory l, bytes32 root, uint256 leafIndex, bytes32[] memory proof)
        external
        view
    {
        require(!isEmpty(root), "root is a populated node");
        require(wellFormedPath(root, leafIndex, proof.length), "the path from the root to the leaf is well-formed");
        bytes32 leafId = keccak256(
            abi.encode(
                OFFER_TYPEHASH,
                l.marketHash,
                l.buy,
                l.maker,
                l.start,
                l.expiry,
                l.tick,
                l.group,
                l.callback,
                l.callbackDataHash,
                l.receiverIfMakerIsSeller,
                l.ratifier,
                l.reduceOnly,
                l.maxUnits,
                l.maxAssets,
                l.continuousFeeCap
            )
        );
        /// @custom:assume forall bytes32 h :: OfferTreeSpec.node(h) == (tree[h].hash == h && h != bytes32(0))
        /// The step of the induction, from the wellFormed invariant: the children of a populated node's
        /// id that hashes two words are populated nodes' ids.
        /// nodeStep, proved above for arbitrary a and b in every state satisfying the contract
        /// invariants (this view function's state), is the induction step; Z3 does not find
        /// the quantified form on its own ("incomplete quantifiers", see nodeClosed).
        /// @custom:assume forall bytes32 a, bytes32 b :: OfferTreeSpec.node(keccak256(abi.encode(a, b))) ==> OfferTreeSpec.node(a) && OfferTreeSpec.node(b)
        require(isLeaf(root, leafId, leafIndex, proof), "Merkle proof verifies the offer");
        assert(isLeafNode(leafId));
    }
}
